//! Restoring a database file from a local backup file.

use std::io::ErrorKind;
use std::path::Path;

use tablepro_core::{DriverError, FileEndpoint, ReadOnlyRefusal, Value, WorkspaceSettings};

use crate::support::{TestFile, apply, call, connect, query, writable};

async fn filled(rows: &[&str]) -> TestFile {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(connection.as_ref(), &["CREATE TABLE t (name TEXT)"])
        .await
        .unwrap();
    for row in rows {
        apply(connection.as_ref(), &[&format!("INSERT INTO t VALUES ('{row}')")])
            .await
            .unwrap();
    }
    connection.close().await.unwrap();
    file
}

fn names(of: &[&str]) -> Vec<Vec<Value>> {
    of.iter().map(|name| vec![Value::Text((*name).to_owned())]).collect()
}

fn files_in(directory: &Path) -> Vec<String> {
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

#[tokio::test]
async fn restore_round_trips_after_mutation_and_keeps_connection_usable() {
    let file = filled(&["alpha", "beta"]).await;
    let backup = file.directory().join("backup.db");
    let connection = file.open().await;
    connection.backup_to_file(&backup, call()).await.unwrap();

    apply(connection.as_ref(), &["INSERT INTO t VALUES ('gamma')"])
        .await
        .unwrap();
    assert_eq!(
        query(connection.as_ref(), "SELECT name FROM t ORDER BY name")
            .await
            .rows,
        names(&["alpha", "beta", "gamma"])
    );

    connection.restore_from_file(&backup, call()).await.unwrap();

    assert_eq!(
        query(connection.as_ref(), "SELECT name FROM t ORDER BY name")
            .await
            .rows,
        names(&["alpha", "beta"])
    );
    assert_eq!(files_in(file.directory()), ["backup.db", "test.sqlite3"]);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn restore_refuses_corrupt_file_and_leaves_target_untouched() {
    let file = filled(&["alpha"]).await;
    let bad = file.directory().join("bad.db");
    std::fs::write(&bad, b"not a database").unwrap();
    let connection = file.open().await;

    assert_eq!(
        connection.restore_from_file(&bad, call()).await,
        Err(DriverError::NotADatabase { path: bad })
    );
    assert_eq!(
        query(connection.as_ref(), "SELECT name FROM t").await.rows,
        names(&["alpha"])
    );
    assert_eq!(files_in(file.directory()), ["bad.db", "test.sqlite3"]);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn restore_refuses_missing_file_and_directory() {
    let file = filled(&["alpha"]).await;
    let missing = file.directory().join("missing.db");
    let folder = file.directory().to_path_buf();
    let connection = file.open().await;

    assert_eq!(
        connection.restore_from_file(&missing, call()).await,
        Err(DriverError::FileNotFound { path: missing })
    );
    assert_eq!(
        connection.restore_from_file(&folder, call()).await,
        Err(DriverError::FileIo {
            path: folder,
            kind: ErrorKind::IsADirectory,
        })
    );
    assert_eq!(
        query(connection.as_ref(), "SELECT name FROM t").await.rows,
        names(&["alpha"])
    );
    connection.close().await.unwrap();
}

#[tokio::test]
async fn restore_refuses_restoring_onto_itself_or_sidecars() {
    let file = filled(&["alpha"]).await;
    let connection = file.open().await;
    let beside = |suffix: &str| file.directory().join(format!("test.sqlite3{suffix}"));
    let mut refused = vec![file.path.clone()];
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = beside(suffix);
        std::fs::write(&sidecar, b"sidecar").unwrap();
        refused.push(sidecar);
    }

    for path in &refused {
        assert_eq!(
            connection.restore_from_file(path, call()).await,
            Err(DriverError::FileIo {
                path: path.clone(),
                kind: ErrorKind::ResourceBusy,
            })
        );
    }
    connection.close().await.unwrap();
}

#[tokio::test]
async fn restore_refuses_read_only_connection() {
    let file = filled(&["alpha"]).await;
    let backup = file.directory().join("backup.db");
    let writer = file.open().await;
    writer.backup_to_file(&backup, call()).await.unwrap();
    writer.close().await.unwrap();

    let reader = connect(file.endpoint(), WorkspaceSettings::workspace(true))
        .await
        .unwrap();
    assert_eq!(
        reader.restore_from_file(&backup, call()).await,
        Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
    );
    reader.close().await.unwrap();
}

#[tokio::test]
async fn restore_removes_stale_sidecars_from_target() {
    let file = filled(&["alpha"]).await;
    let backup = file.directory().join("backup.db");
    let endpoint = FileEndpoint::open_existing(file.path.clone()).unwrap();
    let connection = connect(endpoint, writable()).await.unwrap();
    connection.backup_to_file(&backup, call()).await.unwrap();

    for suffix in ["-wal", "-shm", "-journal"] {
        std::fs::write(file.directory().join(format!("test.sqlite3{suffix}")), b"stale").unwrap();
    }
    connection.restore_from_file(&backup, call()).await.unwrap();
    connection.close().await.unwrap();

    assert_eq!(files_in(file.directory()), ["backup.db", "test.sqlite3"]);
}

#[cfg(windows)]
#[tokio::test]
async fn restore_refuses_when_another_handle_locks_the_target() {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
    let file = filled(&["alpha"]).await;
    let backup = file.directory().join("backup.db");
    let connection = file.open().await;
    connection.backup_to_file(&backup, call()).await.unwrap();

    apply(connection.as_ref(), &["INSERT INTO t VALUES ('beta')"])
        .await
        .unwrap();

    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .open(&file.path)
        .unwrap();

    let result = connection.restore_from_file(&backup, call()).await;
    drop(held);

    assert_eq!(result, Err(DriverError::Busy(tablepro_core::BusyReason::FileLocked)));
    assert_eq!(
        query(connection.as_ref(), "SELECT name FROM t ORDER BY name")
            .await
            .rows,
        names(&["alpha", "beta"])
    );
    assert_eq!(files_in(file.directory()), ["backup.db", "test.sqlite3"]);
    connection.close().await.unwrap();
}
