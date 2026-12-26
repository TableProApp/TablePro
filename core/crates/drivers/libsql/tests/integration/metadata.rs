//! What the sidebar and the structure tab read from a libSQL server.

use tablepro_core::Value;
use tablepro_core::meta::{ObjectKind, ObjectScope, RowIdentity};
use tablepro_core::value::{UndecodableReason, UndecodedValue};

use crate::support::{CALL, connect, rows, setup, start, table, within};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_sidebar_and_the_structure_tab_see_what_the_database_holds() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE parents (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE)",
            "CREATE TABLE children (a INTEGER, b TEXT, parent INTEGER REFERENCES parents (id) ON DELETE CASCADE, \
             PRIMARY KEY (a, b)) WITHOUT ROWID",
            "CREATE INDEX children_by_parent ON children (parent)",
            "CREATE VIEW names AS SELECT name FROM parents",
            "CREATE TRIGGER parents_audit AFTER INSERT ON parents BEGIN SELECT 1; END",
        ],
    )
    .await;

    let mut objects: Vec<(String, ObjectKind)> = connection
        .list_objects(&ObjectScope::DefaultSchema, within(CALL))
        .await
        .expect("the objects")
        .into_iter()
        .map(|object| (object.name, object.kind))
        .collect();
    objects.sort_by(|a, b| a.0.cmp(&b.0));
    let children = connection
        .fetch_table_definition(&table("children"), within(CALL))
        .await
        .expect("the definition");
    let identity = connection
        .row_identity(&table("children"), within(CALL))
        .await
        .expect("the identity");
    let inbound = connection
        .fetch_inbound_foreign_keys(&table("parents"), within(CALL))
        .await
        .expect("the inbound keys");

    let named = |name: &str, kind| (name.to_owned(), kind);
    assert_eq!(
        objects,
        [
            named("children", ObjectKind::Table),
            named("names", ObjectKind::View),
            named("parents", ObjectKind::Table),
            named("parents_audit", ObjectKind::Trigger),
        ]
    );
    assert_eq!(children.columns.len(), 3);
    assert_eq!(children.foreign_keys.len(), 1);
    assert!(children.indexes.iter().any(|index| index.name == "children_by_parent"));
    assert_eq!(
        identity,
        RowIdentity::UniqueKey {
            columns: vec!["a".to_owned(), "b".to_owned()]
        }
    );
    assert_eq!(inbound.len(), 1);
    assert_eq!(connection.server_info().product, "libSQL");
    let (major, minor) = fixture.version().sqlite();
    assert_eq!(
        (connection.server_info().major, connection.server_info().minor),
        (major, minor)
    );
    connection.close().await.expect("a close");
}

/// A NULL in a cell would say the column holds nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_infinity_reads_as_unreadable_and_not_as_null() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;

    let read = rows(connection.as_ref(), "SELECT 9e999, -9e999, NULL, 9223372036854775807").await;

    let infinity = Value::Undecodable(Box::new(UndecodedValue {
        type_name: "REAL".to_owned(),
        reason: UndecodableReason::OutOfRange,
    }));
    assert_eq!(
        read,
        [vec![infinity.clone(), infinity, Value::Null, Value::Int(i64::MAX)]]
    );
    connection.close().await.expect("a close");
}
