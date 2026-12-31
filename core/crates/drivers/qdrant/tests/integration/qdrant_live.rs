//! Qdrant against a real server the test starts in Docker.

use tablepro_core::meta::{ObjectScope, TableRef};
use tablepro_core::value::Value;

use crate::support::{self, CALL, within};

#[tokio::test]
#[ignore = "requires docker"]
async fn connects_lists_writes_and_reads_back() {
    let fixture = support::start().await;
    let connection = support::connect(&fixture, false).await;

    assert_eq!(connection.server_info().product, "Qdrant");

    let collection = support::unique("catalog");
    support::write_ok(
        connection.as_ref(),
        &collection,
        &[&format!(
            "PUT /collections/{collection}\n{{\"vectors\": {{\"size\": 4, \"distance\": \"Cosine\"}}}}"
        )],
    )
    .await;
    support::write_ok(
        connection.as_ref(),
        &collection,
        &[&format!(
            "PUT /collections/{collection}/points?wait=true\n\
             {{\"points\": [\
             {{\"id\": 1, \"vector\": [0.1, 0.2, 0.3, 0.4], \"payload\": {{\"city\": \"London\", \"count\": 3}}}}, \
             {{\"id\": 2, \"vector\": [0.2, 0.1, 0.4, 0.3], \"payload\": {{\"city\": \"Paris\", \"count\": 4}}}}\
             ]}}"
        )],
    )
    .await;

    // `default` is the one schema Qdrant shows.
    let schemas = connection.list_schemas(within(CALL)).await.expect("the schemas");
    assert_eq!(
        schemas.iter().map(|schema| schema.name.as_str()).collect::<Vec<_>>(),
        ["default"]
    );

    let objects = connection
        .list_objects(&ObjectScope::DefaultSchema, within(CALL))
        .await
        .expect("the collections");
    assert!(objects.iter().any(|object| object.name == collection), "{objects:?}");

    let table = TableRef::new(Some("default".to_owned()), collection.as_str());
    let columns = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("the columns");
    let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(names, ["id", "city", "count", "vector"]);

    let count = connection
        .count_rows(
            &support::statement(&format!("POST /collections/{collection}/points/count\n{{}}")),
            within(CALL),
        )
        .await
        .expect("a count");
    assert_eq!(count, 2);

    let result = support::query(
        connection.as_ref(),
        &format!("POST /collections/{collection}/points/scroll\n{{\"with_payload\": true, \"limit\": 10}}"),
    )
    .await;
    assert_eq!(result.rows.len(), 2);
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_big_integer_and_object_key_order_survive_the_round_trip() {
    let fixture = support::start().await;
    let connection = support::connect(&fixture, false).await;

    let collection = support::unique("fidelity");
    support::write_ok(
        connection.as_ref(),
        &collection,
        &[&format!(
            "PUT /collections/{collection}\n{{\"vectors\": {{\"size\": 2, \"distance\": \"Dot\"}}}}"
        )],
    )
    .await;
    // `big` is past 2^53, so a driver that round-trips a number through
    // f64 would round it. `doc`'s keys are not alphabetical, so a driver
    // that reserializes an object would sort them. This is bug #5869,
    // proven against a live server.
    support::write_ok(
        connection.as_ref(),
        &collection,
        &[&format!(
            "PUT /collections/{collection}/points?wait=true\n\
             {{\"points\": [{{\"id\": 1, \"vector\": [0.1, 0.2], \"payload\": \
             {{\"big\": 9007199254740993, \"doc\": {{\"zebra\": 9007199254740993, \"alpha\": 42, \"beef\": 7}}}}}}]}}"
        )],
    )
    .await;

    let result = support::query(
        connection.as_ref(),
        &format!(
            "POST /collections/{collection}/points/scroll\n\
             {{\"with_payload\": true, \"with_vector\": false, \"limit\": 10}}"
        ),
    )
    .await;
    assert_eq!(result.rows.len(), 1);
    let column = |name: &str| {
        result
            .columns
            .iter()
            .position(|column| column.name == name)
            .unwrap_or_else(|| panic!("no {name} column in {:?}", result.columns))
    };
    let row = &result.rows[0];

    // The bare integer keeps its value, not an f64-rounded one.
    assert_eq!(row[column("big")], Value::Int(9_007_199_254_740_993));

    // The nested object is one JSON cell, verbatim from the server: its
    // wide integer and its key order both stand.
    let Value::Json(doc) = &row[column("doc")] else {
        panic!("doc is not JSON: {:?}", row[column("doc")]);
    };
    let text = doc.as_str();
    assert!(text.contains("9007199254740993"), "{text}");
    let at = |key: &str| text.find(key).unwrap_or_else(|| panic!("no {key} in {text}"));
    assert!(at("zebra") < at("alpha") && at("alpha") < at("beef"), "{text}");
}
