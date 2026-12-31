//! The InfluxDB driver against a real server. Each test starts its own
//! container and is ignored without Docker.

use tablepro_core::meta::ObjectScope;
use tablepro_core::{RowLimit, TableRef, Value};
use tablepro_test_fixtures::InfluxFixture;

use crate::support::{CALL, connect, start, statement, within};

#[tokio::test]
#[ignore = "requires docker"]
async fn connects_and_reports_the_server_version() {
    let fixture = start().await;
    let connection = connect(&fixture).await;

    let server = connection.server_info();
    assert_eq!(server.product, "InfluxDB");
    let (major, minor) = fixture.version().reported();
    assert_eq!((server.major, server.minor), (major, minor), "{}", server.version);

    connection.close().await.expect("close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn lists_the_seeded_database() {
    let fixture = start().await;
    let connection = connect(&fixture).await;

    let names: Vec<String> = connection
        .list_schemas(within(CALL))
        .await
        .expect("the databases")
        .into_iter()
        .map(|schema| schema.name)
        .collect();

    assert!(names.contains(&InfluxFixture::DATABASE.to_owned()), "{names:?}");

    connection.close().await.expect("close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn lists_the_measurements_in_the_database() {
    let fixture = start().await;
    let connection = connect(&fixture).await;

    let scope = ObjectScope::Schema(InfluxFixture::DATABASE.to_owned());
    let names: Vec<String> = connection
        .list_objects(&scope, within(CALL))
        .await
        .expect("the measurements")
        .into_iter()
        .map(|object| object.name)
        .collect();

    assert!(names.contains(&InfluxFixture::CPU_MEASUREMENT.to_owned()), "{names:?}");
    assert!(names.contains(&InfluxFixture::MEM_MEASUREMENT.to_owned()), "{names:?}");

    connection.close().await.expect("close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn fetches_the_columns_of_a_measurement() {
    let fixture = start().await;
    let connection = connect(&fixture).await;

    let table = TableRef::new(Some(InfluxFixture::DATABASE.to_owned()), InfluxFixture::CPU_MEASUREMENT);
    let names: Vec<String> = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("the columns")
        .into_iter()
        .map(|column| column.name)
        .collect();

    for expected in ["time", "host", "usage", "count"] {
        assert!(
            names.iter().any(|name| name == expected),
            "{expected} missing from {names:?}"
        );
    }

    connection.close().await.expect("close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn reads_rows_and_a_large_integer_field_survives() {
    let fixture = start().await;
    let connection = connect(&fixture).await;

    // `db` is empty on a read, so the measurement is named in full.
    let result = connection
        .query_bound(
            &statement(r#"SELECT * FROM "tablepro".."cpu""#),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await
        .expect("a read");

    assert!(!result.rows.is_empty(), "no rows read");
    let count = result
        .columns
        .iter()
        .position(|column| column.name == "count")
        .expect("a count column");
    let big = Value::Int(InfluxFixture::BIG_INT_FIELD);
    assert!(
        result.rows.iter().any(|row| row.get(count) == Some(&big)),
        "the 64-bit field did not survive: {:?}",
        result.rows
    );

    connection.close().await.expect("close");
}
