//! What Memcached does against a real server: its ASCII login, the flat
//! keyspace it lists, and values of any bytes written and read back.

use secrecy::SecretString;
use tablepro_core::keyspace::{KeyScan, KeyWindow};
use tablepro_core::meta::{KeyKind, ObjectKind};
use tablepro_core::{Credentials, DatabaseDriver, ErrorCategory, RunEnd, Value};
use tablepro_driver_memcached::MemcachedDriver;
use tokio_util::sync::CancellationToken;

use crate::support::{CALL, connect, editor, fixture_options, run, start, unique, within};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_login_connects_and_reports_the_server() {
    let fixture = start().await;
    let connection = connect(&fixture).await;

    connection.probe(within(CALL)).await.expect("the server answers");

    let server = connection.server_info();
    assert_eq!(server.product, "Memcached", "{server:?}");
    assert_eq!(server.major, 1, "{server:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_wrong_password_is_refused_as_the_login() {
    let fixture = start().await;
    let wrong = Credentials::Password {
        username: "tablepro".to_owned(),
        password: SecretString::from("not-the-password".to_owned()),
    };

    let outcome = MemcachedDriver
        .connect(fixture_options(&fixture, wrong), CancellationToken::new())
        .await;

    let error = outcome.err().expect("the login was refused");
    assert_eq!(error.category(), ErrorCategory::Authentication, "{error:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_written_key_is_listed_and_reads_back_with_its_flags() {
    let fixture = start().await;
    let connection = connect(&fixture).await;
    let session = editor(connection.as_ref()).await;
    let key = unique("kv");

    let (written, _) = run(session.as_ref(), &format!("set {key} 7 0 hello")).await;
    assert_eq!(written.end, RunEnd::Completed);

    let listing = connection
        .scan_keys(&KeyScan::sidebar(Some(format!("{key}*"))), within(CALL))
        .await
        .expect("a listing");
    assert_eq!(listing.keys.len(), 1, "{:?}", listing.keys);
    assert_eq!(listing.keys[0].name, key);
    assert_eq!(listing.keys[0].kind, ObjectKind::Key(KeyKind::String));

    let page = connection
        .read_key(&key, &KeyWindow::first(), within(CALL))
        .await
        .expect("a read")
        .expect("the key");
    assert_eq!(page.length, Some(5));
    assert_eq!(
        page.rows.rows,
        vec![vec![Value::Text("hello".to_owned()), Value::Int(7)]]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_value_of_any_bytes_reads_back_unchanged() {
    let fixture = start().await;
    let connection = connect(&fixture).await;
    let session = editor(connection.as_ref()).await;
    let key = unique("bytes");

    let (written, _) = run(session.as_ref(), &format!(r#"set {key} 0 0 "raw\xfe\x00end""#)).await;
    assert_eq!(written.end, RunEnd::Completed);

    let page = connection
        .read_key(&key, &KeyWindow::first(), within(CALL))
        .await
        .expect("a read")
        .expect("the key");
    assert_eq!(page.length, Some(8));
    assert_eq!(
        page.rows.rows,
        vec![vec![Value::Bytes(b"raw\xfe\x00end".to_vec()), Value::Int(0)]]
    );
}
