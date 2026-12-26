//! Files SQLCipher wrote. Each is made here, by SQLCipher itself with the
//! settings of the version under test, so nothing the driver does decides
//! what it is later asked to read.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::path::{Path, PathBuf};

use secrecy::SecretString;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection as SqlxConnection};
use sqlx::{AssertSqlSafe, Connection as _, Executor as _};
use tablepro_core::credentials::{SecretKind, SecretVault as _};
use tablepro_core::{
    CallOptions, Connection, ConnectionWarning, DriverError, EditorSession, EditorSessionOptions, FileEndpoint,
    FileKey, ReadStatement, RunEnd, UserSql, Value, WorkspaceSettings,
};
use tablepro_test_support::FakeSecretVault;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::support::{Collected, apply, call, connect, query, run, writable};

const VERSIONS: [u8; 4] = [1, 2, 3, 4];
const RAW_KEY: &str = "x'2DD29CA851E7B56E4697B0E1F08507293D761A05CE4D1B628663F411A8086D99'";
const KEY: &str = "correct horse";

fn key(text: &str) -> FileKey {
    FileKey::given(SecretString::from(text))
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// A connection the driver has no part in. `None` is a plain file.
async fn raw(path: &Path, cipher: Option<(&str, u8)>) -> Result<SqlxConnection, sqlx::Error> {
    let options = SqliteConnectOptions::new().filename(path).create_if_missing(true);
    let mut connection = SqlxConnection::connect_with(&options).await?;
    if let Some((key, version)) = cipher {
        let key = quoted(key);
        let unlock = format!("PRAGMA key = {key}; PRAGMA cipher_compatibility = {version};");
        connection.execute(AssertSqlSafe(unlock)).await?;
    }
    Ok(connection)
}

async fn execute(connection: &mut SqlxConnection, sql: &str) {
    connection.execute(AssertSqlSafe(sql.to_owned())).await.unwrap();
}

async fn make(path: &Path, cipher: Option<(&str, u8)>, value: &str) {
    let mut connection = raw(path, cipher).await.unwrap();
    let sql = format!("CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('{value}');");
    execute(&mut connection, &sql).await;
    connection.close().await.unwrap();
}

/// What the file holds when it is read with exactly these settings.
async fn body(path: &Path, cipher: Option<(&str, u8)>) -> Result<String, sqlx::Error> {
    let mut connection = raw(path, cipher).await?;
    let read = sqlx::query_scalar("SELECT body FROM notes")
        .fetch_one(&mut connection)
        .await;
    connection.close().await?;
    read
}

fn existing(path: &Path) -> FileEndpoint {
    FileEndpoint::open_existing(path.to_path_buf()).unwrap()
}

async fn open(path: &Path, secret: &str) -> std::sync::Arc<dyn Connection> {
    connect(existing(path).with_key(key(secret)), writable()).await.unwrap()
}

async fn refusal(endpoint: FileEndpoint) -> DriverError {
    connect(endpoint, writable())
        .await
        .err()
        .expect("the file must not open")
}

async fn editor(connection: &dyn Connection) -> std::sync::Arc<dyn EditorSession> {
    connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap()
}

async fn run_ok(session: &dyn EditorSession, sql: &str) -> Vec<Vec<Value>> {
    let (summary, collected) = run(session, sql).await;
    assert_eq!(summary.end, RunEnd::Completed, "{sql}");
    collected.rows()
}

async fn stream(connection: &dyn Connection, sql: &str) -> Result<Vec<Vec<Value>>, DriverError> {
    let collected = Collected::default();
    connection
        .stream_read(&ReadStatement::User(UserSql::new(sql)), collected.sink(), call())
        .await?;
    Ok(collected.rows())
}

fn text(value: &str) -> Vec<Vec<Value>> {
    vec![vec![Value::Text(value.to_owned())]]
}

struct Files(TempDir);

impl Files {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
}

#[tokio::test]
async fn a_file_of_every_version_opens_with_its_key() {
    let files = Files::new();
    for version in VERSIONS {
        for (index, secret) in [KEY, "it's a \"key\"", "mật khẩu", RAW_KEY].into_iter().enumerate() {
            let path = files.path(&format!("v{version}-{index}.db"));
            make(&path, Some((secret, version)), "kept").await;

            let connection = open(&path, secret).await;
            assert_eq!(connection.warnings(), Vec::new());
            assert_eq!(
                query(connection.as_ref(), "SELECT body FROM notes").await.rows,
                text("kept")
            );
            assert_eq!(
                stream(connection.as_ref(), "SELECT body FROM notes").await.unwrap(),
                text("kept")
            );
            connection.probe(call()).await.unwrap();
            apply(connection.as_ref(), &["UPDATE notes SET body = 'saved'"])
                .await
                .unwrap();
            let session = editor(connection.as_ref()).await;
            assert_eq!(run_ok(session.as_ref(), "SELECT body FROM notes").await, text("saved"));
            session.close().await;
            connection.close().await.unwrap();

            assert_eq!(
                body(&path, Some((secret, version))).await.unwrap(),
                "saved",
                "version {version} keeps its settings"
            );
        }
    }
}

#[tokio::test]
async fn a_missing_key_and_a_wrong_one_are_two_errors() {
    let files = Files::new();
    for version in VERSIONS {
        let path = files.path(&format!("v{version}.db"));
        make(&path, Some((KEY, version)), "kept").await;

        assert_eq!(
            refusal(existing(&path)).await,
            DriverError::FileKeyRequired { path: path.clone() }
        );
        assert_eq!(
            refusal(existing(&path).with_key(key(""))).await,
            DriverError::FileKeyRequired { path: path.clone() }
        );
        let refused = refusal(existing(&path).with_key(key("s3cret-guess"))).await;
        assert_eq!(refused, DriverError::FileKeyRefused { path: path.clone() });
        assert!(!format!("{refused} {refused:?}").contains("s3cret-guess"));
        assert_eq!(body(&path, Some((KEY, version))).await.unwrap(), "kept");
    }
}

#[tokio::test]
async fn a_file_no_cipher_could_have_written_needs_no_key() {
    let files = Files::new();
    let path = files.path("notes.db");
    std::fs::write(&path, "a text file with a database's name, longer than a header").unwrap();

    for endpoint in [existing(&path), existing(&path).with_key(key(KEY))] {
        assert_eq!(
            refusal(endpoint).await,
            DriverError::NotADatabase { path: path.clone() }
        );
    }
}

#[tokio::test]
async fn a_key_for_a_plain_file_is_not_used_and_the_connection_says_so() {
    let files = Files::new();
    let path = files.path("plain.db");
    make(&path, None, "kept").await;

    let connection = open(&path, KEY).await;
    assert_eq!(connection.warnings(), vec![ConnectionWarning::EncryptionKeyNotUsed]);
    assert_eq!(
        query(connection.as_ref(), "SELECT body FROM notes").await.rows,
        text("kept")
    );
    connection.close().await.unwrap();
    assert_eq!(body(&path, None).await.unwrap(), "kept");

    for endpoint in [existing(&path), existing(&path).with_key(key(""))] {
        let connection = connect(endpoint, writable()).await.unwrap();
        assert_eq!(connection.warnings(), Vec::new());
        connection.close().await.unwrap();
    }
}

#[tokio::test]
async fn a_new_file_takes_the_key_it_is_given() {
    let files = Files::new();
    let created = files.path("created.db");
    let empty = files.path("empty.db");
    std::fs::write(&empty, b"").unwrap();

    for (path, endpoint) in [
        (&created, FileEndpoint::create_new(created.clone()).unwrap()),
        (&empty, existing(&empty)),
    ] {
        let connection = connect(endpoint.with_key(key(KEY)), writable()).await.unwrap();
        assert_eq!(connection.warnings(), Vec::new());
        apply(
            connection.as_ref(),
            &["CREATE TABLE notes (body TEXT)", "INSERT INTO notes VALUES ('new')"],
        )
        .await
        .unwrap();
        connection.close().await.unwrap();

        assert_eq!(
            refusal(existing(path)).await,
            DriverError::FileKeyRequired { path: path.clone() }
        );
        assert_eq!(body(path, Some((KEY, 4))).await.unwrap(), "new");
    }
}

#[tokio::test]
async fn a_stored_key_is_read_only_for_a_file_that_needs_one() {
    let files = Files::new();
    let id = Uuid::new_v4();
    let vault = std::sync::Arc::new(FakeSecretVault::new());
    let stored = || FileKey::stored(vault.clone(), id);
    let plain = files.path("plain.db");
    make(&plain, None, "plain").await;
    let encrypted = files.path("encrypted.db");
    make(&encrypted, Some((KEY, 4)), "secret").await;

    assert_eq!(
        refusal(existing(&encrypted).with_key(stored())).await,
        DriverError::FileKeyRequired {
            path: encrypted.clone()
        },
        "nothing is stored yet"
    );
    vault
        .store(id, SecretKind::DatabasePassword, &SecretString::from(KEY), "label")
        .await
        .unwrap();
    let calls = vault.calls().len();

    let connection = connect(existing(&plain).with_key(stored()), writable()).await.unwrap();
    connection.close().await.unwrap();
    assert_eq!(vault.calls().len(), calls, "a store may ask to be unlocked");

    let connection = connect(existing(&encrypted).with_key(stored()), writable())
        .await
        .unwrap();
    assert_eq!(
        query(connection.as_ref(), "SELECT body FROM notes").await.rows,
        text("secret")
    );
    connection.close().await.unwrap();
}

#[tokio::test]
async fn an_encrypted_file_opens_read_only() {
    let files = Files::new();
    let path = files.path("v3.db");
    make(&path, Some((KEY, 3)), "kept").await;

    let connection = connect(existing(&path).with_key(key(KEY)), WorkspaceSettings::workspace(true))
        .await
        .unwrap();
    assert_eq!(
        query(connection.as_ref(), "SELECT body FROM notes").await.rows,
        text("kept")
    );
    let written = apply(connection.as_ref(), &["DELETE FROM notes"]).await;
    assert!(written.is_err());
    connection.close().await.unwrap();
}

#[tokio::test]
async fn only_a_plain_file_sorts_on_disk() {
    let files = Files::new();
    let plain = files.path("plain.db");
    make(&plain, None, "plain").await;
    let encrypted = files.path("encrypted.db");
    make(&encrypted, Some((KEY, 4)), "secret").await;

    for (connection, expected) in [
        (connect(existing(&plain), writable()).await.unwrap(), 1),
        (open(&encrypted, KEY).await, 0),
    ] {
        let session = editor(connection.as_ref()).await;
        assert_eq!(
            run_ok(session.as_ref(), "PRAGMA temp_store").await,
            vec![vec![Value::Int(expected)]]
        );
        session.close().await;
        connection.close().await.unwrap();
    }
}

#[tokio::test]
async fn a_file_of_any_version_attaches_to_one_of_any_other() {
    let files = Files::new();
    for main in [None, Some(1), Some(2), Some(3), Some(4)] {
        let path = files.path(&format!("main-{main:?}.db"));
        make(&path, main.map(|version| (KEY, version)), "main").await;
        let endpoint = match main {
            Some(_) => existing(&path).with_key(key(KEY)),
            None => existing(&path),
        };
        let connection = connect(endpoint, writable()).await.unwrap();
        let session = editor(connection.as_ref()).await;
        for other in [None, Some(1), Some(2), Some(3), Some(4)] {
            let attached = files.path(&format!("other-{main:?}-{other:?}.db"));
            make(&attached, other.map(|version| ("other's", version)), "other").await;
            let secret = other.map_or("''".to_owned(), |_| quoted("other's"));
            let name = quoted(&attached.display().to_string());

            run_ok(
                session.as_ref(),
                &format!("ATTACH DATABASE {name} AS other KEY {secret}"),
            )
            .await;
            assert_eq!(
                run_ok(session.as_ref(), "SELECT body FROM other.notes").await,
                text("other"),
                "{other:?} beside {main:?}"
            );
            run_ok(session.as_ref(), "DETACH other").await;
        }
        assert_eq!(run_ok(session.as_ref(), "SELECT body FROM notes").await, text("main"));
        session.close().await;
        connection.close().await.unwrap();
    }
}

#[tokio::test]
async fn an_attach_with_the_wrong_key_fails_and_leaves_the_session_as_it_was() {
    let files = Files::new();
    let path = files.path("main.db");
    make(&path, Some((KEY, 4)), "main").await;
    let other = files.path("other.db");
    make(&other, Some(("other", 3)), "other").await;
    let connection = open(&path, KEY).await;
    let session = editor(connection.as_ref()).await;

    let name = quoted(&other.display().to_string());
    let (summary, _) = run(session.as_ref(), &format!("ATTACH {name} AS other KEY 'wrong'")).await;

    assert!(
        matches!(&summary.end, RunEnd::Failed(DriverError::Server(diagnostics)) if diagnostics.message.contains("not a database")),
        "{:?}",
        summary.end
    );
    assert_eq!(run_ok(session.as_ref(), "SELECT body FROM notes").await, text("main"));
    session.close().await;
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_copy_keeps_the_key_and_the_version() {
    let files = Files::new();
    for version in VERSIONS {
        for secret in [KEY, RAW_KEY] {
            let stem = format!("v{version}-{}", secret.len());
            let path = files.path(&format!("{stem}.db"));
            make(&path, Some((secret, version)), "kept").await;
            let connection = open(&path, secret).await;
            let session = editor(connection.as_ref()).await;
            let copy = files.path(&format!("{stem}-copy.db"));
            let attached = files.path(&format!("{stem}-attached.db"));

            let backup = files.path(&format!("{stem}-backup.db"));

            let into = quoted(&copy.display().to_string());
            run_ok(session.as_ref(), &format!("/* copy */ vacuum into {into}")).await;
            connection.backup_to_file(&backup, call()).await.unwrap();
            // SQLite attaches only a file that is there.
            std::fs::write(&attached, b"").unwrap();
            let beside = quoted(&attached.display().to_string());
            run_ok(
                session.as_ref(),
                &format!(
                    "ATTACH {beside} AS beside; CREATE TABLE beside.notes AS SELECT * FROM main.notes; DETACH beside"
                ),
            )
            .await;
            run_ok(session.as_ref(), "VACUUM").await;
            session.close().await;
            connection.close().await.unwrap();

            for written in [&path, &copy, &attached, &backup] {
                assert_eq!(
                    body(written, Some((secret, version))).await.unwrap(),
                    "kept",
                    "{}",
                    written.display()
                );
                assert_eq!(
                    refusal(existing(written)).await,
                    DriverError::FileKeyRequired { path: written.clone() }
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn copies_made_at_once_do_not_take_each_others_version() {
    let files = Files::new();
    let mut copying = Vec::new();
    for version in VERSIONS {
        let path = files.path(&format!("v{version}.db"));
        make(&path, Some((KEY, version)), "kept").await;
        let copies: Vec<PathBuf> = (0..8)
            .map(|index| files.path(&format!("v{version}-{index}.db")))
            .collect();
        copying.push(tokio::spawn(async move {
            let connection = open(&path, KEY).await;
            let session = editor(connection.as_ref()).await;
            for (index, copy) in copies.iter().enumerate() {
                if index % 2 == 0 {
                    connection.backup_to_file(copy, call()).await.unwrap();
                    continue;
                }
                let into = quoted(&copy.display().to_string());
                run_ok(session.as_ref(), &format!("VACUUM INTO {into}")).await;
            }
            session.close().await;
            connection.close().await.unwrap();
            (version, copies)
        }));
    }
    for copied in copying {
        let (version, copies) = copied.await.unwrap();
        for copy in copies {
            assert_eq!(
                body(&copy, Some((KEY, version))).await.unwrap(),
                "kept",
                "version {version}"
            );
        }
    }
}

#[tokio::test]
async fn a_new_key_set_in_the_editor_is_the_one_that_opens_the_file() {
    let files = Files::new();
    for version in VERSIONS {
        let path = files.path(&format!("v{version}.db"));
        make(&path, Some((KEY, version)), "kept").await;
        let connection = open(&path, KEY).await;
        let session = editor(connection.as_ref()).await;
        run_ok(session.as_ref(), "PRAGMA rekey = 'the new one'").await;
        session.close().await;
        connection.close().await.unwrap();

        assert_eq!(
            refusal(existing(&path).with_key(key(KEY))).await,
            DriverError::FileKeyRefused { path: path.clone() }
        );
        let connection = open(&path, "the new one").await;
        assert_eq!(
            query(connection.as_ref(), "SELECT body FROM notes").await.rows,
            text("kept")
        );
        connection.close().await.unwrap();
    }
}

/// The file and what lies beside it, as a program that stopped there
/// leaves them.
fn copy_as_left(from: &Path, to: &Path) {
    for suffix in ["", "-journal", "-wal"] {
        let source = PathBuf::from(format!("{}{suffix}", from.display()));
        if source.exists() {
            std::fs::copy(&source, format!("{}{suffix}", to.display())).unwrap();
        }
    }
}

#[tokio::test]
async fn a_file_left_in_the_middle_of_a_write_recovers() {
    let files = Files::new();
    for version in [None, Some(1), Some(2), Some(3), Some(4)] {
        for journal in ["DELETE", "WAL"] {
            let live = files.path(&format!("live-{version:?}-{journal}.db"));
            let left = files.path(&format!("left-{version:?}-{journal}.db"));
            let cipher = version.map(|version| (KEY, version));
            let mut writer = raw(&live, cipher).await.unwrap();
            // Few pages in memory, so the write reaches the disk before it is committed.
            execute(
                &mut writer,
                &format!(
                    "PRAGMA journal_mode = {journal}; PRAGMA cache_size = 5;
                     CREATE TABLE notes (body TEXT);
                     WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
                     INSERT INTO notes SELECT printf('%0200d', i) FROM n;
                     BEGIN; UPDATE notes SET body = printf('%0200d', -1);"
                ),
            )
            .await;
            copy_as_left(&live, &left);
            let beside = if journal == "WAL" { "-wal" } else { "-journal" };
            assert!(PathBuf::from(format!("{}{beside}", left.display())).exists());
            execute(&mut writer, "ROLLBACK").await;
            writer.close().await.unwrap();

            let endpoint = match version {
                Some(_) => existing(&left).with_key(key(KEY)),
                None => existing(&left),
            };
            let connection = connect(endpoint, writable()).await.unwrap();
            let read = query(
                connection.as_ref(),
                "SELECT count(DISTINCT body), (SELECT integrity_check FROM pragma_integrity_check) FROM notes",
            )
            .await;
            assert_eq!(
                read.rows,
                vec![vec![Value::Int(2000), Value::Text("ok".to_owned())]],
                "{version:?} {journal}"
            );
            connection.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn a_read_neither_exports_the_file_nor_changes_its_key() {
    let files = Files::new();
    let path = files.path("v4.db");
    make(&path, Some((KEY, 4)), "kept").await;
    let connection = open(&path, KEY).await;

    for sql in [
        "SELECT sqlcipher_export('main')",
        "SELECT SQLCIPHER_EXPORT('temp') FROM notes",
        "PRAGMA key = 'other'",
        "PRAGMA hexkey = '00'",
        "PRAGMA rekey = 'other'",
        "PRAGMA hexrekey = '00'",
        "EXPLAIN PRAGMA rekey = 'other'",
        "PRAGMA cipher_compatibility = 3",
        "PRAGMA cipher_default_compatibility = 3",
        "PRAGMA kdf_iter = 1",
        "PRAGMA cipher_page_size = 1024",
        "PRAGMA cipher_log = 'cipher.log'",
    ] {
        let read = stream(connection.as_ref(), sql).await;
        assert!(read.is_err(), "{sql} ran as {read:?}");
    }
    assert_eq!(
        stream(connection.as_ref(), "SELECT body FROM notes").await.unwrap(),
        text("kept")
    );
    connection.close().await.unwrap();
    assert_eq!(body(&path, Some((KEY, 4))).await.unwrap(), "kept");
}

#[tokio::test]
async fn a_probe_beside_a_busy_connection_answers() {
    let files = Files::new();
    let path = files.path("v4.db");
    make(&path, Some((KEY, 4)), "kept").await;
    let connection = open(&path, KEY).await;
    let busy = connection.clone();
    let cancel = CancellationToken::new();
    let options = CallOptions::new(None, cancel.clone());
    let reading = tokio::spawn(async move {
        let endless = "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT count(*) FROM r";
        busy.query_bound(
            &crate::support::statement(endless),
            tablepro_core::RowLimit::EDITOR_DEFAULT,
            options,
        )
        .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    connection.probe(call()).await.unwrap();

    cancel.cancel();
    assert_eq!(reading.await.unwrap().err(), Some(DriverError::Cancelled));
    connection.close().await.unwrap();
}
