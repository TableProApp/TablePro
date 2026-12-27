use std::sync::Arc;

use tablepro_core::ddl::{
    BuildDdlError, DraftColumn, DraftProblem, DraftType, TableChanges, TableDefinition, TableDraft,
};
use tablepro_core::meta::{IndexInfo, IndexKey, ObjectInfo, ObjectKind};
use tablepro_core::{Connection, TableRef, WorkspaceSettings, WriteKind};
use tablepro_test_fixtures::OracleFixture;

use crate::support::{
    CALL, OWNER, apply, connect, dial, fixture_options_as, owned, run_ok, scalar, session, setup, start, text, within,
};

const OTHER: &str = "LANE_AUDIT";

async fn administrator(fixture: &OracleFixture) -> Arc<dyn Connection> {
    dial(fixture_options_as(
        fixture,
        &fixture.admin_credentials(),
        WorkspaceSettings::workspace(false),
    ))
    .await
    .expect("an administrator's connection")
}

async fn definition(connection: &dyn Connection, table: &TableRef) -> TableDefinition {
    connection
        .fetch_table_definition(table, within(CALL))
        .await
        .expect("a definition")
}

async fn count(connection: &dyn Connection, sql: &str) -> String {
    text(&scalar(connection, sql).await)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_index_of_another_schema_is_dropped_there() {
    let fixture = start().await;
    let admin = administrator(&fixture).await;
    let admin = admin.as_ref();
    setup(
        admin,
        &[
            "CREATE USER lane_audit IDENTIFIED BY \"Not_used1\" DEFAULT TABLESPACE users QUOTA UNLIMITED ON users",
            "CREATE TABLE tablepro.lane_t (x NUMBER, y NUMBER)",
            "CREATE TABLE tablepro.lane_u (x NUMBER)",
            "CREATE INDEX lane_audit.lane_ix ON tablepro.lane_t (x)",
            "CREATE UNIQUE INDEX tablepro.lane_ix ON tablepro.lane_u (x)",
            "INSERT INTO tablepro.lane_t VALUES (1, 1)",
            "CREATE INDEX lane_audit.lane_y ON tablepro.lane_t (y)",
            "ALTER TABLE tablepro.lane_t ADD CONSTRAINT lane_uy UNIQUE (y) USING INDEX lane_audit.lane_y",
        ],
    )
    .await;
    let table = definition(admin, &owned("LANE_T")).await;
    let named = |name: &str| {
        let index = table.indexes.iter().find(|index| index.name == name);
        index.cloned().expect("the index")
    };
    let elsewhere = named("LANE_IX");
    assert_eq!(elsewhere.schema.as_deref(), Some(OTHER));
    assert!(named("LANE_UY").constraint.is_some());

    let info = admin.table_info(&owned("LANE_T"), within(CALL)).await;
    let index_bytes = info.expect("the table's sizes").index_bytes;
    let segments = "SELECT TO_CHAR(SUM(bytes)) FROM dba_segments WHERE owner = 'LANE_AUDIT'";
    assert_eq!(
        index_bytes.map(|bytes| bytes.to_string()),
        Some(count(admin, segments).await)
    );

    let script = admin
        .fetch_table_script(&owned("LANE_T"), within(CALL))
        .await
        .expect("a script")
        .expect("a table");
    let after: Vec<&str> = script
        .after_rows
        .iter()
        .map(|statement| statement.sql.as_str())
        .collect();
    assert_eq!(
        after,
        [
            "CREATE INDEX \"LANE_AUDIT\".\"LANE_Y\" ON \"TABLEPRO\".\"LANE_T\" (\"Y\")",
            "ALTER TABLE \"TABLEPRO\".\"LANE_T\" ADD CONSTRAINT \"LANE_UY\" UNIQUE (\"Y\") USING INDEX \
             \"LANE_AUDIT\".\"LANE_Y\"",
            "CREATE INDEX \"LANE_AUDIT\".\"LANE_IX\" ON \"TABLEPRO\".\"LANE_T\" (\"X\")",
        ]
    );

    let changes = TableChanges {
        dropped_indexes: vec![elsewhere],
        ..TableChanges::default()
    };
    let dialect = admin.dialect();
    let plan = dialect
        .ddl()
        .expect("a DDL dialect")
        .plan_alter_table(&table, &changes)
        .expect("a plan");
    apply(admin, WriteKind::SchemaChanges, &plan.sql())
        .await
        .expect("the drop");

    let left = "SELECT owner FROM all_indexes WHERE index_name = 'LANE_IX'";
    assert_eq!(count(admin, left).await, OWNER);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_table_made_again_from_its_script_refuses_what_it_refused() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    setup(
        connection,
        &[
            "CREATE TABLE lane_keys (a NUMBER, b NUMBER, c NUMBER, d NUMBER)",
            "CREATE INDEX lane_ab ON lane_keys (a, b)",
            "ALTER TABLE lane_keys ADD CONSTRAINT lane_uc UNIQUE (a) USING INDEX lane_ab",
            "CREATE UNIQUE INDEX lane_uc ON lane_keys (b)",
            "ALTER TABLE lane_keys ADD UNIQUE (c)",
            "ALTER TABLE lane_keys ADD CONSTRAINT lane_wait UNIQUE (d) DEFERRABLE",
            "CREATE TABLE lane_off (x NUMBER CONSTRAINT lane_uq UNIQUE DISABLE VALIDATE)",
        ],
    )
    .await;
    let script = |name: &'static str| async move {
        connection
            .fetch_table_script(&owned(name), within(CALL))
            .await
            .expect("a script")
            .expect("a table")
    };
    for (name, refused) in [
        (
            "LANE_KEYS",
            &[
                "INSERT INTO lane_keys VALUES (2, 1, 2, 2)",
                "INSERT INTO lane_keys VALUES (1, 2, 2, 2)",
            ][..],
        ),
        ("LANE_OFF", &["INSERT INTO lane_off VALUES (1)"][..]),
    ] {
        let first = script(name).await;
        let statements: Vec<&str> = first
            .create
            .iter()
            .chain(&first.after_rows)
            .map(|statement| statement.sql.as_str())
            .collect();
        setup(connection, &[&format!("DROP TABLE {name}")]).await;
        setup(connection, &statements).await;
        assert_eq!(script(name).await, first);
        if name == "LANE_KEYS" {
            setup(connection, &["INSERT INTO lane_keys VALUES (1, 1, 1, 1)"]).await;
        }
        for insert in refused {
            let outcome = apply(connection, WriteKind::RowChanges, &[*insert]).await;
            assert!(outcome.is_err(), "{insert}: {statements:#?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_view_made_again_is_of_the_same_kind() {
    let fixture = start().await;
    let admin = administrator(&fixture).await;
    let admin = admin.as_ref();
    setup(
        admin,
        &[
            "CREATE USER lane_audit IDENTIFIED BY \"Not_used1\" DEFAULT TABLESPACE users QUOTA UNLIMITED ON users",
            "ALTER USER lane_audit ENABLE EDITIONS",
            "GRANT CREATE TABLE, CREATE MATERIALIZED VIEW TO lane_audit",
            "CREATE TABLE lane_audit.t (x NUMBER PRIMARY KEY)",
            "INSERT INTO lane_audit.t VALUES (1)",
            "CREATE EDITIONING VIEW lane_audit.ev AS SELECT x FROM lane_audit.t",
            "CREATE MATERIALIZED VIEW lane_audit.waits BUILD DEFERRED REFRESH COMPLETE ON DEMAND \
             AS SELECT x FROM lane_audit.t",
            "CREATE TABLE lane_audit.kept (x NUMBER)",
            "INSERT INTO lane_audit.kept VALUES (7)",
            "CREATE MATERIALIZED VIEW lane_audit.kept ON PREBUILT TABLE REFRESH COMPLETE ON DEMAND \
             AS SELECT x FROM lane_audit.t",
        ],
    )
    .await;
    let running = session(admin).await;
    for (name, kind, drop, rows) in [
        ("EV", ObjectKind::View, None, "1"),
        (
            "WAITS",
            ObjectKind::MaterializedView,
            Some("DROP MATERIALIZED VIEW lane_audit.waits"),
            "0",
        ),
        (
            "KEPT",
            ObjectKind::MaterializedView,
            Some("DROP MATERIALIZED VIEW lane_audit.kept"),
            "1",
        ),
    ] {
        let object = ObjectInfo::new(Some(OTHER.to_owned()), name, kind);
        let read = || async {
            let read = admin.fetch_object_definition(&object, within(CALL)).await;
            read.expect("a definition").expect("its text").sql
        };
        let first = read().await;
        if let Some(drop) = drop {
            run_ok(running.as_ref(), drop).await;
        }
        run_ok(running.as_ref(), &first).await;
        assert_eq!(read().await, first);
        let counted = count(admin, &format!("SELECT COUNT(*) FROM lane_audit.{name}")).await;
        assert_eq!(counted, rows, "{first}");
    }
    // Making a view again drops its comments, so they come after that.
    for comment in [
        "COMMENT ON TABLE lane_audit.ev IS 'by edition'",
        "COMMENT ON COLUMN lane_audit.ev.x IS 'the key'",
        "COMMENT ON MATERIALIZED VIEW lane_audit.kept IS 'kept by hand'",
    ] {
        run_ok(running.as_ref(), comment).await;
    }
    let view = ObjectInfo::new(Some(OTHER.to_owned()), "EV", ObjectKind::View);
    let written = admin.fetch_object_script(&view, within(CALL)).await;
    let written = written.expect("a script").expect("its statements").create;
    assert!(
        written
            .iter()
            .any(|statement| statement.sql.ends_with("IS 'by edition'"))
    );
    assert!(written.iter().any(|statement| statement.sql.ends_with("IS 'the key'")));
    let kept = ObjectInfo::new(Some(OTHER.to_owned()), "KEPT", ObjectKind::MaterializedView);
    let table = TableRef::new(Some(OTHER.to_owned()), "KEPT");
    // A file of the view alone fills a table of its own, since nothing in the file makes the one it was made on.
    assert_eq!(admin.fetch_table_script(&table, within(CALL)).await, Ok(None));
    let script = admin.fetch_object_script(&kept, within(CALL)).await;
    let script = script.expect("a script").expect("its statements");
    run_ok(running.as_ref(), "DROP MATERIALIZED VIEW lane_audit.kept").await;
    run_ok(running.as_ref(), "DROP TABLE lane_audit.kept").await;
    for statement in script.create.iter().chain(&script.after_rows) {
        run_ok(running.as_ref(), &statement.sql).await;
    }
    assert_eq!(count(admin, "SELECT x FROM lane_audit.kept").await, "1");
    let comment = "SELECT comments FROM all_mview_comments WHERE owner = 'LANE_AUDIT' AND mview_name = 'KEPT'";
    assert_eq!(count(admin, comment).await, "kept by hand");
    let editioning = "SELECT editioning_view FROM all_views WHERE owner = 'LANE_AUDIT' AND view_name = 'EV'";
    assert_eq!(count(admin, editioning).await, "Y");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_name_the_server_refuses_stops_the_plan() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let dialect = connection.dialect();
    let ddl = dialect.ddl().expect("a DDL dialect");
    let longest = match fixture.version().major() {
        11 => 30,
        _ => 128,
    };
    // Two bytes a letter, as the images keep them.
    let fits = "é".repeat(longest / 2);
    let too_long = format!("{fits}x");
    let plan = |name: &str| {
        let mut draft = TableDraft::new(owned("LANE_NAMES"));
        draft.columns = vec![DraftColumn::new("X", DraftType::Typed("NUMBER".to_owned()))];
        draft.indexes = vec![IndexInfo {
            schema: None,
            name: name.to_owned(),
            keys: vec![IndexKey::Column {
                name: "X".to_owned(),
                descending: false,
            }],
            unique: true,
            primary: false,
            predicate: None,
            definition: None,
            constraint: None,
        }];
        ddl.plan_create_table(&draft)
    };

    assert_eq!(
        plan(&too_long),
        Err(BuildDdlError::Draft(DraftProblem::NameTooLong(too_long.clone())))
    );
    let made = plan(&fits).expect("a plan");
    apply(connection.as_ref(), WriteKind::SchemaChanges, &made.sql())
        .await
        .expect("the table and its index");
    let refused = format!("CREATE INDEX \"{too_long}\" ON lane_names (x, 1)");
    assert!(
        apply(connection.as_ref(), WriteKind::SchemaChanges, &[&refused])
            .await
            .is_err()
    );
}
