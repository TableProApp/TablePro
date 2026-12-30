//! Restoring a database from a backup, into the file other connections
//! have open.

#![allow(
    clippy::disallowed_methods,
    reason = "a test runs its own binary to end it in the middle of a restore"
)]

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{AssertSqlSafe, Connection as _, Executor as _};
use tablepro_core::{
    BusyReason, CallOptions, Connection, DriverError, EditorSessionOptions, FileEndpoint, ReadOnlyRefusal, Value,
    WorkspaceSettings,
};
use tokio_util::sync::CancellationToken;

use crate::support::{TestFile, call, connect, query, run, writable};

/// Enough rows that a restore of them takes many steps.
const LARGE: &str = "CREATE TABLE t (name TEXT, body BLOB); \
     WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60000) \
     INSERT INTO t SELECT 'large', randomblob(1000) FROM n";

fn small(name: &str) -> String {
    format!("CREATE TABLE t (name TEXT, body BLOB); INSERT INTO t VALUES ('{name}', NULL)")
}

/// A connection the driver has no part in.
async fn other_program(path: &Path) -> SqliteConnection {
    let options = SqliteConnectOptions::new().filename(path).create_if_missing(true);
    SqliteConnection::connect_with(&options).await.unwrap()
}

async fn make(path: &Path, sql: &str) {
    let mut writer = other_program(path).await;
    writer.execute(AssertSqlSafe(sql.to_owned())).await.unwrap();
    writer.close().await.unwrap();
}

/// A database that holds `live`, and beside it a backup made with `sql`.
async fn live_and_backup(sql: &str) -> (TestFile, PathBuf) {
    let file = TestFile::new().await;
    make(&file.path, &small("live")).await;
    let backup = file.directory().join("backup.db");
    make(&backup, sql).await;
    (file, backup)
}

async fn names(connection: &dyn Connection) -> Vec<Vec<Value>> {
    query(connection, "SELECT DISTINCT name FROM t").await.rows
}

fn only(name: &str) -> Vec<Vec<Value>> {
    vec![vec![Value::Text(name.to_owned())]]
}

async fn assert_whole(connection: &dyn Connection) {
    assert_eq!(
        query(connection, "SELECT integrity_check FROM pragma_integrity_check")
            .await
            .rows,
        only("ok")
    );
}

async fn open_editor(connection: &dyn Connection) -> Arc<dyn tablepro_core::EditorSession> {
    connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap()
}

fn files_in(directory: &Path) -> Vec<String> {
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

/// Apple's SQLite leaves the write-ahead log and its index behind.
fn left_after_close(directory: &Path) -> Vec<String> {
    let mut files = files_in(directory);
    if cfg!(all(target_vendor = "apple", not(feature = "sqlcipher"))) {
        files.retain(|name| !name.ends_with("-wal") && !name.ends_with("-shm"));
    }
    files
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", path.display()))
}

/// Resolves once a restore has begun to write pages over the live ones.
async fn writing_over(path: &Path, size: u64) {
    while std::fs::metadata(path).unwrap().len() <= size {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test]
async fn every_open_connection_sees_the_restored_database_and_goes_on_writing_to_it() {
    for mode in ["DELETE", "WAL"] {
        let (file, backup) = live_and_backup(&small("backup")).await;
        make(&file.path, &format!("PRAGMA journal_mode = {mode}")).await;
        let connection = file.open().await;
        let editor = open_editor(connection.as_ref()).await;
        let mut other = other_program(&file.path).await;
        other.execute("SELECT name FROM t").await.unwrap();
        assert_eq!(names(connection.as_ref()).await, only("live"));
        assert_eq!(run(editor.as_ref(), "SELECT name FROM t").await.1.rows(), only("live"));

        connection.restore_from_file(&backup, call()).await.unwrap();

        assert_eq!(names(connection.as_ref()).await, only("backup"));
        assert_eq!(
            run(editor.as_ref(), "SELECT name FROM t").await.1.rows(),
            only("backup")
        );
        run(editor.as_ref(), "UPDATE t SET name = 'tab'").await;
        other
            .execute("INSERT INTO t SELECT name || ', program', NULL FROM t; DELETE FROM t WHERE name = 'tab'")
            .await
            .unwrap();
        assert_eq!(names(connection.as_ref()).await, only("tab, program"));
        assert_whole(connection.as_ref()).await;
        assert_eq!(
            query(connection.as_ref(), "PRAGMA journal_mode").await.rows,
            only(&mode.to_lowercase())
        );

        editor.close().await;
        other.close().await.unwrap();
        connection.close().await.unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn the_file_keeps_its_place_its_mode_and_the_links_to_it() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let (file, backup) = live_and_backup(&small("backup")).await;
    std::fs::set_permissions(&file.path, std::fs::Permissions::from_mode(0o664)).unwrap();
    let before = std::fs::metadata(&file.path).unwrap();
    let link = file.directory().join("link.db");
    std::os::unix::fs::symlink(&file.path, &link).unwrap();

    let connection = connect(FileEndpoint::open_existing(link.clone()).unwrap(), writable())
        .await
        .unwrap();
    connection.restore_from_file(&backup, call()).await.unwrap();
    connection.close().await.unwrap();

    let after = std::fs::metadata(&file.path).unwrap();
    assert_eq!((after.ino(), after.mode()), (before.ino(), before.mode()));
    assert!(link.is_symlink());
    assert_eq!(files_in(file.directory()), ["backup.db", "link.db", "test.sqlite3"]);
    assert_eq!(names(file.open().await.as_ref()).await, only("backup"));
}

#[tokio::test]
async fn a_restore_takes_what_is_still_in_the_backups_log() {
    let (file, backup) = live_and_backup(&small("backup")).await;
    // Left open, so nothing moves the log into the backup.
    let mut writer = other_program(&backup).await;
    writer
        .execute("PRAGMA journal_mode = WAL; UPDATE t SET name = 'in the log'")
        .await
        .unwrap();

    let connection = file.open().await;
    connection.restore_from_file(&backup, call()).await.unwrap();

    assert_eq!(names(connection.as_ref()).await, only("in the log"));
    writer.close().await.unwrap();
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_backup_with_pages_of_another_size_is_restored() {
    for mode in ["DELETE", "WAL"] {
        for size in [1024, 16384] {
            let sql = format!("PRAGMA page_size = {size}; {}", small("backup"));
            let (file, backup) = live_and_backup(&sql).await;
            make(&file.path, &format!("PRAGMA journal_mode = {mode}")).await;

            let connection = file.open().await;
            connection
                .restore_from_file(&backup, call())
                .await
                .unwrap_or_else(|error| panic!("{mode} {size}: {error:?}"));

            assert_eq!(names(connection.as_ref()).await, only("backup"), "{mode} {size}");
            assert_whole(connection.as_ref()).await;
            connection.close().await.unwrap();
            assert_eq!(
                left_after_close(file.directory()),
                ["backup.db", "test.sqlite3"],
                "{mode} {size}"
            );
        }
    }
}

#[tokio::test]
async fn an_open_transaction_elsewhere_holds_the_restore_up_and_keeps_its_rows() {
    let (file, backup) = live_and_backup(&small("backup")).await;
    let settings = WorkspaceSettings {
        lock_timeout: Duration::from_millis(200),
        ..writable()
    };
    let connection = connect(file.endpoint(), settings).await.unwrap();
    let editor = open_editor(connection.as_ref()).await;
    run(editor.as_ref(), "BEGIN; UPDATE t SET name = 'tab'").await;

    assert_eq!(
        connection.restore_from_file(&backup, call()).await,
        Err(DriverError::Busy(BusyReason::FileLocked))
    );

    run(editor.as_ref(), "COMMIT").await;
    assert_eq!(names(connection.as_ref()).await, only("tab"));
    editor.close().await;
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_restore_stopped_while_it_waits_for_a_lock_changes_nothing() {
    let (file, backup) = live_and_backup(&small("backup")).await;
    let connection = file.open().await;
    let mut other = other_program(&file.path).await;
    other.execute("BEGIN IMMEDIATE").await.unwrap();

    for after in [Duration::ZERO, Duration::from_millis(200)] {
        let cancel = CancellationToken::new();
        let options = CallOptions::new(None, cancel.clone());
        let stopping = async {
            if after.is_zero() {
                cancel.cancel();
            } else {
                tokio::time::sleep(after).await;
                cancel.cancel();
            }
        };
        let (restored, ()) = tokio::join!(connection.restore_from_file(&backup, options), stopping);
        assert_eq!(restored, Err(DriverError::Cancelled));
    }

    other.execute("ROLLBACK").await.unwrap();
    other.close().await.unwrap();
    assert_eq!(names(connection.as_ref()).await, only("live"));
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_restore_stopped_in_the_middle_changes_nothing() {
    let (file, backup) = live_and_backup(LARGE).await;
    let connection = file.open().await;
    let size = std::fs::metadata(&file.path).unwrap().len();
    let cancel = CancellationToken::new();
    let options = CallOptions::new(None, cancel.clone());
    let stopping = async {
        writing_over(&file.path, size).await;
        cancel.cancel();
    };

    let (restored, ()) = tokio::join!(connection.restore_from_file(&backup, options), stopping);

    assert_eq!(restored, Err(DriverError::Cancelled));
    assert_eq!(names(connection.as_ref()).await, only("live"));
    assert_whole(connection.as_ref()).await;
    connection.close().await.unwrap();
    assert_eq!(files_in(file.directory()), ["backup.db", "test.sqlite3"]);
    assert_eq!(std::fs::metadata(&file.path).unwrap().len(), size);
}

const KILLED: &str = "TABLEPRO_SQLITE_TEST_KILLED";

/// The process `a_program_killed_in_the_middle_of_a_restore_leaves_the_database_as_it_was` starts.
#[tokio::test]
#[ignore = "restores a file a_program_killed_in_the_middle_of_a_restore_leaves_the_database_as_it_was hands it"]
async fn restore_until_killed() {
    let Some(path) = std::env::var_os(KILLED).map(PathBuf::from) else {
        return;
    };
    let backup = path.with_file_name("backup.db");
    let connection = connect(FileEndpoint::open_existing(path).unwrap(), writable())
        .await
        .unwrap();
    connection.restore_from_file(&backup, call()).await.unwrap();
}

#[tokio::test]
async fn a_program_killed_in_the_middle_of_a_restore_leaves_the_database_as_it_was() {
    let (file, backup) = live_and_backup(LARGE).await;
    let size = std::fs::metadata(&file.path).unwrap().len();
    let mut restoring = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "restore::restore_until_killed", "--ignored"])
        .env(KILLED, &file.path)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(60), writing_over(&file.path, size))
        .await
        .expect("the restore wrote nothing");
    restoring.kill().unwrap();
    restoring.wait().unwrap();
    assert!(
        beside(&file.path, "-journal").exists(),
        "the restore was over before it was killed"
    );

    let connection = file.open().await;

    assert_eq!(names(connection.as_ref()).await, only("live"));
    assert_whole(connection.as_ref()).await;
    // The backup is as it was too, and restores.
    connection.restore_from_file(&backup, call()).await.unwrap();
    assert_eq!(names(connection.as_ref()).await, only("large"));
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_file_that_is_no_whole_database_is_refused_and_changes_nothing() {
    let (file, backup) = live_and_backup(LARGE).await;
    let whole = std::fs::read(&backup).unwrap();
    let mut overwritten = whole.clone();
    // Pages in the middle of the table, which nothing reads to open the file.
    overwritten[4096 * 1000..4096 * 1010].fill(0xA5);
    let connection = file.open().await;

    for bytes in [
        Vec::new(),
        b"not a database".to_vec(),
        whole[..whole.len() / 2].to_vec(),
        overwritten,
    ] {
        std::fs::write(&backup, bytes).unwrap();
        assert_eq!(
            connection.restore_from_file(&backup, call()).await,
            Err(DriverError::NotADatabase { path: backup.clone() })
        );
        assert_eq!(names(connection.as_ref()).await, only("live"));
    }
    connection.close().await.unwrap();
}

// `quick_check` reports the row too, and it is no damage.
#[tokio::test]
async fn a_backup_with_a_row_its_check_refuses_is_restored() {
    let sql = "CREATE TABLE t (name TEXT CHECK (name <> 'odd')); \
         PRAGMA ignore_check_constraints = ON; INSERT INTO t VALUES ('odd')";
    let (file, backup) = live_and_backup(sql).await;

    let connection = file.open().await;
    connection.restore_from_file(&backup, call()).await.unwrap();

    assert_eq!(names(connection.as_ref()).await, only("odd"));
    connection.close().await.unwrap();
}

#[tokio::test]
async fn the_database_itself_and_what_is_no_file_are_refused() {
    let (file, _) = live_and_backup(&small("backup")).await;
    let connection = file.open().await;
    let hard_link = file.directory().join("same.db");
    std::fs::hard_link(&file.path, &hard_link).unwrap();
    let mut own = vec![file.path.clone(), hard_link];
    for suffix in ["-wal", "-shm"] {
        let sidecar = beside(&file.path, suffix);
        std::fs::write(&sidecar, b"").unwrap();
        own.push(sidecar);
    }

    for path in &own {
        assert_eq!(
            connection.restore_from_file(path, call()).await,
            Err(DriverError::FileIo {
                path: path.clone(),
                kind: ErrorKind::ResourceBusy,
            })
        );
    }
    let missing = file.directory().join("missing.db");
    assert_eq!(
        connection.restore_from_file(&missing, call()).await,
        Err(DriverError::FileNotFound { path: missing })
    );
    let folder = file.directory().to_path_buf();
    assert_eq!(
        connection.restore_from_file(&folder, call()).await,
        Err(DriverError::NotADatabase { path: folder })
    );
    connection.close().await.unwrap();

    // A new connection: on macOS 15 the one above answers SQLITE_IOERR_VNODE after what was put beside its file.
    for path in &own[1..] {
        // The close may have taken a log with it.
        let _ = std::fs::remove_file(path);
    }
    let connection = file.open().await;
    assert_eq!(names(connection.as_ref()).await, only("live"));
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_read_only_connection_restores_nothing() {
    let (file, backup) = live_and_backup(&small("backup")).await;
    let connection = connect(file.endpoint(), WorkspaceSettings::workspace(true))
        .await
        .unwrap();

    assert_eq!(
        connection.restore_from_file(&backup, call()).await,
        Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
    );
    assert_eq!(names(connection.as_ref()).await, only("live"));
    connection.close().await.unwrap();
}
