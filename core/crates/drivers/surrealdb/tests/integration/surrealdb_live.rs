//! The SurrealDB driver against a live server: connect, catalogue, read,
//! write, and the #5869 fidelity guard (a big integer past 2^53 and an
//! object's key order survive a round trip through the server).

use tablepro_core::Value;
use tablepro_core::meta::ObjectScope;

use crate::support::{CALL, DB, column_index, connect, read, setup, start, values, within, write_batch};

#[tokio::test]
#[ignore = "requires docker"]
async fn connecting_reports_the_server_version() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;

    let info = connection.server_info();
    assert_eq!(info.product, "SurrealDB", "{info:?}");
    assert_eq!(info.major, 2, "{info:?}");

    connection.close().await.expect("a close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn the_database_and_table_are_listed() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref()).await;

    let schemas = connection.list_schemas(within(CALL)).await.expect("the schemas");
    assert!(schemas.iter().any(|schema| schema.name == DB), "{schemas:?}");

    let objects = connection
        .list_objects(&ObjectScope::Schema(DB.to_owned()), within(CALL))
        .await
        .expect("the objects");
    assert!(objects.iter().any(|object| object.name == "fidelity"), "{objects:?}");

    connection.close().await.expect("a close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn rows_read_back_in_order() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref()).await;

    let scores = values(connection.as_ref(), "SELECT VALUE score FROM fidelity ORDER BY score").await;
    assert_eq!(scores, vec![Value::Int(1), Value::Int(9007199254740993)]);

    connection.close().await.expect("a close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_write_lands_and_reads_back() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref()).await;

    let batch = write_batch("fidelity", &["CREATE fidelity:three CONTENT { score: 5 }"]);
    let report = connection.write_batch(&batch, within(CALL)).await.expect("a write");
    assert_eq!(report.rows_affected, vec![Some(1)]);

    let scores = values(connection.as_ref(), "SELECT VALUE score FROM fidelity:three").await;
    assert_eq!(scores, vec![Value::Int(5)]);

    connection.close().await.expect("a close");
}

/// Guards #5869: the driver reads a value from the server's own JSON text,
/// so a wide integer keeps its digits and a nested object keeps the
/// server's key order, neither lost to an f64 or a resorted map.
#[tokio::test]
#[ignore = "requires docker"]
async fn a_big_integer_and_object_key_order_survive_a_round_trip() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref()).await;

    // A whole number past 2^53 reads back exact, not rounded to the nearest f64.
    let scores = values(connection.as_ref(), "SELECT VALUE score FROM fidelity:one").await;
    assert_eq!(scores, vec![Value::Int(9007199254740993)]);

    let result = read(connection.as_ref(), "SELECT doc FROM fidelity:one").await;
    let index = column_index(&result, "doc");
    let doc = result.rows.first().expect("a row")[index].clone();
    let Value::Json(text) = &doc else {
        panic!("doc read back as {doc:?}, not a JSON cell");
    };
    let text = text.as_str();

    // The nested big integer survived the nested path too.
    assert!(
        text.contains("9007199254740993"),
        "the nested big integer was lost: {text}"
    );

    // SurrealDB sorts object keys, and the driver echoes that order verbatim.
    let alpha = text.find("alpha").expect("alpha");
    let mike = text.find("mike").expect("mike");
    let zulu = text.find("zulu").expect("zulu");
    assert!(alpha < mike && mike < zulu, "the key order was not preserved: {text}");

    // Reading it again is byte-identical: the cell is the server's text, not
    // a value reserialized through a sorted map.
    let again = read(connection.as_ref(), "SELECT doc FROM fidelity:one").await;
    let repeat_index = column_index(&again, "doc");
    let Value::Json(repeat) = &again.rows.first().expect("a row")[repeat_index] else {
        panic!("doc read back as a non-JSON cell");
    };
    assert_eq!(text, repeat.as_str());

    connection.close().await.expect("a close");
}
