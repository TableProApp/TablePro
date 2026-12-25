//! Consistent SQLite backups written atomically with `VACUUM INTO`.
//!
//! SQLite requires a fresh target path that does not exist yet (macOS 27's
//! SQLite refuses even an empty pre-created file). We run `VACUUM INTO` to a
//! unique sibling `.partial` file, restrict its permissions to `0600` on Unix,
//! sync the file, rename it over the destination, and sync the parent folder
//! (`core/docs/decisions/0012-copies-before-a-format-upgrade.md`).

use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use sqlx::AssertSqlSafe;
use sqlx::error::DatabaseError;
use sqlx::sqlite::{SqliteConnection as SqlxConnection, SqliteError};
use tablepro_core::{BusyReason, DriverError, FileIdentity, StopRequest};
use uuid::Uuid;

use crate::errors::{SQLITE_CANTOPEN, SQLITE_READONLY, map_error};

const SQLITE_FULL: i32 = 13;
const SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];
const MAX_PARTIAL_ATTEMPTS: u32 = 16;

#[derive(Debug, Clone)]
pub(crate) struct BackupTarget {
    pub parent: PathBuf,
    pub partial: PathBuf,
    pub destination: PathBuf,
}

/// Validate `destination` against `source` and choose a free sibling `.partial`
/// path in the destination's folder.
pub(crate) fn prepare_target(source: &Path, destination: &Path) -> Result<BackupTarget, DriverError> {
    if destination.as_os_str().is_empty() {
        return Err(invalid_path(destination));
    }
    let Some(file_name) = destination.file_name() else {
        return Err(invalid_path(destination));
    };
    validate_sql_path(destination, destination)?;
    if std::fs::metadata(destination).is_ok_and(|meta| meta.is_dir()) {
        return Err(DriverError::FileIo {
            path: destination.to_path_buf(),
            kind: ErrorKind::IsADirectory,
        });
    }
    if is_same_or_sidecar(source, destination) {
        return Err(invalid_path(destination));
    }
    // A file another window or engine holds open would be pulled out from under it.
    if tablepro_core::held_by_this_process(destination) {
        return Err(DriverError::Busy(BusyReason::FileLocked));
    }
    let parent = parent_of(destination).to_path_buf();
    let parent_meta = std::fs::metadata(&parent).map_err(|error| file_error(error.kind(), destination))?;
    if !parent_meta.is_dir() {
        return Err(DriverError::FileIo {
            path: destination.to_path_buf(),
            kind: ErrorKind::NotADirectory,
        });
    }
    let partial = unique_partial_path(&parent, &file_name.to_string_lossy(), destination)?;
    Ok(BackupTarget {
        parent,
        partial,
        destination: destination.to_path_buf(),
    })
}

/// Run `VACUUM INTO` into a non-existent path and restrict it to `0600` on
/// Unix. On any failure, remove the partial file and any SQLite sidecars.
pub(crate) async fn vacuum_into_new_file(
    connection: &mut SqlxConnection,
    target: &Path,
    destination: &Path,
) -> Result<(), DriverError> {
    check_path_free_blocking(target, destination).await?;
    let sql = vacuum_into_sql(target, destination)?;
    if let Err(error) = sqlx::query(AssertSqlSafe(sql)).execute(&mut *connection).await {
        let primary = raw_sqlite_primary(&error);
        let parent_missing = cleanup_and_check_parent_blocking(target).await;
        return Err(classify_vacuum_primary(primary, parent_missing, destination).unwrap_or_else(|| map_error(error)));
    }
    #[cfg(unix)]
    set_private_mode_blocking(target, destination).await?;
    Ok(())
}

/// Flush the completed `.partial` file, re-check cancellation right before the
/// atomic rename, replace the destination, remove stale sidecars, and sync the
/// parent folder. Once called, this function owns `target.partial` exclusively.
pub(crate) fn finalize_target(target: &BackupTarget, request: &StopRequest) -> Result<(), DriverError> {
    // Windows flushes only a handle opened for writing.
    let synced = std::fs::OpenOptions::new()
        .write(true)
        .open(&target.partial)
        .and_then(|file| file.sync_all());
    if let Err(error) = synced {
        let _ = remove_with_sidecars(&target.partial);
        return Err(file_error(error.kind(), &target.destination));
    }
    if request.is_requested() {
        let _ = remove_with_sidecars(&target.partial);
        return Err(crate::connection::stopped_before_running(request.reason()));
    }
    if let Err(error) = std::fs::rename(&target.partial, &target.destination) {
        let _ = remove_with_sidecars(&target.partial);
        return Err(file_error(error.kind(), &target.destination));
    }
    // Remove stale sidecars left by an earlier database at the destination so
    // SQLite cannot replay them onto the freshly replaced backup.
    remove_sidecars(&target.destination, &target.destination)?;
    tablepro_core::sync_directory(&target.parent).map_err(|error| file_error(error.kind(), &target.destination))
}

/// Remove a partial backup file and its sidecars on a blocking thread.
pub(crate) async fn remove_partial_blocking(path: PathBuf) {
    let _ = tokio::task::spawn_blocking(move || {
        let _ = remove_with_sidecars(&path);
    })
    .await;
}

/// Remove SQLite sidecars before the database file so an interrupted cleanup
/// still leaves the main file for the next pass to notice.
pub(crate) fn remove_with_sidecars(path: &Path) -> std::io::Result<()> {
    for suffix in SIDECARS {
        remove_if_present(&sidecar_path(path, suffix))?;
    }
    remove_if_present(path)
}

fn remove_sidecars(path: &Path, reported: &Path) -> Result<(), DriverError> {
    for suffix in SIDECARS {
        remove_if_present(&sidecar_path(path, suffix)).map_err(|error| file_error(error.kind(), reported))?;
    }
    Ok(())
}

async fn check_path_free_blocking(target: &Path, destination: &Path) -> Result<(), DriverError> {
    let target = target.to_path_buf();
    let destination = destination.to_path_buf();
    tokio::task::spawn_blocking(move || match std::fs::symlink_metadata(&target) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(DriverError::FileIo {
            path: destination,
            kind: ErrorKind::AlreadyExists,
        }),
        Err(error) => Err(file_error(error.kind(), &destination)),
    })
    .await
    .map_err(|error| DriverError::Protocol(format!("checking the backup path stopped: {error}")))?
}

async fn cleanup_and_check_parent_blocking(target: &Path) -> bool {
    let target = target.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let _ = remove_with_sidecars(&target);
        matches!(std::fs::metadata(parent_of(&target)), Err(err) if err.kind() == ErrorKind::NotFound)
    })
    .await
    .unwrap_or(false)
}

#[cfg(unix)]
async fn set_private_mode_blocking(target: &Path, destination: &Path) -> Result<(), DriverError> {
    let target = target.to_path_buf();
    let destination = destination.to_path_buf();
    tokio::task::spawn_blocking(move || {
        if let Err(error) = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)) {
            let _ = remove_with_sidecars(&target);
            return Err(file_error(error.kind(), &destination));
        }
        Ok(())
    })
    .await
    .map_err(|error| DriverError::Protocol(format!("setting backup permissions stopped: {error}")))?
}

/// Build `VACUUM INTO '<escaped>'` as a literal rather than a bind parameter
/// because `attach_guard` only inspects literal filenames; a bound parameter
/// hands the authorizer `NULL` and would be denied whenever another engine
/// holds a file open in this process.
fn vacuum_into_sql(target: &Path, destination: &Path) -> Result<String, DriverError> {
    let text = validate_sql_path(target, destination)?;
    Ok(format!("VACUUM INTO '{}'", text.replace('\'', "''")))
}

fn validate_sql_path<'a>(path: &'a Path, reported: &Path) -> Result<&'a str, DriverError> {
    let text = path.to_str().ok_or_else(|| invalid_path(reported))?;
    if text.is_empty() || text.contains('\0') {
        return Err(invalid_path(reported));
    }
    Ok(text)
}

fn unique_partial_path(parent: &Path, file_name: &str, destination: &Path) -> Result<PathBuf, DriverError> {
    for _ in 0..MAX_PARTIAL_ATTEMPTS {
        let candidate = parent.join(format!(".{file_name}.{}.partial", Uuid::new_v4().simple()));
        validate_sql_path(&candidate, destination)?;
        match std::fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => continue,
            Err(error) => return Err(file_error(error.kind(), destination)),
        }
    }
    Err(DriverError::FileIo {
        path: destination.to_path_buf(),
        kind: ErrorKind::AlreadyExists,
    })
}

fn is_same_or_sidecar(source: &Path, destination: &Path) -> bool {
    if source.as_os_str().is_empty() || source == Path::new(":memory:") {
        return false;
    }
    let mut candidates = vec![source.to_path_buf()];
    if let Ok(canon_source) = std::fs::canonicalize(source) {
        candidates.push(canon_source);
    }
    if let Some(resolved_source) = resolve_via_parent(source) {
        candidates.push(resolved_source);
    }
    let mut protected = Vec::with_capacity(candidates.len() * (SIDECARS.len() + 1));
    for base in candidates {
        for suffix in SIDECARS {
            protected.push(sidecar_path(&base, suffix));
        }
        protected.push(base);
    }
    if let Some(dest_id) = FileIdentity::of(destination)
        && protected
            .iter()
            .any(|candidate| FileIdentity::of(candidate) == Some(dest_id))
    {
        return true;
    }
    let mut targets = vec![destination.to_path_buf()];
    if let Ok(canon_dest) = std::fs::canonicalize(destination) {
        targets.push(canon_dest);
    }
    if let Some(resolved_dest) = resolve_via_parent(destination) {
        targets.push(resolved_dest);
    }
    targets
        .iter()
        .any(|target| protected.iter().any(|candidate| same_path(candidate, target)))
}

fn resolve_via_parent(path: &Path) -> Option<PathBuf> {
    let file_name = path.file_name()?;
    let parent = std::fs::canonicalize(parent_of(path)).ok()?;
    Some(parent.join(file_name))
}

#[cfg(windows)]
fn same_path(left: &Path, right: &Path) -> bool {
    normalize_windows_path(left) == normalize_windows_path(right)
}

#[cfg(windows)]
fn normalize_windows_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_lowercase()
}

#[cfg(not(windows))]
fn same_path(left: &Path, right: &Path) -> bool {
    left == right
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut name = base.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn parent_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn raw_sqlite_primary(error: &sqlx::Error) -> Option<i32> {
    let sqlx::Error::Database(database) = error else {
        return None;
    };
    database
        .try_downcast_ref::<SqliteError>()
        .and_then(|sqlite| sqlite.code())
        .and_then(|code| code.parse::<i32>().ok())
        .map(|extended| extended & 0xff)
}

/// Map `VACUUM INTO` filesystem errors before `errors::map_error` runs,
/// because `errors::classify` turns `SQLITE_READONLY` into
/// `ReadOnly(ServerRejected)` and loses its primary code. Preserve
/// `SQLITE_INTERRUPT` and `SQLITE_BUSY` by returning `None`.
fn classify_vacuum_primary(primary: Option<i32>, parent_missing: bool, destination: &Path) -> Option<DriverError> {
    match primary {
        Some(SQLITE_FULL) => Some(DriverError::FileIo {
            path: destination.to_path_buf(),
            kind: ErrorKind::StorageFull,
        }),
        Some(SQLITE_READONLY) => Some(DriverError::FileIo {
            path: destination.to_path_buf(),
            kind: ErrorKind::ReadOnlyFilesystem,
        }),
        Some(SQLITE_CANTOPEN) if parent_missing => Some(DriverError::FileNotFound {
            path: destination.to_path_buf(),
        }),
        Some(SQLITE_CANTOPEN) => Some(DriverError::FileAccessDenied {
            path: destination.to_path_buf(),
        }),
        _ => None,
    }
}

fn invalid_path(path: &Path) -> DriverError {
    DriverError::FileIo {
        path: path.to_path_buf(),
        kind: ErrorKind::InvalidInput,
    }
}

fn file_error(kind: ErrorKind, path: &Path) -> DriverError {
    let path = path.to_path_buf();
    match kind {
        ErrorKind::NotFound => DriverError::FileNotFound { path },
        ErrorKind::PermissionDenied => DriverError::FileAccessDenied { path },
        kind => DriverError::FileIo { path, kind },
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
    use tablepro_core::meta::TableRef;
    use tablepro_core::statement::{GuardedStatement, StatementBuilder};
    use tablepro_core::{
        CallOptions, Connection, FileEndpoint, ForeignKeyMode, LivenessPolicy, WorkspaceSettings, WriteBatch, WriteKind,
    };
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::connection::SqliteConnection;

    fn call() -> CallOptions {
        CallOptions::new(None, CancellationToken::new())
    }

    async fn seed_db(path: &Path, wal: bool) -> Option<SqlitePool> {
        let options = SqliteConnectOptions::new().filename(path).create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        if wal {
            sqlx::query("PRAGMA journal_mode = WAL").execute(&pool).await.unwrap();
        }
        sqlx::query("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO items (name) VALUES ('alpha'), ('beta')")
            .execute(&pool)
            .await
            .unwrap();
        if wal {
            Some(pool)
        } else {
            pool.close().await;
            None
        }
    }

    async fn open_conn(path: &Path, read_only: bool) -> SqliteConnection {
        let mut settings = WorkspaceSettings::workspace(read_only);
        settings.lock_timeout = Duration::from_secs(2);
        settings.statement_timeout = Duration::from_secs(5);
        SqliteConnection::open(
            &FileEndpoint::open_existing(path.to_path_buf()).unwrap(),
            settings,
            LivenessPolicy::DESKTOP,
        )
        .await
        .unwrap()
    }

    async fn read_names(path: &Path) -> Vec<String> {
        let options = SqliteConnectOptions::new().filename(path).read_only(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        let names: Vec<String> = sqlx::query_scalar("SELECT name FROM items ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        pool.close().await;
        names
    }

    fn partial_files(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".partial"))
            .collect()
    }

    #[tokio::test]
    async fn round_trip_backup_copies_schema_and_rows() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        let dest = dir.path().join("backup.db");
        seed_db(&source, false).await;
        let conn = open_conn(&source, false).await;

        assert!(conn.supports_file_backup());
        conn.backup_to_file(&dest, call()).await.unwrap();
        conn.close().await.unwrap();

        assert_eq!(read_names(&dest).await, ["alpha", "beta"]);
        assert!(partial_files(dir.path()).is_empty());
        #[cfg(unix)]
        assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[tokio::test]
    async fn backup_includes_uncheckpointed_wal_rows() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("wal.db");
        let dest = dir.path().join("wal-backup.db");
        // Keep the writer pool open so SQLite stays in WAL mode without
        // checkpointing before the backup runs.
        let writer = seed_db(&source, true).await.unwrap();
        let conn = open_conn(&source, false).await;
        let mut builder = StatementBuilder::new();
        builder.push_sql("INSERT INTO items (name) VALUES ('gamma')");
        let batch = WriteBatch::new(
            WriteKind::RowChanges,
            TableRef::unqualified("items"),
            vec![GuardedStatement::unguarded(builder.finish())],
            ForeignKeyMode::Enforced,
        );
        conn.write_batch(&batch, call()).await.unwrap();

        conn.backup_to_file(&dest, call()).await.unwrap();
        conn.close().await.unwrap();
        writer.close().await;

        assert_eq!(read_names(&dest).await, ["alpha", "beta", "gamma"]);
        assert!(partial_files(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn backup_works_on_read_only_connection() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("ro.db");
        let dest = dir.path().join("ro-backup.db");
        seed_db(&source, false).await;
        let conn = open_conn(&source, true).await;

        assert!(conn.supports_file_backup());
        conn.backup_to_file(&dest, call()).await.unwrap();
        conn.close().await.unwrap();

        assert_eq!(read_names(&dest).await, ["alpha", "beta"]);
    }

    #[tokio::test]
    async fn backup_replaces_existing_other_file_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        let dest = dir.path().join("existing.db");
        seed_db(&source, false).await;
        std::fs::write(&dest, b"old content").unwrap();
        let conn = open_conn(&source, false).await;

        conn.backup_to_file(&dest, call()).await.unwrap();
        conn.close().await.unwrap();

        assert_eq!(read_names(&dest).await, ["alpha", "beta"]);
        assert!(partial_files(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn backup_refuses_overwriting_active_database_or_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("active.db");
        seed_db(&source, false).await;
        let conn = open_conn(&source, false).await;

        for target in [
            source.clone(),
            sidecar_path(&source, "-wal"),
            sidecar_path(&source, "-shm"),
            sidecar_path(&source, "-journal"),
        ] {
            let err = conn.backup_to_file(&target, call()).await.unwrap_err();
            assert_eq!(
                err,
                DriverError::FileIo {
                    path: target,
                    kind: ErrorKind::InvalidInput,
                }
            );
        }
        #[cfg(unix)]
        {
            let link = dir.path().join("link.db");
            std::os::unix::fs::symlink(&source, &link).unwrap();
            let err = conn.backup_to_file(&link, call()).await.unwrap_err();
            assert_eq!(
                err,
                DriverError::FileIo {
                    path: link,
                    kind: ErrorKind::InvalidInput,
                }
            );
        }
        conn.close().await.unwrap();
        assert_eq!(read_names(&source).await, ["alpha", "beta"]);
        assert!(partial_files(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn backup_refuses_empty_directory_and_nul_paths() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        seed_db(&source, false).await;
        let conn = open_conn(&source, false).await;

        assert!(matches!(
            conn.backup_to_file(Path::new(""), call()).await,
            Err(DriverError::FileIo {
                kind: ErrorKind::InvalidInput,
                ..
            })
        ));
        assert!(matches!(
            conn.backup_to_file(dir.path(), call()).await,
            Err(DriverError::FileIo {
                kind: ErrorKind::IsADirectory,
                ..
            })
        ));
        let with_nul = dir.path().join("bad\0name.db");
        assert!(matches!(
            conn.backup_to_file(&with_nul, call()).await,
            Err(DriverError::FileIo {
                kind: ErrorKind::InvalidInput,
                ..
            })
        ));
        conn.close().await.unwrap();
        assert!(partial_files(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn backup_escapes_single_quotes_in_destination_path() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        let quoted_dir = dir.path().join("o'brien");
        std::fs::create_dir(&quoted_dir).unwrap();
        let dest = quoted_dir.join("it's a backup.db");
        seed_db(&source, false).await;
        let conn = open_conn(&source, false).await;

        conn.backup_to_file(&dest, call()).await.unwrap();
        conn.close().await.unwrap();

        assert_eq!(read_names(&dest).await, ["alpha", "beta"]);
        assert!(partial_files(&quoted_dir).is_empty());
    }

    #[tokio::test]
    async fn vacuum_into_new_file_refuses_existing_target_and_cleans_up_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        seed_db(&source, false).await;
        let options = SqliteConnectOptions::new().filename(&source);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        let mut conn = pool.acquire().await.unwrap();

        let existing = dir.path().join(".taken.partial");
        std::fs::write(&existing, b"").unwrap();
        let err = vacuum_into_new_file(&mut conn, &existing, &dir.path().join("dest.db"))
            .await
            .unwrap_err();
        assert_eq!(
            err,
            DriverError::FileIo {
                path: dir.path().join("dest.db"),
                kind: ErrorKind::AlreadyExists,
            }
        );
        assert_eq!(std::fs::metadata(&existing).unwrap().len(), 0);

        let missing_dir = dir.path().join("missing").join(".copy.partial");
        let err = vacuum_into_new_file(&mut conn, &missing_dir, &dir.path().join("missing/dest.db"))
            .await
            .unwrap_err();
        assert!(matches!(err, DriverError::FileNotFound { .. }), "{err:?}");
        assert!(!missing_dir.exists());
    }

    #[tokio::test]
    async fn backup_honors_pre_cancelled_token_without_touching_destination() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        let dest = dir.path().join("keep.db");
        seed_db(&source, false).await;
        std::fs::write(&dest, b"original").unwrap();
        let conn = open_conn(&source, false).await;

        let cancel = CancellationToken::new();
        cancel.cancel();
        let err = conn
            .backup_to_file(&dest, CallOptions::new(None, cancel))
            .await
            .unwrap_err();
        conn.close().await.unwrap();

        assert_eq!(err, DriverError::Cancelled);
        assert_eq!(std::fs::read(&dest).unwrap(), b"original");
        assert!(partial_files(dir.path()).is_empty());
    }

    #[test]
    fn vacuum_into_sql_doubles_single_quotes_and_rejects_nul() {
        let dest = Path::new("/tmp/dest.db");
        let target = Path::new("/tmp/o'brien/.it's.partial");
        assert_eq!(
            vacuum_into_sql(target, dest).unwrap(),
            "VACUUM INTO '/tmp/o''brien/.it''s.partial'"
        );
        assert!(matches!(
            vacuum_into_sql(Path::new("/tmp/bad\0.partial"), dest),
            Err(DriverError::FileIo {
                kind: ErrorKind::InvalidInput,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn backup_removes_stale_sidecars_beside_replaced_destination() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        let dest = dir.path().join("existing.db");
        seed_db(&source, false).await;
        std::fs::write(&dest, b"old content").unwrap();
        for suffix in SIDECARS {
            std::fs::write(sidecar_path(&dest, suffix), b"stale").unwrap();
        }
        let conn = open_conn(&source, false).await;

        conn.backup_to_file(&dest, call()).await.unwrap();
        conn.close().await.unwrap();

        assert_eq!(read_names(&dest).await, ["alpha", "beta"]);
        for suffix in SIDECARS {
            assert!(!sidecar_path(&dest, suffix).exists(), "stale {suffix} remained");
        }
    }

    #[tokio::test]
    async fn backup_refuses_destination_held_by_this_process() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        let other = dir.path().join("other.db");
        seed_db(&source, false).await;
        seed_db(&other, false).await;
        let conn = open_conn(&source, false).await;
        #[cfg(unix)]
        let _held = std::fs::File::open(&other).unwrap();
        let _claim = tablepro_core::claim_file(&other, "sqlite").unwrap();

        let err = conn.backup_to_file(&other, call()).await.unwrap_err();
        conn.close().await.unwrap();

        assert_eq!(err, DriverError::Busy(BusyReason::FileLocked));
        assert_eq!(read_names(&other).await, ["alpha", "beta"]);
    }

    #[test]
    fn classify_vacuum_primary_maps_filesystem_codes_and_preserves_interrupt_and_busy() {
        let dest = Path::new("/tmp/backup.db");
        assert_eq!(
            classify_vacuum_primary(Some(SQLITE_FULL), false, dest),
            Some(DriverError::FileIo {
                path: dest.to_path_buf(),
                kind: ErrorKind::StorageFull,
            })
        );
        assert_eq!(
            classify_vacuum_primary(Some(SQLITE_READONLY), false, dest),
            Some(DriverError::FileIo {
                path: dest.to_path_buf(),
                kind: ErrorKind::ReadOnlyFilesystem,
            })
        );
        assert_eq!(
            classify_vacuum_primary(Some(SQLITE_CANTOPEN), true, dest),
            Some(DriverError::FileNotFound {
                path: dest.to_path_buf(),
            })
        );
        assert_eq!(
            classify_vacuum_primary(Some(SQLITE_CANTOPEN), false, dest),
            Some(DriverError::FileAccessDenied {
                path: dest.to_path_buf(),
            })
        );
        assert_eq!(
            classify_vacuum_primary(Some(crate::errors::SQLITE_INTERRUPT), false, dest),
            None
        );
        assert_eq!(
            classify_vacuum_primary(Some(crate::errors::SQLITE_BUSY), false, dest),
            None
        );
    }
}
