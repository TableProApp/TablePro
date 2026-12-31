//! Browsing a cluster: topics in the sidebar, messages in a topic.

use std::num::{NonZeroU32, NonZeroUsize};

use tablepro_core::keyspace::{KeyScan, KeyWindow};
use tablepro_core::{DatabaseDriver, meta::KeyKind, meta::ObjectKind};
use tablepro_driver_kafka::KafkaDriver;
use tokio_util::sync::CancellationToken;

use crate::support::{CALL, bootstrap, options, within};

#[tokio::test]
#[ignore = "requires a Kafka broker named by TABLEPRO_KAFKA_BOOTSTRAP"]
async fn the_sidebar_lists_topics_as_streams() {
    let Some((host, port)) = bootstrap() else {
        return;
    };
    let connection = KafkaDriver
        .connect(options(&host, port), CancellationToken::new())
        .await
        .expect("a connection");

    let scan = KeyScan {
        pattern: None,
        limit: NonZeroUsize::new(5_000).unwrap(),
    };
    let listing = connection.scan_keys(&scan, within(CALL)).await.expect("a listing");

    assert!(
        listing
            .keys
            .iter()
            .all(|key| key.kind == ObjectKind::Key(KeyKind::Stream)),
        "a topic was listed as something other than a stream"
    );
    connection.close().await.expect("closed");
}

#[tokio::test]
#[ignore = "requires a Kafka broker named by TABLEPRO_KAFKA_BOOTSTRAP"]
async fn a_missing_topic_reads_as_none() {
    let Some((host, port)) = bootstrap() else {
        return;
    };
    let connection = KafkaDriver
        .connect(options(&host, port), CancellationToken::new())
        .await
        .expect("a connection");

    let window = KeyWindow {
        cursor: tablepro_core::keyspace::KeyCursor::start(),
        limit: NonZeroU32::new(100).unwrap(),
    };
    let page = connection
        .read_key("tp_no_such_topic", &window, within(CALL))
        .await
        .expect("a read");

    assert!(page.is_none(), "a topic that does not exist read as a page");
    connection.close().await.expect("closed");
}
