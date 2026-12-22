//! The catalogue as the sidebar, the grid and the structure tab read it.

use tablepro_core::ddl::{IdentityStyle, ReferentialAction};
use tablepro_core::meta::{
    EngineRowId, IndexInfo, IndexKey, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate, RowIdentity, TableInfo,
    TableRef,
};
use tablepro_core::{Connection, DriverError, RowLimit, Value};

use crate::sqlite_engine::create_database;
use crate::support::{TestFile, apply, call, query, statement};

fn table(name: &str) -> TableRef {
    TableRef::unqualified(name)
}

async fn index(connection: &dyn Connection, table_name: &str, name: &str) -> IndexInfo {
    connection
        .fetch_indexes(&table(table_name), call())
        .await
        .unwrap()
        .into_iter()
        .find(|index| index.name == name)
        .unwrap()
}

#[tokio::test]
async fn expression_desc_partial_index_keys() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (a TEXT, \"b,c\" INTEGER)",
            "CREATE INDEX i ON t (substr(a, 1, 3), \"b,c\" DESC) WHERE a <> 'x,y'",
        ],
    )
    .await
    .unwrap();

    let index = index(connection.as_ref(), "t", "i").await;

    assert_eq!(
        index.keys,
        [
            IndexKey::Expression {
                sql: "substr(a, 1, 3)".to_owned(),
                descending: false
            },
            IndexKey::Column {
                name: "b,c".to_owned(),
                descending: true
            },
        ]
    );
    assert_eq!(index.predicate.as_deref(), Some("a <> 'x,y'"));
    assert!(!index.unique && !index.primary);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn an_attached_index_statement_names_its_schema() {
    let file = TestFile::new().await;
    let other = file.directory().join("other.sqlite3");
    create_database(&other).await.unwrap();
    let connection = file.open().await;
    let attach = format!("ATTACH DATABASE '{}' AS archive", other.display());
    query(connection.as_ref(), &attach).await;
    query(
        connection.as_ref(),
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)",
    )
    .await;
    query(
        connection.as_ref(),
        "CREATE TABLE archive.people (id INTEGER PRIMARY KEY, name TEXT)",
    )
    .await;
    query(connection.as_ref(), "CREATE INDEX archive.by_name ON people (name)").await;
    let archived = TableRef::new(Some("archive".to_owned()), "people");

    let read = connection.fetch_indexes(&archived, call()).await.unwrap();
    let statement = read
        .iter()
        .find(|index| index.name == "by_name")
        .and_then(|index| index.definition.clone())
        .expect("a statement");
    query(connection.as_ref(), "DROP INDEX archive.by_name").await;
    query(connection.as_ref(), &statement).await;

    assert_eq!(statement, "CREATE INDEX \"archive\".by_name ON people (name)");
    assert_eq!(connection.fetch_indexes(&archived, call()).await.unwrap(), read);
    assert!(
        connection
            .fetch_indexes(&table("people"), call())
            .await
            .unwrap()
            .iter()
            .all(|index| index.name != "by_name")
    );
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_main_index_statement_is_not_caught_by_a_temp_table() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    query(
        connection.as_ref(),
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)",
    )
    .await;
    query(connection.as_ref(), "CREATE INDEX by_name ON people (name)").await;
    query(connection.as_ref(), "CREATE TEMP TABLE people (id INTEGER, name TEXT)").await;
    let main = TableRef::new(Some("main".to_owned()), "people");
    let read = connection.fetch_indexes(&main, call()).await.unwrap();
    let statement = read
        .iter()
        .find(|index| index.name == "by_name")
        .and_then(|index| index.definition.clone())
        .expect("a statement");

    query(connection.as_ref(), "DROP INDEX main.by_name").await;
    query(connection.as_ref(), &statement).await;

    assert_eq!(statement, "CREATE INDEX \"main\".by_name ON people (name)");
    assert_eq!(connection.fetch_indexes(&main, call()).await.unwrap(), read);
    let temp = TableRef::new(Some("temp".to_owned()), "people");
    assert!(connection.fetch_indexes(&temp, call()).await.unwrap().is_empty());
    connection.close().await.unwrap();
}

#[tokio::test]
async fn views_listed_and_attached_schema_listed() {
    let file = TestFile::new().await;
    let other = file.directory().join("other.sqlite3");
    create_database(&other).await.unwrap();
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE people (id INTEGER PRIMARY KEY)",
            "CREATE VIEW everyone AS SELECT * FROM people",
        ],
    )
    .await
    .unwrap();
    let attach = format!("ATTACH DATABASE '{}' AS archive", other.display());
    connection
        .query_bound(&statement(&attach), RowLimit::EDITOR_DEFAULT, call())
        .await
        .unwrap();
    query(connection.as_ref(), "CREATE TABLE archive.old_people (id INTEGER)").await;

    let schemas = connection.list_schemas(call()).await.unwrap();
    let main_objects = connection
        .list_objects(&ObjectScope::DefaultSchema, call())
        .await
        .unwrap();
    let archived = connection
        .list_objects(&ObjectScope::Schema("archive".to_owned()), call())
        .await
        .unwrap();

    let names: Vec<(&str, bool)> = schemas
        .iter()
        .map(|schema| (schema.name.as_str(), schema.is_default))
        .collect();
    assert_eq!(names, [("main", true), ("archive", false)]);
    let listed: Vec<(&str, ObjectKind)> = main_objects
        .iter()
        .map(|object| (object.name.as_str(), object.kind))
        .collect();
    assert_eq!(listed, [("everyone", ObjectKind::View), ("people", ObjectKind::Table)]);
    assert!(main_objects.iter().all(|object| object.schema.is_none()));
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].schema.as_deref(), Some("archive"));
    let archived_columns = connection
        .fetch_columns(&TableRef::new(Some("archive".to_owned()), "old_people"), call())
        .await
        .unwrap();
    assert_eq!(archived_columns.len(), 1);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn rowid_identity_for_keyless_table() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE loose (a TEXT, b TEXT)",
            "CREATE VIEW loose_view AS SELECT * FROM loose",
            "CREATE TABLE shadowed (rowid TEXT, b TEXT)",
        ],
    )
    .await
    .unwrap();

    let identity = connection.row_identity(&table("loose"), call()).await.unwrap();
    let view = connection.row_identity(&table("loose_view"), call()).await.unwrap();
    let shadowed = connection.row_identity(&table("shadowed"), call()).await.unwrap();

    assert_eq!(identity, RowIdentity::EngineRowId(EngineRowId::SqliteRowid));
    assert_eq!(view, RowIdentity::Unordered, "a view has no rowid");
    assert_eq!(shadowed, RowIdentity::Unordered, "a column named rowid hides the rowid");
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_unique_index_over_not_null_columns_identifies_rows() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE codes (code TEXT NOT NULL, region TEXT NOT NULL, note TEXT)",
            "CREATE UNIQUE INDEX codes_partial ON codes (note) WHERE note IS NOT NULL",
            "CREATE UNIQUE INDEX codes_key ON codes (region, code)",
        ],
    )
    .await
    .unwrap();

    let identity = connection.row_identity(&table("codes"), call()).await.unwrap();

    assert_eq!(
        identity,
        RowIdentity::UniqueKey {
            columns: vec!["region".to_owned(), "code".to_owned()]
        }
    );
    connection.close().await.unwrap();
}

#[tokio::test]
async fn autoincrement_detected_via_sqlite_sequence() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT)",
            "INSERT INTO t (name) VALUES ('a')",
        ],
    )
    .await
    .unwrap();

    let columns = connection.fetch_columns(&table("t"), call()).await.unwrap();

    assert!(columns[0].is_auto_increment, "the AUTOINCREMENT id was not flagged");
    assert!(!columns[1].is_auto_increment);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn integer_primary_key_no_autoincrement_is_rowid_alias() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &["CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT)"],
    )
    .await
    .unwrap();

    let columns = connection.fetch_columns(&table("t"), call()).await.unwrap();
    let indexes = connection.fetch_indexes(&table("t"), call()).await.unwrap();

    assert!(columns[0].is_auto_increment);
    assert!(columns[0].primary_key);
    let primary: Vec<&IndexInfo> = indexes.iter().filter(|index| index.primary).collect();
    assert_eq!(primary.len(), 1, "the rowid key has no index, so one is shown for it");
    assert_eq!(primary[0].key_columns(), ["id"]);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn integer_primary_key_with_default_still_numbers_itself() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (id INTEGER PRIMARY KEY DEFAULT 5, name TEXT)",
            "INSERT INTO t (name) VALUES ('a'), ('b')",
        ],
    )
    .await
    .unwrap();

    let columns = connection.fetch_columns(&table("t"), call()).await.unwrap();
    let stored = query(connection.as_ref(), "SELECT id FROM t ORDER BY id").await;

    assert_eq!(stored.rows, [[Value::Int(1)], [Value::Int(2)]]);
    assert!(columns[0].is_auto_increment);
    connection.close().await.unwrap();
}

/// SQLite stores NULL in a key it does not number, which shows the
/// column is not the rowid. DESC in a table PRIMARY KEY keeps the alias.
#[tokio::test]
async fn integer_primary_key_desc_on_the_column_is_not_the_rowid() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (id INTEGER PRIMARY KEY DESC, name TEXT)",
            "CREATE TABLE u (id INTEGER, name TEXT, PRIMARY KEY (id DESC))",
            "INSERT INTO t (name) VALUES ('a')",
            "INSERT INTO u (name) VALUES ('a')",
        ],
    )
    .await
    .unwrap();

    let descending = connection.fetch_table_definition(&table("t"), call()).await.unwrap();
    let table_key = connection.fetch_table_definition(&table("u"), call()).await.unwrap();
    let stored = query(connection.as_ref(), "SELECT (SELECT id FROM t), (SELECT id FROM u)").await;

    assert_eq!(stored.rows[0], [Value::Null, Value::Int(1)]);
    let id = &descending.columns[0];
    assert!(
        !id.info.is_auto_increment,
        "PRIMARY KEY DESC was read as numbering itself"
    );
    assert_eq!(id.attributes.identity, IdentityStyle::None);
    assert!(id.info.primary_key);
    let alias = &table_key.columns[0];
    assert!(alias.info.is_auto_increment);
    assert_eq!(alias.attributes.identity, IdentityStyle::SqliteRowidAlias);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn composite_primary_key_no_auto_increment() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &["CREATE TABLE t (a INTEGER, b TEXT, PRIMARY KEY (a, b))"],
    )
    .await
    .unwrap();

    let columns = connection.fetch_columns(&table("t"), call()).await.unwrap();
    let identity = connection.row_identity(&table("t"), call()).await.unwrap();

    assert!(!columns[0].is_auto_increment);
    assert!(!columns[1].is_auto_increment);
    assert_eq!(
        identity,
        RowIdentity::UniqueKey {
            columns: vec!["a".to_owned(), "b".to_owned()]
        }
    );
    connection.close().await.unwrap();
}

#[tokio::test]
async fn column_named_autoincrement_substring_is_not_flagged() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &["CREATE TABLE t (id INTEGER PRIMARY KEY, autoincrementflag INTEGER)"],
    )
    .await
    .unwrap();

    let columns = connection.fetch_columns(&table("t"), call()).await.unwrap();

    assert!(columns[0].is_auto_increment, "id is INTEGER PRIMARY KEY, the rowid");
    assert!(!columns[1].is_auto_increment);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_table_with_an_embedded_quote_in_its_name_reads() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE \"weird\"\"name\" (i INTEGER)",
            "INSERT INTO \"weird\"\"name\" VALUES (1), (2)",
        ],
    )
    .await
    .unwrap();

    let columns = connection.fetch_columns(&table("weird\"name"), call()).await.unwrap();
    let dialect = connection.dialect();
    let rows = query(
        connection.as_ref(),
        &format!("SELECT * FROM {}", dialect.qualify(&table("weird\"name"))),
    )
    .await;

    assert_eq!(columns.len(), 1);
    assert_eq!(rows.rows.len(), 2);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn foreign_keys_read_with_their_actions_and_implied_parent_key() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE people (id INTEGER PRIMARY KEY)",
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, person INTEGER REFERENCES people ON DELETE CASCADE)",
        ],
    )
    .await
    .unwrap();

    let keys = connection.fetch_foreign_keys(&table("orders"), call()).await.unwrap();

    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].ref_table, "people");
    assert_eq!(keys[0].columns, ["person"]);
    assert_eq!(
        keys[0].ref_columns,
        ["id"],
        "a key naming no column points at the primary key"
    );
    assert_eq!(keys[0].on_delete, Some(ReferentialAction::Cascade));
    assert_eq!(keys[0].on_update, Some(ReferentialAction::NoAction));
    connection.close().await.unwrap();
}

#[tokio::test]
async fn table_estimate_reads_sqlite_stat1() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (a INTEGER)",
            "CREATE INDEX t_a ON t (a)",
            "INSERT INTO t SELECT value FROM json_each('[1,2,3,4,5]')",
        ],
    )
    .await
    .unwrap();
    let before = connection.table_estimate(&table("t"), call()).await.unwrap();
    apply(connection.as_ref(), &["ANALYZE"]).await.unwrap();

    let after = connection.table_estimate(&table("t"), call()).await.unwrap();

    assert_eq!(before.rows, RowCountEstimate::Unknown);
    assert_eq!(after.rows, RowCountEstimate::Approximate(5));
    connection.close().await.unwrap();
}

/// `dbstat` counts the table's own b-tree and every index on it, a
/// UNIQUE constraint's automatic one too, in the schema that holds it.
#[tokio::test]
async fn table_info_counts_the_table_and_its_indexes() {
    let file = TestFile::new().await;
    let other = file.directory().join("other.sqlite3");
    create_database(&other).await.unwrap();
    let connection = file.open().await;
    let names: Vec<String> = (1..=2000).map(|n| n.to_string()).collect();
    for statement in [
        format!("ATTACH DATABASE '{}' AS archive", other.display()),
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)".to_owned(),
        "CREATE VIEW people_view AS SELECT id FROM people".to_owned(),
        "CREATE TABLE archive.people (id INTEGER PRIMARY KEY, name TEXT UNIQUE)".to_owned(),
        "CREATE INDEX archive.by_name ON people (name)".to_owned(),
        format!(
            "INSERT INTO archive.people (name) SELECT 'person ' || value FROM json_each('[{}]')",
            names.join(",")
        ),
    ] {
        query(connection.as_ref(), &statement).await;
    }
    let compiled = query(
        connection.as_ref(),
        "SELECT count(*) FROM pragma_compile_options WHERE compile_options = 'ENABLE_DBSTAT_VTAB'",
    )
    .await;

    let archived = connection
        .table_info(&TableRef::new(Some("archive".to_owned()), "people"), call())
        .await
        .unwrap();
    let main = connection.table_info(&table("people"), call()).await.unwrap();
    let view = connection.table_info(&table("people_view"), call()).await.unwrap();
    let missing = connection.table_info(&table("missing"), call()).await.unwrap();

    assert_eq!(view, TableInfo::default());
    assert_eq!(missing, TableInfo::default());
    if compiled.rows != [vec![Value::Int(1)]] {
        // A system SQLite built without dbstat has no sizes to give.
        assert_eq!(archived, TableInfo::default());
        assert_eq!(main, TableInfo::default());
        connection.close().await.unwrap();
        return;
    }
    // The empty table is its root page alone, and its INTEGER PRIMARY KEY
    // is the rowid, not an index.
    let page = main.data_bytes.expect("the root page");
    assert_eq!((main.index_bytes, main.total_bytes), (Some(0), Some(page)));
    let (data, index, total) = (
        archived.data_bytes.expect("data"),
        archived.index_bytes.expect("indexes"),
        archived.total_bytes.expect("total"),
    );
    assert!(data > page && index > 2 * page, "{archived:?}");
    assert_eq!(total, data + index);
    connection.close().await.unwrap();
}

/// A table the user named dbstat hides SQLite's own, so sizes are not known
/// rather than every table's info failing.
#[tokio::test]
async fn a_table_named_dbstat_leaves_the_sizes_unknown() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    for statement in [
        "CREATE TABLE dbstat (id INTEGER)",
        "CREATE TABLE people (id INTEGER PRIMARY KEY)",
    ] {
        query(connection.as_ref(), statement).await;
    }

    let info = connection.table_info(&table("people"), call()).await.unwrap();

    assert_eq!(info, TableInfo::default());
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_missing_table_is_an_error_not_an_empty_list() {
    let file = TestFile::new().await;
    let connection = file.open().await;

    let columns = connection.fetch_columns(&table("nowhere"), call()).await;

    assert!(columns.is_err(), "{columns:?}");
    let count = query(connection.as_ref(), "SELECT count(*) FROM sqlite_schema").await;
    assert_eq!(count.rows[0][0], Value::Int(0));
    connection.close().await.unwrap();
}

#[tokio::test]
async fn triggers_listed_per_schema_with_their_stored_text() {
    let file = TestFile::new().await;
    let other = file.directory().join("other.sqlite3");
    create_database(&other).await.unwrap();
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)",
            "CREATE TABLE log (note TEXT)",
            "CREATE TRIGGER audit AFTER INSERT ON people BEGIN INSERT INTO log VALUES ('new person'); END",
        ],
    )
    .await
    .unwrap();
    let attach = format!("ATTACH DATABASE '{}' AS archive", other.display());
    connection
        .query_bound(&statement(&attach), RowLimit::EDITOR_DEFAULT, call())
        .await
        .unwrap();
    query(connection.as_ref(), "CREATE TABLE archive.old (id INTEGER)").await;
    query(
        connection.as_ref(),
        "CREATE TRIGGER archive.audit AFTER DELETE ON old BEGIN SELECT 'gone'; END",
    )
    .await;

    let main_objects = connection
        .list_objects(&ObjectScope::DefaultSchema, call())
        .await
        .unwrap();
    let archived = connection
        .list_objects(&ObjectScope::Schema("archive".to_owned()), call())
        .await
        .unwrap();
    let main_trigger = main_objects
        .iter()
        .find(|object| object.kind == ObjectKind::Trigger)
        .unwrap();
    assert_eq!(main_trigger, &ObjectInfo::trigger(None, "audit", "people"));
    let archived_trigger = archived
        .iter()
        .find(|object| object.kind == ObjectKind::Trigger)
        .unwrap();
    assert_eq!(
        archived_trigger,
        &ObjectInfo::trigger(Some("archive".to_owned()), "audit", "old")
    );
    assert!(
        main_objects
            .iter()
            .filter(|object| object.kind != ObjectKind::Trigger)
            .all(|object| object.parent_table.is_none())
    );

    let main_text = connection
        .fetch_object_definition(main_trigger, call())
        .await
        .unwrap()
        .expect("the trigger's text");
    assert_eq!(main_text.database, None);
    assert!(
        main_text
            .sql
            .starts_with("CREATE TRIGGER \"main\".audit AFTER INSERT ON people"),
        "{}",
        main_text.sql
    );
    assert!(main_text.sql.ends_with("END;"), "{}", main_text.sql);
    let archived_text = connection
        .fetch_object_definition(archived_trigger, call())
        .await
        .unwrap()
        .expect("the trigger's text");
    assert!(
        archived_text
            .sql
            .starts_with("CREATE TRIGGER \"archive\".audit AFTER DELETE ON old"),
        "{}",
        archived_text.sql
    );

    // Run from the main schema, as an editor tab runs it, the text makes
    // the trigger where it was.
    query(connection.as_ref(), "DROP TRIGGER archive.audit").await;
    query(connection.as_ref(), &archived_text.sql).await;
    let again = connection
        .list_objects(&ObjectScope::Schema("archive".to_owned()), call())
        .await
        .unwrap();
    assert!(again.contains(archived_trigger), "{again:?}");

    let missing = ObjectInfo::trigger(None, "audit", "log");
    assert_eq!(
        connection.fetch_object_definition(&missing, call()).await.unwrap(),
        None
    );
    let table = ObjectInfo::new(None, "people", ObjectKind::Table);
    assert!(matches!(
        connection.fetch_object_definition(&table, call()).await,
        Err(DriverError::Unsupported { .. })
    ));
    connection.close().await.unwrap();
}

/// `pragma_table_list` marks a STRICT table, found as SQLite finds the
/// name: in its own schema when one is named, the first match otherwise.
#[tokio::test]
async fn table_storage_says_which_table_is_strict() {
    let file = TestFile::new().await;
    let other = file.directory().join("other.sqlite3");
    create_database(&other).await.unwrap();
    let connection = file.open().await;
    for statement in [
        format!("ATTACH DATABASE '{}' AS archive", other.display()),
        "CREATE TABLE notes (body TEXT) STRICT".to_owned(),
        "CREATE TABLE plain (body TEXT)".to_owned(),
        "CREATE VIEW notes_view AS SELECT body FROM notes".to_owned(),
        "CREATE TABLE archive.plain (body ANY) STRICT".to_owned(),
    ] {
        query(connection.as_ref(), &statement).await;
    }
    let strict = |table: TableRef| {
        let connection = connection.clone();
        async move { connection.table_storage(&table, call()).await.unwrap().strict }
    };

    assert!(strict(table("notes")).await);
    assert!(strict(table("NOTES")).await, "a name matches without regard to case");
    assert!(!strict(table("plain")).await, "main comes before an attached database");
    assert!(strict(TableRef::new(Some("archive".to_owned()), "plain")).await);
    assert!(!strict(table("notes_view")).await);
    assert!(!strict(table("missing")).await);
    connection.close().await.unwrap();
}
