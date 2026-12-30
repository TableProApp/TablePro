//! A backup of the whole database into another file.

#![allow(
    clippy::disallowed_methods,
    reason = "a test runs its own binary under a file size limit"
)]

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{Connection as _, Executor as _};
use tablepro_core::{CallOptions, DriverError, EditorSessionOptions, FileEndpoint, RowLimit, Value, WorkspaceSettings};
use tokio_util::sync::CancellationToken;

use crate::support::{TestFile, apply, call, connect, query, run, statement, writable};

const ENDLESS: &str = "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT count(*) FROM r";

async fn filled() -> TestFile {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (name TEXT)",
            "CREATE VIEW names AS SELECT name FROM t",
            "INSERT INTO t VALUES ('alpha'), ('beta')",
        ],
    )
    .await
    .unwrap();
    connection.close().await.unwrap();
    file
}

fn names(of: &[&str]) -> Vec<Vec<Value>> {
    of.iter().map(|name| vec![Value::Text((*name).to_owned())]).collect()
}

async fn names_at(path: &Path) -> Vec<Vec<Value>> {
    let endpoint = FileEndpoint::open_existing(path.to_path_buf()).unwrap();
    let connection = connect(endpoint, writable()).await.unwrap();
    let read = query(connection.as_ref(), "SELECT name FROM names").await.rows;
    connection.close().await.unwrap();
    read
}

fn files_in(directory: &Path) -> Vec<String> {
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

fn busy(path: &Path) -> Result<(), DriverError> {
    Err(DriverError::FileIo {
        path: path.to_path_buf(),
        kind: ErrorKind::ResourceBusy,
    })
}

#[tokio::test]
async fn a_backup_holds_the_schema_and_the_rows() {
    let file = filled().await;
    // The quote must not end the path in the statement.
    let folder = file.directory().join("o'brien");
    std::fs::create_dir(&folder).unwrap();
    let backup = folder.join("it's a backup.db");

    for read_only in [false, true] {
        let connection = connect(file.endpoint(), WorkspaceSettings::workspace(read_only))
            .await
            .unwrap();
        connection.backup_to_file(&backup, call()).await.unwrap();
        connection.close().await.unwrap();

        assert_eq!(files_in(&folder), ["it's a backup.db"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            assert_eq!(std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(names_at(&backup).await, names(&["alpha", "beta"]));
    }
}

#[tokio::test]
async fn a_backup_holds_what_is_still_in_the_log() {
    let file = filled().await;
    let backup = file.directory().join("backup.db");
    // Left open, so nothing moves the log into the database.
    let mut writer = SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&file.path))
        .await
        .unwrap();
    writer.execute("PRAGMA journal_mode = WAL").await.unwrap();
    writer.execute("INSERT INTO t VALUES ('gamma')").await.unwrap();

    let connection = file.open().await;
    connection.backup_to_file(&backup, call()).await.unwrap();
    connection.close().await.unwrap();
    writer.close().await.unwrap();

    assert_eq!(names_at(&backup).await, names(&["alpha", "beta", "gamma"]));
}

#[tokio::test]
async fn a_backup_replaces_an_older_one_and_what_lay_beside_it() {
    let file = filled().await;
    let backup = file.directory().join("backup.db");
    for suffix in ["", "-wal", "-shm", "-journal"] {
        std::fs::write(format!("{}{suffix}", backup.display()), b"last week").unwrap();
    }

    let connection = file.open().await;
    connection.backup_to_file(&backup, call()).await.unwrap();
    connection.close().await.unwrap();

    assert_eq!(files_in(file.directory()), ["backup.db", "test.sqlite3"]);
    assert_eq!(names_at(&backup).await, names(&["alpha", "beta"]));
}

#[cfg(unix)]
#[tokio::test]
async fn a_backup_to_a_link_replaces_the_file_it_points_to() {
    let file = filled().await;
    let disk = tempfile::tempdir().unwrap();
    let old = disk.path().join("old.db");
    std::fs::write(&old, b"last week").unwrap();
    let link = file.directory().join("latest.db");
    std::os::unix::fs::symlink(&old, &link).unwrap();

    let connection = file.open().await;
    connection.backup_to_file(&link, call()).await.unwrap();
    connection.close().await.unwrap();

    assert!(link.is_symlink(), "the backup took the link's place");
    assert_eq!(files_in(disk.path()), ["old.db"]);
    assert_eq!(names_at(&old).await, names(&["alpha", "beta"]));
}

#[tokio::test]
async fn a_backup_never_replaces_a_file_the_app_has_open() {
    let file = filled().await;
    let connection = file.open().await;
    let beside = |suffix: &str| file.directory().join(format!("test.sqlite3{suffix}"));
    let mut refused = vec![file.path.clone(), beside("-wal"), beside("-shm"), beside("-journal")];
    let hard_link = file.directory().join("same.db");
    std::fs::hard_link(&file.path, &hard_link).unwrap();
    refused.push(hard_link);
    #[cfg(unix)]
    {
        let link = file.directory().join("link.db");
        std::os::unix::fs::symlink(&file.path, &link).unwrap();
        refused.push(link);
    }

    for path in &refused {
        assert_eq!(connection.backup_to_file(path, call()).await, busy(path));
    }

    // Windows lists no process's handles: there the rename is what is refused.
    #[cfg(unix)]
    {
        let other = filled().await;
        let window = other.open().await;
        assert_eq!(connection.backup_to_file(&other.path, call()).await, busy(&other.path));
        window.close().await.unwrap();
        assert_eq!(names_at(&other.path).await, names(&["alpha", "beta"]));
    }
    connection.close().await.unwrap();
    assert_eq!(names_at(&file.path).await, names(&["alpha", "beta"]));
}

#[tokio::test]
async fn a_backup_says_what_is_wrong_with_the_path() {
    let file = filled().await;
    let connection = file.open().await;
    let folder = file.directory().to_path_buf();
    let missing = folder.join("missing").join("backup.db");

    assert_eq!(
        connection.backup_to_file(&folder, call()).await,
        Err(DriverError::FileIo {
            path: folder.clone(),
            kind: ErrorKind::IsADirectory,
        })
    );
    assert_eq!(
        connection.backup_to_file(&missing, call()).await,
        Err(DriverError::FileNotFound { path: missing })
    );
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_backup_leaves_the_workspace_connection_to_the_window() {
    let file = filled().await;
    let backup = file.directory().join("backup.db");
    let connection = file.open().await;
    let browsing = connection.clone();
    let cancel = CancellationToken::new();
    let options = CallOptions::new(None, cancel.clone());
    let reading = tokio::spawn(async move {
        browsing
            .query_bound(&statement(ENDLESS), RowLimit::EDITOR_DEFAULT, options)
            .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    connection.backup_to_file(&backup, call()).await.unwrap();

    cancel.cancel();
    assert_eq!(reading.await.unwrap().err(), Some(DriverError::Cancelled));
    connection.close().await.unwrap();
    assert_eq!(names_at(&backup).await, names(&["alpha", "beta"]));
}

#[tokio::test]
async fn a_stopped_backup_leaves_the_older_one() {
    let file = filled().await;
    let backup = file.directory().join("backup.db");
    std::fs::write(&backup, b"last week").unwrap();
    let connection = file.open().await;
    let mut other_program = SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&file.path))
        .await
        .unwrap();
    other_program.execute("BEGIN EXCLUSIVE").await.unwrap();

    // Before it starts, and while it waits for the lock.
    for after in [Duration::ZERO, Duration::from_millis(200)] {
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        if after.is_zero() {
            stop.cancel();
        } else {
            tokio::spawn(async move {
                tokio::time::sleep(after).await;
                stop.cancel();
            });
        }
        let stopped = connection.backup_to_file(&backup, CallOptions::new(None, cancel)).await;

        assert_eq!(stopped, Err(DriverError::Cancelled));
        assert_eq!(files_in(file.directory()), ["backup.db", "test.sqlite3"]);
        assert_eq!(std::fs::read(&backup).unwrap(), b"last week");
    }
    other_program.execute("ROLLBACK").await.unwrap();
    other_program.close().await.unwrap();
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_backup_stopped_in_the_middle_is_removed() {
    let file = TestFile::new().await;
    let backup = file.directory().join("backup.db");
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (body BLOB)",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60000) \
             INSERT INTO t SELECT randomblob(1000) FROM n",
        ],
    )
    .await
    .unwrap();
    let cancel = CancellationToken::new();
    let copying = tokio::spawn({
        let (connection, backup, options) = (
            connection.clone(),
            backup.clone(),
            CallOptions::new(None, cancel.clone()),
        );
        async move { connection.backup_to_file(&backup, options).await }
    });
    let written = || {
        std::fs::read_dir(file.directory())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            // Windows updates the size the folder lists late, once the copy is closed.
            .filter_map(|entry| std::fs::metadata(entry.path()).ok())
            .any(|copy| copy.len() > 0)
    };
    while !written() && !copying.is_finished() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    cancel.cancel();

    assert_eq!(copying.await.unwrap(), Err(DriverError::Cancelled));
    assert_eq!(files_in(file.directory()), ["test.sqlite3"]);
    connection.close().await.unwrap();
}

#[cfg(unix)]
const SIZE_LIMITED: &str = "TABLEPRO_SQLITE_TEST_SIZE_LIMITED";

/// The process `a_copy_too_large_for_the_disk_names_the_backup` starts.
#[cfg(unix)]
#[tokio::test]
#[ignore = "needs a file size limit, which a_copy_too_large_for_the_disk_names_the_backup starts it with"]
async fn back_up_under_a_size_limit() {
    let Some(path) = std::env::var_os(SIZE_LIMITED).map(std::path::PathBuf::from) else {
        return;
    };
    let backup = path.with_file_name("backup.db");
    let connection = connect(FileEndpoint::open_existing(path).unwrap(), writable())
        .await
        .unwrap();

    let outcome = connection.backup_to_file(&backup, call()).await;
    // Apple's SQLite can hand back another call's error number, so there only the file is certain.
    let kind = match &outcome {
        Err(DriverError::FileIo { kind, .. }) if cfg!(all(target_vendor = "apple", not(feature = "sqlcipher"))) => {
            *kind
        }
        _ => ErrorKind::FileTooLarge,
    };
    assert_eq!(outcome, Err(DriverError::FileIo { path: backup, kind }));
    connection.close().await.unwrap();
}

/// A database that keeps 12 bytes at the end of each page, as every one
/// macOS and iOS make does.
async fn filled_with_reserved_bytes() -> TestFile {
    let file = TestFile::new().await;
    std::fs::remove_file(&file.path).unwrap();
    let mut writer =
        SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&file.path).create_if_missing(true))
            .await
            .unwrap();
    {
        let mut handle = writer.lock_handle().await.unwrap();
        let mut reserved: std::ffi::c_int = 12;
        // SAFETY: the locked handle's connection is open, and SQLite reads and writes one `int`.
        let code = unsafe {
            libsqlite3_sys::sqlite3_file_control(
                handle.as_raw_handle().as_ptr(),
                c"main".as_ptr(),
                libsqlite3_sys::SQLITE_FCNTL_RESERVE_BYTES,
                (&raw mut reserved).cast(),
            )
        };
        assert_eq!(code, libsqlite3_sys::SQLITE_OK);
    }
    writer
        .execute(
            "CREATE TABLE t (name TEXT); CREATE VIEW names AS SELECT name FROM t; \
             INSERT INTO t VALUES ('alpha'), ('beta')",
        )
        .await
        .unwrap();
    writer.close().await.unwrap();
    assert_eq!(std::fs::read(&file.path).unwrap()[20], 12, "no byte was reserved");
    file
}

#[tokio::test]
async fn a_backup_of_a_file_with_reserved_bytes_holds_its_rows() {
    let file = filled_with_reserved_bytes().await;
    let backup = file.directory().join("backup.db");

    let connection = file.open().await;
    connection.backup_to_file(&backup, call()).await.unwrap();
    connection.close().await.unwrap();

    assert_eq!(names_at(&backup).await, names(&["alpha", "beta"]));
}

#[tokio::test]
async fn a_file_with_reserved_bytes_and_one_without_restore_each_other() {
    let (reserved, plain) = (filled_with_reserved_bytes().await, filled().await);
    for (database, backup) in [(&plain, &reserved), (&reserved, &plain)] {
        let connection = database.open().await;
        apply(connection.as_ref(), &["DELETE FROM t"]).await.unwrap();

        connection.restore_from_file(&backup.path, call()).await.unwrap();

        connection.close().await.unwrap();
        assert_eq!(names_at(&database.path).await, names(&["alpha", "beta"]));
    }
}

#[tokio::test]
async fn sql_copies_and_attaches_beside_a_file_with_reserved_bytes() {
    let file = filled_with_reserved_bytes().await;
    let other = filled().await;
    let typed = file.directory().join("typed.db");

    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    let (copied, _) = run(session.as_ref(), &format!("VACUUM INTO '{}'", typed.display())).await;
    let (attached, read) = run(
        session.as_ref(),
        &format!("ATTACH '{}' AS other; SELECT name FROM other.t", other.path.display()),
    )
    .await;
    session.close().await;
    connection.close().await.unwrap();

    assert!(copied.succeeded(), "{:?}", copied.end);
    assert!(attached.succeeded(), "{:?}", attached.end);
    assert_eq!(read.rows(), names(&["alpha", "beta"]));
    assert_eq!(names_at(&typed).await, names(&["alpha", "beta"]));
}

#[tokio::test]
async fn an_empty_database_backs_up_to_one_that_opens() {
    let file = TestFile::new().await;
    let backup = file.directory().join("backup.db");

    let connection = file.open().await;
    connection.backup_to_file(&backup, call()).await.unwrap();
    connection.close().await.unwrap();

    let endpoint = FileEndpoint::open_existing(backup).unwrap();
    connect(endpoint, writable()).await.unwrap().close().await.unwrap();
}

/// What a copy over 4 GB meets on a FAT32 disk. The limit is the
/// process's own, so the backup runs in another one.
#[cfg(unix)]
#[tokio::test]
async fn a_copy_too_large_for_the_disk_names_the_backup() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (body BLOB)",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 4000) \
             INSERT INTO t SELECT randomblob(1000) FROM n",
        ],
    )
    .await
    .unwrap();
    connection.close().await.unwrap();

    // 25 is SIGXFSZ, which would end the process instead of failing the write.
    let limited = std::process::Command::new("sh")
        .args(["-c", "trap '' 25; ulimit -f 1000; exec \"$0\" \"$@\""])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "backup::back_up_under_a_size_limit",
            "--ignored",
            "--nocapture",
        ])
        .env(SIZE_LIMITED, &file.path)
        .output()
        .unwrap();

    let printed = String::from_utf8_lossy(&limited.stdout) + String::from_utf8_lossy(&limited.stderr);
    assert!(limited.status.success() && printed.contains("1 passed"), "{printed}");
    assert_eq!(files_in(file.directory()), ["test.sqlite3"]);
}
