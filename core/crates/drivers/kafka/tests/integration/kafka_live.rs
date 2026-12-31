//! Connecting to a live broker and reading a topic's messages back.

use std::num::NonZeroU32;

use tablepro_core::keyspace::{KeyCursor, KeyWindow};
use tablepro_core::meta::KeyKind;
use tablepro_core::value::Value;

use crate::support::{CALL, connect, start, unique, within};

#[tokio::test]
#[ignore = "requires docker"]
async fn connects_and_names_the_product() {
    let fixture = start().await;
    let connection = connect(&fixture).await;
    connection.probe(within(CALL)).await.expect("the cluster answered");

    assert_eq!(connection.server_info().product, "Kafka");
    connection.close().await.expect("closed");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_topic_window_brings_its_messages_back() {
    let fixture = start().await;
    let topic = unique("events");
    fixture.create_topic(&topic, 1).await.expect("a topic");
    let seeded = [("k1", "v1"), ("k2", "v2"), ("k3", "v3")];
    let produced = fixture.produce(&topic, &seeded).await.expect("produced");
    assert!(produced.succeeded(), "producing failed: {}", produced.stderr_text());

    let connection = connect(&fixture).await;
    let window = KeyWindow {
        cursor: KeyCursor::start(),
        limit: NonZeroU32::new(100).unwrap(),
    };
    let page = connection
        .read_key(&topic, &window, within(CALL))
        .await
        .expect("a read")
        .expect("the topic exists");

    assert_eq!(page.kind, KeyKind::Stream);
    assert_eq!(page.type_name, "topic");
    assert_eq!(page.length, Some(seeded.len() as u64));
    let names: Vec<&str> = page.rows.columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(names, ["partition", "offset", "timestamp", "key", "value", "headers"]);

    let mut pairs: Vec<(String, String)> = page
        .rows
        .rows
        .iter()
        .map(|row| {
            assert_eq!(row[0], Value::Int(0), "every message is on the one partition");
            (text(&row[3]), text(&row[4]))
        })
        .collect();
    pairs.sort();
    let expected: Vec<(String, String)> = seeded
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    assert_eq!(pairs, expected);

    connection.close().await.expect("closed");
}

#[expect(
    clippy::panic,
    reason = "a test helper: the column the test reads is expected to be text"
)]
fn text(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        other => panic!("expected text, got {other:?}"),
    }
}
