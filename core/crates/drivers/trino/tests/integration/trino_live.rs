//! Trino against a coordinator the fixture starts. Each test boots its
//! own container, so all are ignored without Docker.

use tablepro_core::meta::ObjectScope;
use tablepro_core::{Value, WriteKind};
use tablepro_test_fixtures::TrinoFixture;

use crate::support::{CALL, connect, rows, scalar, start, within, write};

fn names(values: &[Value]) -> Vec<String> {
    values
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn first_column(rows: &[Vec<Value>]) -> Vec<Value> {
    rows.iter().filter_map(|row| row.first().cloned()).collect()
}

#[tokio::test]
#[ignore = "requires docker"]
async fn connects_and_reports_the_coordinator() {
    let fixture = start().await;
    let connection = connect(&fixture, TrinoFixture::TPCH_CATALOG, true).await;

    let server = connection.server_info();
    assert_eq!(server.product, "Trino");
    assert!(server.major > 0, "{server:?}");
    assert!(matches!(
        scalar(connection.as_ref(), "SELECT version()").await,
        Value::Text(_)
    ));

    connection.close().await.expect("close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn lists_tpch_schemas_and_tables() {
    let fixture = start().await;
    let connection = connect(&fixture, TrinoFixture::TPCH_CATALOG, true).await;

    let schemas: Vec<String> = connection
        .list_schemas(within(CALL))
        .await
        .expect("schemas")
        .into_iter()
        .map(|schema| schema.name)
        .collect();
    assert!(schemas.iter().any(|name| name == "tiny"), "{schemas:?}");

    let tables: Vec<String> = connection
        .list_objects(&ObjectScope::Schema("tiny".to_owned()), within(CALL))
        .await
        .expect("tables")
        .into_iter()
        .map(|object| object.name)
        .collect();
    assert!(tables.iter().any(|name| name == "nation"), "{tables:?}");
    assert!(tables.iter().any(|name| name == "region"), "{tables:?}");

    connection.close().await.expect("close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn reads_rows_and_a_big_integer_round_trips() {
    let fixture = start().await;
    let connection = connect(&fixture, TrinoFixture::TPCH_CATALOG, true).await;

    let regions = rows(
        connection.as_ref(),
        "SELECT name FROM tpch.tiny.region ORDER BY regionkey",
    )
    .await;
    assert_eq!(regions.len(), 5, "{regions:?}");
    assert!(names(&first_column(&regions)).iter().any(|name| name == "ASIA"));

    // A bigint past 2^53 must survive the JSON the coordinator sends.
    let big = scalar(connection.as_ref(), "SELECT CAST(9007199254740993 AS bigint)").await;
    assert_eq!(big, Value::Int(9_007_199_254_740_993));

    connection.close().await.expect("close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn writes_then_reads_back_from_the_memory_catalog() {
    let fixture = start().await;
    let connection = connect(&fixture, TrinoFixture::MEMORY_CATALOG, false).await;

    write(
        connection.as_ref(),
        WriteKind::SchemaChanges,
        &[
            "CREATE SCHEMA IF NOT EXISTS memory.tablepro",
            "CREATE TABLE memory.tablepro.items (id bigint, label varchar)",
        ],
    )
    .await;
    write(
        connection.as_ref(),
        WriteKind::RowChanges,
        &["INSERT INTO memory.tablepro.items VALUES (1, 'alpha'), (2, 'beta')"],
    )
    .await;

    let back = rows(
        connection.as_ref(),
        "SELECT id, label FROM memory.tablepro.items ORDER BY id",
    )
    .await;
    assert_eq!(
        back,
        vec![
            vec![Value::Int(1), Value::Text("alpha".to_owned())],
            vec![Value::Int(2), Value::Text("beta".to_owned())],
        ]
    );

    connection.close().await.expect("close");
}
