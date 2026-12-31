//! A round trip of the editor and the keyspace against a real etcd.

use tablepro_core::Value;
use tablepro_core::keyspace::{KeyScan, KeyWindow};

use crate::support::{self, CALL, editor, run, within};

#[tokio::test]
#[ignore = "requires docker"]
async fn put_get_scan_read_and_delete_round_trip() {
    let fixture = support::start().await;
    let connection = support::connect(&fixture).await;
    let prefix = support::unique("round");
    let key = format!("{prefix}/a");
    let session = editor(connection.as_ref()).await;

    let (put, _) = run(session.as_ref(), &format!("put {key} hello")).await;
    assert!(matches!(put.end, tablepro_core::RunEnd::Completed), "{:?}", put.end);

    let (_, got) = run(session.as_ref(), &format!("get {key}")).await;
    assert_eq!(
        support::rows(&got).first().and_then(|row| row.get(1)),
        Some(&Value::Text("hello".to_owned()))
    );

    let listing = connection
        .scan_keys(&KeyScan::sidebar(Some(format!("{prefix}/*"))), within(CALL))
        .await
        .expect("a listing");
    assert!(listing.keys.iter().any(|object| object.name == key));

    let page = connection
        .read_key(&key, &KeyWindow::first(), within(CALL))
        .await
        .expect("a read")
        .expect("the key exists");
    assert_eq!(
        page.rows.rows.first().and_then(|row| row.first()),
        Some(&Value::Text("hello".to_owned()))
    );

    let (deleted, _) = run(session.as_ref(), &format!("del {key}")).await;
    assert!(
        matches!(deleted.end, tablepro_core::RunEnd::Completed),
        "{:?}",
        deleted.end
    );

    let gone = connection
        .read_key(&key, &KeyWindow::first(), within(CALL))
        .await
        .expect("a read");
    assert!(gone.is_none());

    session.close().await;
    connection.close().await.expect("the connection closed");
}
