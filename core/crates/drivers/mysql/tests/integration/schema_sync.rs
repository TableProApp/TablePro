//! One database made like another by the plan of a schema sync, run
//! against both servers.

use tablepro_core::ddl::TableDefinition;
use tablepro_core::meta::ObjectScope;
use tablepro_core::schema_diff::{
    SchemaDiff, SchemaDiffNote, SchemaDiffOptions, SchemaSide, SyncRefusal, TableDiffStatus, diff_schemas,
    plan_schema_sync,
};
use tablepro_core::{Connection, TableRef};
use tablepro_test_fixtures::MysqlFlavour;

use crate::support::{CALL, FLAVOURS, connect, connect_root, rows, scalar, setup, start, text, within};

async fn read(connection: &dyn Connection, schema: &str) -> Vec<TableDefinition> {
    let listed = rows(
        connection,
        &format!("SELECT table_name FROM information_schema.tables WHERE table_schema = '{schema}' ORDER BY 1"),
    )
    .await;
    let mut tables = Vec::new();
    for row in &listed {
        let table = TableRef::new(Some(schema.to_owned()), text(&row[0]));
        let definition = connection.fetch_table_definition(&table, within(CALL)).await;
        tables.push(definition.expect("the definition"));
    }
    tables
}

async fn compared(connection: &dyn Connection) -> SchemaDiff {
    let (source, target) = (read(connection, "staging").await, read(connection, "live").await);
    let side = |schema, tables| SchemaSide {
        schema: Some(schema),
        tables,
        unreadable: &[],
        other_kinds: &[],
        complete: true,
    };
    let dialect = connection.dialect();
    diff_schemas(
        side("staging", &source),
        side("live", &target),
        &SchemaDiffOptions::default(),
        dialect.ddl().expect("MySQL plans its DDL"),
    )
}

/// Make `live` like `staging` and check that a second look finds them
/// identical.
async fn synced(connection: &dyn Connection) {
    let diff = compared(connection).await;
    let dialect = connection.dialect();
    let plan = plan_schema_sync(&diff, dialect.ddl().expect("MySQL plans its DDL"));
    assert_eq!(plan.refused, []);
    for step in plan.steps {
        let sql = step.plan.preview();
        connection
            .write_batch(&step.plan.into_write_batch(step.table), within(CALL))
            .await
            .expect(&sql);
    }
    let left = compared(connection).await;
    assert!(
        left.tables
            .iter()
            .all(|table| table.status == TableDiffStatus::Identical),
        "{left:#?}"
    );
}

const SCHEMAS: &[&str] = &["CREATE DATABASE staging", "CREATE DATABASE live"];

/// The server holds the index a foreign key uses, on both of its ends
/// (error 1553).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_index_a_foreign_key_uses_is_replaced() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect_root(&fixture).await;
        setup(connection.as_ref(), SCHEMAS).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE staging.customers (id int PRIMARY KEY, code int NOT NULL, region int NOT NULL, \
                 UNIQUE KEY customers_code (region), UNIQUE KEY customers_only (code))",
                "CREATE TABLE staging.orders (id int PRIMARY KEY, code int, placed int, \
                 KEY orders_code (code, placed DESC), \
                 CONSTRAINT orders_customer FOREIGN KEY (code) REFERENCES staging.customers (code))",
                "CREATE TABLE live.customers (id int PRIMARY KEY, code int NOT NULL, region int NOT NULL, \
                 UNIQUE KEY customers_code (code))",
                "CREATE TABLE live.orders (id int PRIMARY KEY, code int, placed int, KEY orders_code (code), \
                 CONSTRAINT orders_customer FOREIGN KEY (code) REFERENCES live.customers (code))",
                "INSERT INTO live.customers VALUES (1, 7, 1)",
                "INSERT INTO live.orders VALUES (1, 7, 1)",
            ],
        )
        .await;

        synced(connection.as_ref()).await;

        let kept = "SELECT COUNT(*) FROM live.orders o JOIN live.customers c ON c.code = o.code";
        assert_eq!(text(&scalar(connection.as_ref(), kept).await), "1", "{flavour:?}");
    }
}

/// A new table has the source's engine. One that exists keeps its own,
/// and a comment on an index is not a difference by default.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_engine_is_copied_and_noted() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect_root(&fixture).await;
        setup(connection.as_ref(), SCHEMAS).await;
        setup(
            connection.as_ref(),
            &[
                "CREATE TABLE staging.notes (id int PRIMARY KEY, body text, FULLTEXT KEY notes_body (body), \
                 KEY notes_id (id) COMMENT 'by id') ENGINE = MyISAM",
            ],
        )
        .await;
        synced(connection.as_ref()).await;

        setup(
            connection.as_ref(),
            &[
                "ALTER TABLE live.notes ENGINE = InnoDB",
                "ALTER TABLE live.notes DROP KEY notes_id, ADD KEY notes_id (id)",
            ],
        )
        .await;
        let diff = compared(connection.as_ref()).await;

        assert_eq!(diff.tables[0].changes, None, "{flavour:?}");
        assert_eq!(
            diff.tables[0].notes,
            [SchemaDiffNote::EngineDiffers {
                source: "MyISAM".to_owned(),
                target: "InnoDB".to_owned(),
            }],
            "{flavour:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_new_partitioned_table_is_refused_and_one_that_exists_is_changed() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let connection = connect_root(&fixture).await;
        setup(connection.as_ref(), SCHEMAS).await;
        setup(
            connection.as_ref(),
            &["CREATE TABLE staging.logs (id int PRIMARY KEY, note text) PARTITION BY HASH (id) PARTITIONS 4"],
        )
        .await;
        let diff = compared(connection.as_ref()).await;
        let plan = plan_schema_sync(&diff, connection.dialect().ddl().expect("MySQL plans its DDL"));
        assert_eq!(plan.steps, [], "{flavour:?}");
        assert_eq!(plan.refused[0].refusal, SyncRefusal::Partitioned, "{flavour:?}");

        setup(
            connection.as_ref(),
            &["CREATE TABLE live.logs (id int PRIMARY KEY) PARTITION BY HASH (id) PARTITIONS 4"],
        )
        .await;
        synced(connection.as_ref()).await;
    }
}

/// A compare drops no table on the word of a login that misses some.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_misses_tables_says_so() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let root = connect_root(&fixture).await;
        setup(root.as_ref(), SCHEMAS).await;
        setup(
            root.as_ref(),
            &[
                "CREATE TABLE staging.seen (id int)",
                "CREATE TABLE staging.hidden (id int)",
                "GRANT SELECT ON staging.seen TO 'tablepro'@'%'",
                "GRANT SELECT ON live.* TO 'tablepro'@'%'",
            ],
        )
        .await;
        let owner = connect(&fixture, false).await;
        let schema = |name: &str| ObjectScope::Schema(name.to_owned());
        let complete = async |connection: &dyn Connection, scope: ObjectScope| {
            connection
                .lists_every_table(&scope, within(CALL))
                .await
                .expect("an answer")
        };

        assert!(complete(root.as_ref(), schema("staging")).await, "{flavour:?}");
        assert!(
            complete(owner.as_ref(), ObjectScope::DefaultSchema).await,
            "{flavour:?}"
        );
        assert!(complete(owner.as_ref(), schema("live")).await, "{flavour:?}");
        let listed = owner
            .list_objects(&schema("staging"), within(CALL))
            .await
            .expect("the objects");
        let names: Vec<&str> = listed.iter().map(|object| object.name.as_str()).collect();
        assert_eq!(names, ["seen"], "{flavour:?}");
        assert!(!complete(owner.as_ref(), schema("staging")).await, "{flavour:?}");
    }
}

/// A role's rights are the login's while the role is active. Administration
/// tools escape the wildcards in the name of a granted database.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_reads_through_a_role_sees_every_table() {
    for (flavour, word) in [(MysqlFlavour::Mysql, "TO"), (MysqlFlavour::Mariadb, "FOR")] {
        let fixture = start(flavour).await;
        let root = connect_root(&fixture).await;
        setup(root.as_ref(), SCHEMAS).await;
        setup(
            root.as_ref(),
            &[
                "CREATE DATABASE live_copy",
                "CREATE ROLE reader",
                "GRANT SELECT ON staging.* TO reader",
                "GRANT SELECT ON `live\\_copy`.* TO reader",
                "GRANT reader TO 'tablepro'@'%'",
            ],
        )
        .await;
        let complete = async |schema: &str| {
            let login = connect(&fixture, false).await;
            let scope = ObjectScope::Schema(schema.to_owned());
            login.lists_every_table(&scope, within(CALL)).await.expect("an answer")
        };

        assert!(!complete("staging").await, "{flavour:?}");
        setup(
            root.as_ref(),
            &[&format!("SET DEFAULT ROLE reader {word} 'tablepro'@'%'")],
        )
        .await;
        assert!(complete("staging").await, "{flavour:?}");
        assert!(complete("live_copy").await, "{flavour:?}");
    }
}

/// A grant on one column lists that one alone, and the others are no
/// columns to drop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_may_read_one_column_says_so() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let root = connect_root(&fixture).await;
        setup(root.as_ref(), SCHEMAS).await;
        setup(
            root.as_ref(),
            &[
                "CREATE TABLE staging.seen (id int PRIMARY KEY, note text)",
                "CREATE TABLE staging.narrow (id int PRIMARY KEY, secret text)",
                "CREATE TABLE staging.emptied (id int PRIMARY KEY, secret text)",
                "GRANT SELECT ON staging.seen TO 'tablepro'@'%'",
                "GRANT SELECT (id) ON staging.narrow TO 'tablepro'@'%'",
                "GRANT SELECT (id), DELETE ON staging.emptied TO 'tablepro'@'%'",
            ],
        )
        .await;
        let reader = connect(&fixture, false).await;
        let scope = ObjectScope::Schema("staging".to_owned());
        let complete = reader.lists_every_table(&scope, within(CALL)).await;
        assert!(!complete.expect("an answer"), "{flavour:?}");
        let hides = async |name: &str| {
            let table = TableRef::new(Some("staging".to_owned()), name);
            reader.hides_parts_of(&table, within(CALL)).await
        };

        assert_eq!(hides("seen").await, Ok(false), "{flavour:?}");
        for name in ["narrow", "emptied"] {
            let answer = hides(name).await;
            assert!(!matches!(answer, Ok(false)), "{flavour:?}, {name}: {answer:?}");
        }
    }
}

/// MariaDB keeps a key's rules from a login that may only read, and a
/// compare took the key for missing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_may_only_read_sees_the_foreign_keys() {
    for flavour in FLAVOURS {
        let fixture = start(flavour).await;
        let root = connect_root(&fixture).await;
        setup(root.as_ref(), SCHEMAS).await;
        setup(
            root.as_ref(),
            &[
                "CREATE TABLE staging.parents (id int PRIMARY KEY)",
                "CREATE TABLE staging.children (id int PRIMARY KEY, a int, b int, c int,
                 CONSTRAINT plain FOREIGN KEY (a) REFERENCES parents (id),
                 CONSTRAINT `od``d` FOREIGN KEY (b) REFERENCES parents (id) ON DELETE CASCADE ON UPDATE SET NULL,
                 CONSTRAINT held FOREIGN KEY (c) REFERENCES parents (id) ON DELETE NO ACTION)",
                "GRANT SELECT ON staging.* TO 'tablepro'@'%'",
            ],
        )
        .await;
        let reader = connect(&fixture, false).await;
        let keys = async |connection: &dyn Connection| {
            let table = TableRef::new(Some("staging".to_owned()), "children");
            let definition = connection.fetch_table_definition(&table, within(CALL)).await;
            definition.expect("the definition").foreign_keys
        };

        let seen = keys(reader.as_ref()).await;

        assert_eq!(seen.len(), 3, "{flavour:?}");
        assert_eq!(seen, keys(root.as_ref()).await, "{flavour:?}");
    }
}
