//! Restoring a database file from a local backup file.
//!
//! The source is copied beside the target database, checked with SQLite,
//! flushed, and renamed over the target only after the workspace pool
//! closes its handle, so a failure, stop or corrupt file leaves the
//! database as it was.

use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sqlx::Executor as _;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tablepro_core::{
    CallOptions, DriverError, FileIdentity, LossPhase, OwnedCalls, StopReason, StopRequest, deadline_elapsed,
};

use crate::backup::{GiveUp, HELD_UP_LIMIT, Partial, Settled, blocking, is_beside, joined, remove};
use crate::cipher::{self, Access};
use crate::connection::{StandaloneUse, open_standalone, stopped_before_running};
use crate::create_file::{beside, file_error, remove_sidecars, rename_error, target};
use crate::errors::{map_error, map_open_error};
use crate::interrupt::{InterruptFlag, SqliteStop};
use crate::opened_file::SMALLEST_PAGE;
use crate::sqlite_standalone::SqliteStandalone;

const COPY_CHUNK_BYTES: usize = 64 * 1024;

/// The database a restore replaces, and how to validate a staged backup
/// against its current access settings.
#[derive(Debug)]
pub(crate) struct RestoreTarget {
    pub path: PathBuf,
    pub options: SqliteConnectOptions,
    pub access: Access,
    pub lock_timeout: Duration,
}

/// Replace `target` with `chosen` after staging and validating it.
pub(crate) async fn restore_file(
    calls: &OwnedCalls,
    pool: &SqlitePool,
    restoring: &tokio::sync::RwLock<()>,
    closed: &AtomicBool,
    target_info: RestoreTarget,
    chosen: &Path,
    options: CallOptions,
) -> Result<(), DriverError> {
    let chosen = chosen.to_path_buf();
    let staged = stage_backup(&target_info.path, &chosen, &options).await?;
    validate_staged(calls, &target_info, &staged, &chosen, &options).await?;
    sync_staged(calls, staged.partial.clone(), &staged.destination, &options).await?;
    swap_in_place(pool, restoring, closed, staged, &chosen, &options).await
}

#[derive(Debug)]
struct StagedRestore {
    /// The file to replace: the target path, or the file it links to.
    destination: PathBuf,
    partial: Arc<Partial>,
    len: u64,
}

async fn stage_backup(target_db: &Path, chosen: &Path, options: &CallOptions) -> Result<StagedRestore, DriverError> {
    let target_db = target_db.to_path_buf();
    let chosen = chosen.to_path_buf();
    let cancel = options.cancel().clone();
    let deadline = options.deadline();
    blocking(move || stage_blocking(&target_db, &chosen, &cancel, deadline)).await
}

fn stage_blocking(
    target_db: &Path,
    chosen: &Path,
    cancel: &tokio_util::sync::CancellationToken,
    deadline: Option<tokio::time::Instant>,
) -> Result<StagedRestore, DriverError> {
    let metadata = std::fs::metadata(chosen).map_err(|error| file_error(error.kind(), chosen))?;
    if metadata.is_dir() {
        return Err(DriverError::FileIo {
            path: chosen.to_path_buf(),
            kind: ErrorKind::IsADirectory,
        });
    }
    if !metadata.is_file() {
        return Err(DriverError::NotADatabase {
            path: chosen.to_path_buf(),
        });
    }
    refuse_same_or_sidecar(target_db, chosen)?;
    if metadata.len() == 0 {
        return Err(DriverError::NotADatabase {
            path: chosen.to_path_buf(),
        });
    }

    let destination = match target_db.is_symlink() {
        true => std::fs::canonicalize(target_db).map_err(|error| file_error(error.kind(), target_db))?,
        false => target_db.to_path_buf(),
    };
    let (parent, name) = target(&destination)?;

    let mut source = std::fs::File::open(chosen).map_err(|error| file_error(error.kind(), chosen))?;
    let opened_meta = source.metadata().map_err(|error| file_error(error.kind(), chosen))?;
    if !opened_meta.is_file() || opened_meta.len() == 0 {
        return Err(DriverError::NotADatabase {
            path: chosen.to_path_buf(),
        });
    }

    let (partial, mut output) =
        Partial::create_file(beside(parent, name)).map_err(|error| file_error(error.kind(), &destination))?;
    let partial = Arc::new(partial);
    let mut buffer = vec![0_u8; COPY_CHUNK_BYTES];
    let mut copied = 0_u64;
    loop {
        if cancel.is_cancelled() {
            return Err(stopped_before_running(Some(StopReason::Cancelled)));
        }
        if deadline.is_some_and(|bound| bound <= tokio::time::Instant::now()) {
            return Err(stopped_before_running(Some(StopReason::DeadlineElapsed)));
        }
        let read = source
            .read(&mut buffer)
            .map_err(|error| file_error(error.kind(), chosen))?;
        if read == 0 {
            break;
        }
        output
            .write_all(&buffer[..read])
            .map_err(|error| file_error(error.kind(), &destination))?;
        copied = copied.saturating_add(read as u64);
    }
    // Close the write handle before SQLite opens the staged file so Windows has no sharing conflict.
    drop(output);
    if copied == 0 {
        return Err(DriverError::NotADatabase {
            path: chosen.to_path_buf(),
        });
    }
    Ok(StagedRestore {
        destination,
        partial,
        len: copied,
    })
}

/// Refuse the target database itself, any link to it, and its journal,
/// WAL or SHM sidecars.
fn refuse_same_or_sidecar(target_db: &Path, chosen: &Path) -> Result<(), DriverError> {
    let resolved_source = match chosen.is_symlink() {
        true => std::fs::canonicalize(chosen).map_err(|error| file_error(error.kind(), chosen))?,
        false => chosen.to_path_buf(),
    };
    let same_file =
        FileIdentity::of(target_db).is_some_and(|target| FileIdentity::of(&resolved_source) == Some(target));
    if same_file || is_beside(target_db, &resolved_source) {
        return Err(DriverError::FileIo {
            path: chosen.to_path_buf(),
            kind: ErrorKind::ResourceBusy,
        });
    }
    Ok(())
}

async fn validate_staged(
    calls: &OwnedCalls,
    target_info: &RestoreTarget,
    staged: &StagedRestore,
    chosen: &Path,
    options: &CallOptions,
) -> Result<(), DriverError> {
    let staged_path = staged.partial.path().to_path_buf();
    let check_path = staged_path.clone();
    let open_options = target_info.options.clone().filename(&staged_path).read_only(true);
    let access = target_info.access.clone();
    let encrypted_session = access.version().is_some();
    let lock_timeout = target_info.lock_timeout;
    let staged_len = staged.len;
    let chosen_path = chosen.to_path_buf();

    let (standalone, close) =
        SqliteStandalone::opening(open_standalone(open_options, access, staged_path, StandaloneUse::Read));
    let flag = InterruptFlag::new();
    let stop = Arc::new(SqliteStop::new(flag.clone()));
    let work = move |held: SqliteStandalone, request: StopRequest| async move {
        let opened = tokio::select! {
            biased;
            opened = held.connection() => opened,
            () = request.requested() => Err(stopped_before_running(request.reason())),
        };
        let result = match opened {
            Ok(mut connection) => match flag.install(&mut connection, lock_timeout).await {
                Ok(()) => connection
                    .execute("SELECT count(*) FROM sqlite_schema")
                    .await
                    .map(|_| ())
                    .map_err(|error| map_open_error(error, &check_path)),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        (held, result)
    };
    let checked = calls
        .run_read_then_close(options.clone(), standalone, stop, work, close)
        .await;
    match checked {
        Ok(()) => Ok(()),
        Err(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        }) if options.cancel().is_cancelled() => Err(DriverError::Cancelled),
        Err(error) => Err(map_validation_error(error, &chosen_path, staged_len, encrypted_session)),
    }
}

/// Rewrite validation errors so they name the chosen backup file and
/// report encrypted/key mismatches clearly.
fn map_validation_error(error: DriverError, chosen: &Path, len: u64, encrypted_session: bool) -> DriverError {
    match error {
        DriverError::NotADatabase { .. } => {
            if encrypted_session {
                DriverError::FileKeyRefused {
                    path: chosen.to_path_buf(),
                }
            } else if cipher::SUPPORTED && len > 0 && len.is_multiple_of(SMALLEST_PAGE) {
                DriverError::FileKeyRequired {
                    path: chosen.to_path_buf(),
                }
            } else {
                DriverError::NotADatabase {
                    path: chosen.to_path_buf(),
                }
            }
        }
        DriverError::FileNotFound { .. } => DriverError::FileNotFound {
            path: chosen.to_path_buf(),
        },
        DriverError::FileAccessDenied { .. } => DriverError::FileAccessDenied {
            path: chosen.to_path_buf(),
        },
        DriverError::FileIo { kind, .. } => DriverError::FileIo {
            path: chosen.to_path_buf(),
            kind,
        },
        other => other,
    }
}

/// Flush the staged copy before taking the pool write guard so a stop
/// during fsync leaves the open connection untouched.
async fn sync_staged(
    calls: &OwnedCalls,
    partial: Arc<Partial>,
    destination: &Path,
    options: &CallOptions,
) -> Result<(), DriverError> {
    let destination = destination.to_path_buf();
    let flushing = partial.clone();
    let mut syncing = calls.spawn_owned(blocking(move || {
        flushing.sync().map_err(|error| file_error(error.kind(), &destination))
    }));
    let stopped = tokio::select! {
        biased;
        synced = &mut syncing => return joined(synced),
        () = options.cancel().cancelled() => StopReason::Cancelled,
        () = deadline_elapsed(options.deadline()) => StopReason::DeadlineElapsed,
    };
    let _ = tokio::time::timeout(HELD_UP_LIMIT, remove(partial)).await;
    Err(stopped_before_running(Some(stopped)))
}

async fn swap_in_place(
    pool: &SqlitePool,
    restoring: &tokio::sync::RwLock<()>,
    closed: &AtomicBool,
    staged: StagedRestore,
    chosen: &Path,
    options: &CallOptions,
) -> Result<(), DriverError> {
    let _guard = tokio::select! {
        biased;
        () = options.cancel().cancelled() => return Err(DriverError::Cancelled),
        () = deadline_elapsed(options.deadline()) => {
            return Err(stopped_before_running(Some(StopReason::DeadlineElapsed)));
        }
        guard = restoring.write() => guard,
    };
    if closed.load(Ordering::SeqCst) {
        return Err(DriverError::ConnectionLost {
            during: LossPhase::Idle,
        });
    }
    let pooled = tokio::select! {
        biased;
        () = options.cancel().cancelled() => return Err(DriverError::Cancelled),
        () = deadline_elapsed(options.deadline()) => {
            return Err(stopped_before_running(Some(StopReason::DeadlineElapsed)));
        }
        acquired = pool.acquire() => acquired.map_err(map_error)?,
    };
    if options.cancel().is_cancelled() {
        return Err(DriverError::Cancelled);
    }
    if options
        .deadline()
        .is_some_and(|bound| bound <= tokio::time::Instant::now())
    {
        return Err(stopped_before_running(Some(StopReason::DeadlineElapsed)));
    }
    // Close synchronously so SQLite releases its OS file handle before rename on Windows.
    if let Err(error) = pooled.close().await {
        tracing::warn!(%error, "the workspace connection did not close cleanly before restore");
    }
    // Drain any extra idle handles if the pool size ever grows past WORKSPACE_POOL_MAX_SIZE (1).
    while let Some(extra) = pool.try_acquire() {
        if let Err(error) = extra.close().await {
            tracing::warn!(%error, "an extra workspace connection did not close cleanly before restore");
        }
    }

    let settled = Settled::default();
    let _give_up = GiveUp::new(settled.clone(), staged.partial.clone());
    let chosen = chosen.to_path_buf();
    blocking(move || {
        refuse_same_or_sidecar(&staged.destination, &chosen)?;
        if !settled.take() {
            return Err(DriverError::Cancelled);
        }
        tablepro_core::rename_over(staged.partial.path(), &staged.destination)
            .map_err(|error| rename_error(&error, &staged.destination))?;
        // Stale sidecars from the old database would be replayed into the restored one.
        remove_sidecars(&staged.destination)?;
        if let Ok((parent, _)) = target(&staged.destination)
            && let Err(error) = tablepro_core::sync_directory(parent)
        {
            tracing::warn!(%error, "the folder of a restored database was not flushed");
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;
    use tokio_util::sync::CancellationToken;

    use super::*;

    fn names_in(directory: &TempDir) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn stage_refuses_missing_directory_and_empty_file() {
        let directory = tempfile::tempdir().unwrap();
        let target_db = directory.path().join("live.db");
        std::fs::write(&target_db, b"live").unwrap();
        let cancel = CancellationToken::new();

        let missing = directory.path().join("missing.db");
        assert_eq!(
            stage_blocking(&target_db, &missing, &cancel, None).unwrap_err(),
            DriverError::FileNotFound { path: missing }
        );

        let folder = directory.path().join("dir");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(
            stage_blocking(&target_db, &folder, &cancel, None).unwrap_err(),
            DriverError::FileIo {
                path: folder,
                kind: ErrorKind::IsADirectory,
            }
        );

        let empty = directory.path().join("empty.db");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(
            stage_blocking(&target_db, &empty, &cancel, None).unwrap_err(),
            DriverError::NotADatabase { path: empty }
        );
        assert_eq!(names_in(&directory), ["dir", "empty.db", "live.db"]);
    }

    #[cfg(unix)]
    #[test]
    #[expect(clippy::disallowed_methods, reason = "a test makes its FIFO with mkfifo")]
    fn stage_refuses_a_fifo_and_a_symlink_to_a_fifo() {
        let directory = tempfile::tempdir().unwrap();
        let target_db = directory.path().join("live.db");
        std::fs::write(&target_db, b"live").unwrap();
        let fifo = directory.path().join("backup.fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        let link = directory.path().join("link.db");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        let cancel = CancellationToken::new();

        for path in [&fifo, &link] {
            assert_eq!(
                stage_blocking(&target_db, path, &cancel, None).unwrap_err(),
                DriverError::NotADatabase { path: path.clone() }
            );
        }
        assert_eq!(names_in(&directory), ["backup.fifo", "link.db", "live.db"]);
    }

    #[test]
    fn stage_refuses_the_target_itself_its_links_and_its_sidecars() {
        let directory = tempfile::tempdir().unwrap();
        let target_db = directory.path().join("live.db");
        std::fs::write(&target_db, b"live").unwrap();
        let hard_link = directory.path().join("same.db");
        std::fs::hard_link(&target_db, &hard_link).unwrap();
        let wal = directory.path().join("live.db-wal");
        let shm = directory.path().join("live.db-shm");
        let journal = directory.path().join("live.db-journal");
        for sidecar in [&wal, &shm, &journal] {
            std::fs::write(sidecar, b"sidecar").unwrap();
        }
        let cancel = CancellationToken::new();

        #[cfg(unix)]
        let refused = {
            let link = directory.path().join("link.db");
            std::os::unix::fs::symlink(&target_db, &link).unwrap();
            vec![target_db.clone(), hard_link, wal, shm, journal, link]
        };
        #[cfg(not(unix))]
        let refused = vec![target_db.clone(), hard_link, wal, shm, journal];

        for path in &refused {
            assert_eq!(
                stage_blocking(&target_db, path, &cancel, None).unwrap_err(),
                DriverError::FileIo {
                    path: path.clone(),
                    kind: ErrorKind::ResourceBusy,
                }
            );
        }
    }

    #[test]
    fn stage_honors_cancellation_and_leaves_no_partial_file() {
        let directory = tempfile::tempdir().unwrap();
        let target_db = directory.path().join("live.db");
        let source = directory.path().join("backup.db");
        std::fs::write(&target_db, b"live").unwrap();
        std::fs::write(&source, b"backup bytes").unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();

        assert_eq!(
            stage_blocking(&target_db, &source, &cancel, None).unwrap_err(),
            DriverError::Cancelled
        );
        assert_eq!(names_in(&directory), ["backup.db", "live.db"]);
    }

    #[test]
    fn validation_error_rewrites_path_and_reports_encryption_mismatch() {
        let chosen = Path::new("/tmp/chosen.db");
        let internal = PathBuf::from("/tmp/.live.db.1234.tmp");

        assert_eq!(
            map_validation_error(DriverError::NotADatabase { path: internal.clone() }, chosen, 100, false),
            DriverError::NotADatabase {
                path: chosen.to_path_buf()
            }
        );
        assert_eq!(
            map_validation_error(DriverError::NotADatabase { path: internal.clone() }, chosen, 4096, true),
            DriverError::FileKeyRefused {
                path: chosen.to_path_buf()
            }
        );
        if cipher::SUPPORTED {
            assert_eq!(
                map_validation_error(DriverError::NotADatabase { path: internal }, chosen, 4096, false),
                DriverError::FileKeyRequired {
                    path: chosen.to_path_buf()
                }
            );
        }
    }
}
