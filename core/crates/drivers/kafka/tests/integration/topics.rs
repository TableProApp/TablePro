//! Browsing a cluster: topics in the sidebar, a missing topic.

use std::num::{NonZeroU32, NonZeroUsize};

use tablepro_core::keyspace::{KeyCursor, KeyScan, KeyWindow};
use tablepro_core::meta::{KeyKind, ObjectKind};

use crate::support::{CALL, connect, start, unique, within};

#[tokio::test]
#[ignore = "requires docker"]
async fn the_sidebar_lists_topics_as_streams() {
    let fixture = start().await;
    let topic = unique("orders");
    fixture.create_topic(&topic, 1).await.expect("a topic");
    let connection = connect(&fixture).await;

    let scan = KeyScan {
        pattern: None,
        limit: NonZeroUsize::new(5_000).unwrap(),
    };
    let listing = connection.scan_keys(&scan, within(CALL)).await.expect("a listing");

    assert!(
        listing.keys.iter().any(|key| key.name == topic),
        "the seeded topic was not listed: {:?}",
        listing.keys
    );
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
#[ignore = "requires docker"]
async fn a_missing_topic_reads_as_none() {
    let fixture = start().await;
    let connection = connect(&fixture).await;

    let window = KeyWindow {
        cursor: KeyCursor::start(),
        limit: NonZeroU32::new(100).unwrap(),
    };
    let page = connection
        .read_key("tp_no_such_topic", &window, within(CALL))
        .await
        .expect("a read");

    assert!(page.is_none(), "a topic that does not exist read as a page");
    connection.close().await.expect("closed");
}
