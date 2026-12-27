use tablepro_core::ddl::{DdlDialect, DdlPlan, TableDefinition};
use tablepro_core::meta::{EditorRefusal, ObjectInfo, ObjectKind};
use tablepro_core::{
    CatalogDetails, Connection, DriverError, TableRef, TriggerScope, TriggerTarget, TriggerTiming, UnsupportedFeature,
    WorkspaceSettings,
};

use crate::support::{
    CALL, connect, dial, fixture_options_as, owned, rows, run_ok, scalar, session, setup, start, text, within,
};

const OWNER: &str = "TABLEPRO";

fn details(connection: &dyn Connection) -> &dyn CatalogDetails {
    connection.catalog_details().expect("the catalogue's details")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_schema_is_read_whole() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    // The free 11.2 has no partitions.
    let modern = fixture.version().major() >= 12;
    let (parted, twice) = match modern {
        true => (
            "PARTITION BY RANGE (id) (PARTITION low VALUES LESS THAN (10), PARTITION high VALUES LESS THAN (MAXVALUE))",
            "PARTITION BY RANGE (id) SUBPARTITION BY LIST (place) SUBPARTITION TEMPLATE \
             (SUBPARTITION here VALUES (1), SUBPARTITION there VALUES (DEFAULT)) \
             (PARTITION low VALUES LESS THAN (10), PARTITION high VALUES LESS THAN (MAXVALUE))",
        ),
        false => ("", ""),
    };
    setup(
        connection,
        &[
            "CREATE TABLE places (id NUMBER(9) PRIMARY KEY, name VARCHAR2(20) DEFAULT 'x')",
            &format!("CREATE TABLE sales (id NUMBER(9), place NUMBER(9) REFERENCES places (id)) {parted}"),
            &format!("CREATE TABLE stock (id NUMBER(9), place NUMBER(9)) {twice}"),
            "CREATE VIEW low_sales AS SELECT id FROM sales WHERE id < 10",
            "CREATE MATERIALIZED VIEW place_copy AS SELECT id FROM places",
            "COMMENT ON TABLE places IS 'where'",
            "COMMENT ON TABLE low_sales IS 'the low ones'",
            "COMMENT ON COLUMN low_sales.id IS 'line one\nline two'",
            "COMMENT ON MATERIALIZED VIEW place_copy IS 'a copy'",
            "CREATE FUNCTION twice(n NUMBER) RETURN NUMBER IS BEGIN RETURN n * 2; END;",
            "CREATE TRIGGER sales_check BEFORE INSERT OR UPDATE ON sales FOR EACH ROW WHEN (new.id > 5) \
             BEGIN NULL; END;",
            "CREATE TRIGGER low_sales_in INSTEAD OF INSERT ON low_sales BEGIN NULL; END;",
            "CREATE TRIGGER on_logon AFTER LOGON ON SCHEMA BEGIN NULL; END;",
            "ALTER TRIGGER on_logon DISABLE",
            "BEGIN DBMS_STATS.GATHER_TABLE_STATS(USER, 'SALES'); DBMS_STATS.GATHER_TABLE_STATS(USER, 'STOCK'); END;",
        ],
    )
    .await;
    let broken = session(connection).await;
    crate::support::run(broken.as_ref(), "CREATE PROCEDURE broken IS BEGIN missing(); END;\n/").await;
    let details = details(connection);
    tables_are_listed(details, modern).await;
    columns_and_keys_are_those_of_each_table(connection).await;
    programs_say_what_they_are(details).await;
    partitions_hold_their_own(details, modern).await;
    schemas_are_counted(details, "TABLEPRO").await;
    let admin = dial(fixture_options_as(
        &fixture,
        &fixture.admin_credentials(),
        WorkspaceSettings::workspace(true),
    ))
    .await
    .expect("an administrator's connection");
    schemas_are_counted(self::details(admin.as_ref()), "SYS").await;
    what_a_text_would_lose_is_said(connection, modern).await;
    let limited = dial(fixture_options_as(
        &fixture,
        &fixture.limited_credentials(),
        WorkspaceSettings::workspace(true),
    ))
    .await
    .expect("a connection");
    a_script_has_every_key_or_none_is_written(connection, limited.as_ref(), &fixture.limited_credentials().username)
        .await;
}

async fn what_a_text_would_lose_is_said(connection: &dyn Connection, modern: bool) {
    let view = ObjectInfo::new(Some(OWNER.to_owned()), "LOW_SALES", ObjectKind::View);
    let read = || async {
        let read = connection.fetch_object_definition(&view, within(CALL)).await;
        read.expect("a definition").expect("its text")
    };
    let with_trigger = read().await;
    assert_eq!(with_trigger.refusal, Some(EditorRefusal::LosesTriggers));
    let running = session(connection).await;
    run_ok(running.as_ref(), &with_trigger.sql).await;
    let again = read().await;
    assert_eq!(again.refusal, None);
    assert!(
        again.sql.contains("'the low ones'") && again.sql.contains("line two"),
        "{}",
        again.sql
    );
    assert_eq!(again.sql, with_trigger.sql, "a view run again keeps its comments");

    if modern {
        assert_eq!(
            connection.fetch_table_script(&owned("SALES"), within(CALL)).await,
            Err(DriverError::Unsupported {
                feature: UnsupportedFeature::PartitionedTableScript
            })
        );
    }
}

async fn a_script_has_every_key_or_none_is_written(owner: &dyn Connection, limited: &dyn Connection, reader: &str) {
    setup(
        owner,
        &[
            "CREATE TABLE visits (id NUMBER(9), place NUMBER(9) REFERENCES places (id), note CLOB)",
            &format!("GRANT SELECT ON visits TO {reader}"),
        ],
    )
    .await;
    let visits = owned("VISITS");

    let whole = owner
        .fetch_table_script(&visits, within(CALL))
        .await
        .expect("a script")
        .expect("a table");
    assert_eq!(whole.foreign_keys.len(), 1, "{whole:?}");
    assert_eq!(
        limited.fetch_table_script(&visits, within(CALL)).await,
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::IncompleteTableScript
        })
    );
}

async fn tables_are_listed(details: &dyn CatalogDetails, modern: bool) {
    let tables = details
        .table_summaries(&["SYSTEM".to_owned(), OWNER.to_owned()], within(CALL))
        .await
        .expect("the tables");
    let mine: Vec<_> = tables
        .iter()
        .filter(|table| table.schema == OWNER && table.name != "WORK_FOR")
        .map(|table| {
            (
                table.name.as_str(),
                table.kind,
                table.comment.as_deref(),
                table.partitions,
            )
        })
        .collect();
    let (parted, count) = match modern {
        true => (ObjectKind::PartitionedTable, Some(2)),
        false => (ObjectKind::Table, None),
    };
    assert_eq!(
        mine,
        [
            ("LOW_SALES", ObjectKind::View, Some("the low ones"), None),
            ("PLACES", ObjectKind::Table, Some("where"), None),
            ("PLACE_COPY", ObjectKind::MaterializedView, Some("a copy"), None),
            ("SALES", parted, None, count),
            ("STOCK", parted, None, count),
        ]
    );
    let current = details.table_summaries(&[], within(CALL)).await.expect("the tables");
    assert!(current.iter().all(|table| table.schema == OWNER) && current.len() >= mine.len());
}

async fn columns_and_keys_are_those_of_each_table(connection: &dyn Connection) {
    let details = details(connection);
    let columns = details.schema_columns(OWNER, within(CALL)).await.expect("the columns");
    for table in &columns {
        let alone = details
            .table_columns(&owned(&table.table), within(CALL))
            .await
            .expect("the columns");
        assert_eq!(table.columns, alone, "{}", table.table);
        let plain = connection.fetch_columns(&owned(&table.table), within(CALL)).await;
        let infos: Vec<_> = alone.into_iter().map(|column| column.info).collect();
        assert_eq!(plain.expect("the columns"), infos);
    }
    assert!(columns.iter().any(|table| table.table == "LOW_SALES"));

    let keys = details
        .schema_foreign_keys(OWNER, within(CALL))
        .await
        .expect("the keys");
    let sales = keys.iter().find(|table| table.table == "SALES").expect("its keys");
    let alone = connection
        .fetch_foreign_keys(&owned("SALES"), within(CALL))
        .await
        .expect("the keys");
    assert_eq!(sales.foreign_keys, alone);
}

async fn programs_say_what_they_are(details: &dyn CatalogDetails) {
    let routines = details.routines(OWNER, within(CALL)).await.expect("the routines");
    let routine = |name: &str| {
        routines
            .iter()
            .find(|routine| routine.name == name)
            .expect("the routine")
    };
    assert_eq!(
        (routine("TWICE").kind, routine("TWICE").valid),
        (ObjectKind::Function, true)
    );
    assert_eq!(
        (routine("BROKEN").kind, routine("BROKEN").valid),
        (ObjectKind::Procedure, false)
    );

    let triggers = details
        .triggers(&TriggerScope::OwnedBy(OWNER.to_owned()), within(CALL))
        .await
        .expect("the triggers");
    let trigger = |name: &str| {
        triggers
            .iter()
            .find(|trigger| trigger.name == name)
            .expect("the trigger")
    };
    let check = trigger("SALES_CHECK");
    assert_eq!(
        (check.timing, check.for_each_row, check.enabled),
        (TriggerTiming::Before, true, true)
    );
    assert_eq!(check.events, "INSERT OR UPDATE");
    assert_eq!(check.condition.as_deref(), Some("new.id > 5"));
    assert_eq!(check.target, TriggerTarget::Table(owned("SALES")));
    assert_eq!(trigger("LOW_SALES_IN").timing, TriggerTiming::InsteadOf);
    let logon = trigger("ON_LOGON");
    assert_eq!((&logon.target, logon.enabled), (&TriggerTarget::Schema, false));
    assert_eq!(logon.events, "LOGON");
    let made = |name: &str| trigger(name).definition.clone().expect("the trigger's text");
    assert!(made("SALES_CHECK").starts_with("CREATE OR REPLACE TRIGGER \"TABLEPRO\"."));
    assert!(!made("SALES_CHECK").contains("DISABLE"));
    assert!(made("ON_LOGON").ends_with("ALTER TRIGGER \"TABLEPRO\".\"ON_LOGON\" DISABLE;"));
    let of_table = details
        .triggers(&TriggerScope::OnTable(TableRef::unqualified("SALES")), within(CALL))
        .await
        .expect("the triggers");
    assert_eq!(of_table, std::slice::from_ref(check));
}

async fn partitions_hold_their_own(details: &dyn CatalogDetails, modern: bool) {
    let partitions = details
        .partitions(&owned("STOCK"), within(CALL))
        .await
        .expect("the partitions");
    let names: Vec<_> = partitions
        .iter()
        .map(|partition| {
            let children: Vec<_> = partition
                .subpartitions
                .iter()
                .map(|child| child.name.as_str())
                .collect();
            (partition.name.as_str(), partition.position, partition.rows, children)
        })
        .collect();
    match modern {
        true => assert_eq!(
            names,
            [
                ("LOW", 1, Some(0), vec!["LOW_HERE", "LOW_THERE"]),
                ("HIGH", 2, Some(0), vec!["HIGH_HERE", "HIGH_THERE"]),
            ]
        ),
        false => assert!(names.is_empty()),
    }
}

async fn schemas_are_counted(details: &dyn CatalogDetails, name: &str) {
    let schemas = details.schema_summaries(within(CALL)).await.expect("the schemas");
    let own = schemas.iter().find(|schema| schema.name == name).expect("the schema");
    assert!(own.tables >= 3 && own.bytes.is_some(), "{own:?}");
}

async fn definition(connection: &dyn Connection, name: &str) -> TableDefinition {
    connection
        .fetch_table_definition(&owned(name), within(CALL))
        .await
        .expect("a definition")
}

async fn apply(connection: &dyn Connection, plan: DdlPlan) -> Result<(), DriverError> {
    let batch = plan.into_write_batch(owned("ANY"));
    connection.write_batch(&batch, within(CALL)).await.map(drop)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn objects_are_described_renamed_and_dropped() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let dialect = connection.dialect();
    let ddl: &dyn DdlDialect = dialect.ddl().expect("a DDL dialect");
    let modern = fixture.version().major() >= 12;
    setup(
        connection,
        &[
            "CREATE TABLE goods (id NUMBER(9) PRIMARY KEY, name VARCHAR2(20), price NUMBER(9, 2))",
            "INSERT INTO goods VALUES (1, 'pen', 2.5)",
            "CREATE VIEW cheap (\"Name\", price) AS SELECT name, price FROM goods WHERE price -- few\n < 3",
            "CREATE MATERIALIZED VIEW goods_copy REFRESH COMPLETE ON DEMAND AS SELECT id, name FROM goods",
            "CREATE FUNCTION twice(n NUMBER) RETURN NUMBER IS BEGIN RETURN n * 2; END;",
            "CREATE TRIGGER goods_in BEFORE INSERT ON goods BEGIN NULL; END;",
        ],
    )
    .await;

    views_are_made_again(connection).await;
    comments_come_and_go(connection, ddl).await;
    views_are_renamed(connection, ddl).await;
    programs_are_dropped(connection, ddl).await;
    if modern {
        columns_change_places(connection, ddl).await;
        numbering_goes_on(connection, ddl).await;
    }
}

async fn views_are_made_again(connection: &dyn Connection) {
    let running = session(connection).await;
    run_ok(running.as_ref(), "ALTER SESSION SET CURRENT_SCHEMA = SYSTEM").await;
    for (name, kind, drop) in [
        ("CHEAP", ObjectKind::View, "DROP VIEW TABLEPRO.cheap"),
        (
            "GOODS_COPY",
            ObjectKind::MaterializedView,
            "DROP MATERIALIZED VIEW TABLEPRO.goods_copy",
        ),
    ] {
        let object = ObjectInfo::new(Some(OWNER.to_owned()), name, kind);
        let read = || async {
            connection
                .fetch_object_definition(&object, within(CALL))
                .await
                .expect("a definition")
                .expect("its text")
        };
        let first = read().await;
        assert_eq!(first.refusal, None, "{}", first.sql);
        if kind == ObjectKind::View {
            run_ok(running.as_ref(), &first.sql).await;
        }
        run_ok(running.as_ref(), drop).await;
        run_ok(running.as_ref(), &first.sql).await;
        assert_eq!(read().await.sql, first.sql);
    }
    let missing = ObjectInfo::new(Some(OWNER.to_owned()), "NOWHERE", ObjectKind::View);
    assert_eq!(
        connection.fetch_object_definition(&missing, within(CALL)).await,
        Ok(None)
    );
    assert_eq!(text(&rows(connection, "SELECT \"Name\" FROM cheap").await[0][0]), "pen");
}

async fn comments_come_and_go(connection: &dyn Connection, ddl: &dyn DdlDialect) {
    for (kind, name, comment) in [
        (ObjectKind::Table, "GOODS", "what's sold"),
        (ObjectKind::View, "CHEAP", "low"),
        (ObjectKind::MaterializedView, "GOODS_COPY", "copied"),
    ] {
        let read = || async {
            let tables = details(connection)
                .table_summaries(&[], within(CALL))
                .await
                .expect("the tables");
            let table = tables.into_iter().find(|table| table.name == name).expect("the table");
            table.comment
        };
        apply(
            connection,
            ddl.plan_comment_on(kind, &owned(name), comment).expect("a plan"),
        )
        .await
        .expect("the comment");
        assert_eq!(read().await.as_deref(), Some(comment));
        apply(connection, ddl.plan_comment_on(kind, &owned(name), "").expect("a plan"))
            .await
            .expect("no comment");
        assert_eq!(read().await, None);
    }
}

async fn views_are_renamed(connection: &dyn Connection, ddl: &dyn DdlDialect) {
    let rename = |kind, table: TableRef, to| ddl.plan_rename_object(kind, &table, to).expect("a plan");
    apply(connection, rename(ObjectKind::View, owned("CHEAP"), "Low Price"))
        .await
        .expect("the view's new name");
    assert_eq!(
        text(&scalar(connection, "SELECT COUNT(*) FROM \"Low Price\"").await),
        "1"
    );
    let elsewhere = TableRef::new(Some("SYSTEM".to_owned()), "Low Price");
    for refused in [owned("GOODS"), elsewhere] {
        let outcome = apply(connection, rename(ObjectKind::View, refused, "OTHER")).await;
        assert!(
            matches!(
                outcome.as_ref().map_err(DriverError::cause),
                Err(DriverError::RowGuardFailed {
                    expected: 1,
                    actual: 0,
                    ..
                })
            ),
            "{outcome:?}"
        );
    }
    assert_eq!(text(&scalar(connection, "SELECT COUNT(*) FROM goods").await), "1");
}

async fn programs_are_dropped(connection: &dyn Connection, ddl: &dyn DdlDialect) {
    for (kind, name) in [(ObjectKind::Function, "TWICE"), (ObjectKind::Trigger, "GOODS_IN")] {
        for if_exists in [false, true] {
            apply(
                connection,
                ddl.plan_drop_program(kind, &owned(name), if_exists).expect("a plan"),
            )
            .await
            .expect("the drop");
        }
    }
    assert!(
        details(connection)
            .routines(OWNER, within(CALL))
            .await
            .expect("the routines")
            .iter()
            .all(|routine| routine.name != "TWICE")
    );
}

async fn columns_change_places(connection: &dyn Connection, ddl: &dyn DdlDialect) {
    let wanted = ["PRICE", "ID", "NAME"].map(str::to_owned);
    let reorder = ddl
        .plan_reorder_columns(&definition(connection, "GOODS").await, &wanted)
        .expect("a plan");
    apply(connection, reorder.plan).await.expect("the new order");
    apply(connection, reorder.compensation)
        .await
        .expect("nothing to put right");
    let columns = definition(connection, "GOODS").await.columns;
    assert_eq!(columns.iter().map(|column| column.name()).collect::<Vec<_>>(), wanted);
}

async fn numbering_goes_on(connection: &dyn Connection, ddl: &dyn DdlDialect) {
    setup(
        connection,
        &[
            "CREATE TABLE always_on (id NUMBER GENERATED BY DEFAULT AS IDENTITY, note VARCHAR2(9))",
            "CREATE TABLE on_null (id NUMBER GENERATED BY DEFAULT ON NULL AS IDENTITY, note VARCHAR2(9))",
            "INSERT INTO always_on VALUES (40, 'a')",
            "INSERT INTO on_null VALUES (70, 'a')",
        ],
    )
    .await;
    let mut copied = definition(connection, "ALWAYS_ON").await;
    copied.columns[0].attributes.identity = tablepro_core::ddl::IdentityStyle::GeneratedAlways;
    apply(connection, ddl.plan_restart_identity(&copied).expect("a plan"))
        .await
        .expect("a restart");
    let kept = definition(connection, "ON_NULL").await;
    apply(connection, ddl.plan_restart_identity(&kept).expect("a plan"))
        .await
        .expect("a restart");
    setup(
        connection,
        &[
            "INSERT INTO always_on (note) VALUES ('b')",
            "INSERT INTO on_null VALUES (NULL, 'b')",
        ],
    )
    .await;
    assert_eq!(text(&scalar(connection, "SELECT MAX(id) FROM always_on").await), "41");
    assert_eq!(text(&scalar(connection, "SELECT MAX(id) FROM on_null").await), "71");
    let always = definition(connection, "ALWAYS_ON").await;
    assert_eq!(
        always.columns[0].attributes.identity,
        tablepro_core::ddl::IdentityStyle::GeneratedAlways
    );
    // The server keeps the number it went on with as the column's start.
    let after = definition(connection, "ON_NULL").await.columns[0].attributes.clone();
    let before = &kept.columns[0].attributes;
    assert_eq!((after.identity, &after.unmodeled), (before.identity, &before.unmodeled));
    assert_eq!(after.identity_seed.expect("a start").seed(), "71");
}
