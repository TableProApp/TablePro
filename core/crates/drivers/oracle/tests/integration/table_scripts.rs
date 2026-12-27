use std::sync::Arc;

use tablepro_core::ddl::{TableChanges, TableDefinition};
use tablepro_core::meta::{ObjectInfo, ObjectKind};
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
    let editioning = "SELECT editioning_view FROM all_views WHERE owner = 'LANE_AUDIT' AND view_name = 'EV'";
    assert_eq!(count(admin, editioning).await, "Y");
}
