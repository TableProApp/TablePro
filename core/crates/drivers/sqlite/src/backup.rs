//! A copy of the whole database in a file of its own, made with
//! `VACUUM INTO`.
//!
//! The copy is written beside the destination and renamed over it once it
//! is whole and on the disk, so a stop, a failure or a full disk leaves
//! the file that was there as it was.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sqlx::AssertSqlSafe;
use sqlx::Executor as _;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection as SqlxConnection};
use tablepro_core::{
    CallOptions, DriverError, FileIdentity, LossPhase, OwnedCalls, StopReason, StopRequest, deadline_elapsed,
};

use crate::cipher::{self, Access};
use crate::cipher_default::CipherDefault;
use crate::connection::{StandaloneUse, open_standalone, stopped_before_running};
use crate::create_file::{beside, file_error, private_file, remove_sidecars, rename_error, sidecars, target};
use crate::errors::{SQLITE_FULL, map_error, primary_of};
use crate::interrupt::{InterruptFlag, SqliteStop};
use crate::sqlite_standalone::SqliteStandalone;

/// The database a backup copies, and how to open it.
#[derive(Debug)]
pub(crate) struct BackupSource {
    pub path: PathBuf,
    pub options: SqliteConnectOptions,
    pub access: Access,
    pub lock_timeout: Duration,
}

/// Copy `source` to `chosen` on a connection of its own: a large file
/// takes minutes, and the workspace has one connection for everything
/// else.
pub(crate) async fn back_up(
    calls: &OwnedCalls,
    source: BackupSource,
    chosen: &Path,
    options: CallOptions,
) -> Result<(), DriverError> {
    let (path, chosen) = (source.path.clone(), chosen.to_path_buf());
    let target = blocking(move || BackupTarget::prepare(&path, &chosen)).await?;
    copy(calls, source, &target, &options).await?;
    // Apart from the copy, since nothing interrupts a flush: a stop waits for a slow disk no longer than the grace, and
    // the flush then ends on its own.
    let settled = Settled::default();
    let abandon = settled.clone();
    let mut finishing = calls.spawn_owned(blocking(move || target.finish(&settled)));
    let _abandoned_with_the_caller = AbandonOnDrop(abandon.clone());
    let stopped = tokio::select! {
        biased;
        finished = &mut finishing => return joined(finished),
        () = options.cancel().cancelled() => StopReason::Cancelled,
        () = deadline_elapsed(options.deadline()) => StopReason::DeadlineElapsed,
    };
    if !abandon.take() {
        // The new file is being put in place, which takes no time.
        return joined(finishing.await);
    }
    let _ = tokio::time::timeout(calls.cancel_grace(), finishing).await;
    Err(stopped_before_running(Some(stopped)))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, DriverError> + Send + 'static,
) -> Result<T, DriverError> {
    joined(tokio::task::spawn_blocking(work).await)
}

fn joined<T>(ended: Result<Result<T, DriverError>, tokio::task::JoinError>) -> Result<T, DriverError> {
    ended.map_err(|error| DriverError::Protocol(format!("writing the backup stopped: {error}")))?
}

async fn copy(
    calls: &OwnedCalls,
    source: BackupSource,
    target: &BackupTarget,
    options: &CallOptions,
) -> Result<(), DriverError> {
    let sql = vacuum_into(&target.partial.0, &target.chosen)?;
    let BackupSource {
        path,
        options: open,
        access,
        lock_timeout,
    } = source;
    let version = access.version();
    let (standalone, close) = SqliteStandalone::opening(open_standalone(open, access, path, StandaloneUse::Backup));
    let partial = target.partial.clone();
    let close = async move {
        close.await;
        // Windows removes no file SQLite still has open.
        drop(partial);
    };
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
                Ok(()) => vacuum(&mut connection, sql, version, &request).await,
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        (held, result)
    };
    let copied = calls
        .run_read_then_close(options.clone(), standalone, stop, work, close)
        .await;
    match copied {
        Err(error) if primary_of(&error) == Some(SQLITE_FULL) => {
            Err(file_error(ErrorKind::StorageFull, &target.chosen))
        }
        // A write held up by the disk past the grace. Only the backup's own connection went with it.
        Err(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        }) if options.cancel().is_cancelled() => Err(DriverError::Cancelled),
        copied => copied,
    }
}

async fn vacuum(
    connection: &mut SqlxConnection,
    sql: String,
    version: Option<cipher::CipherVersion>,
    request: &StopRequest,
) -> Result<(), DriverError> {
    // The copy takes this from the connection, and `finish` flushes it, where a stop does not have to wait for the disk.
    // It reads the schema, so it runs here, where a stop reaches its wait for a lock.
    connection
        .execute("PRAGMA synchronous = OFF")
        .await
        .map_err(map_error)?;
    let halt = || request.is_requested();
    // The copy takes its settings from the process's default, not from the file it copies.
    let _default = match version {
        Some(version) => CipherDefault::holding(version, halt).await,
        None => None,
    };
    if halt() {
        return Err(stopped_before_running(request.reason()));
    }
    connection
        .execute(AssertSqlSafe(sql))
        .await
        .map(|_| ())
        .map_err(map_error)
}

/// The path is a literal rather than a bound value because the check in
/// `attach_guard` sees only a name the statement spells.
fn vacuum_into(partial: &Path, chosen: &Path) -> Result<String, DriverError> {
    let text = partial
        .to_str()
        .ok_or_else(|| file_error(ErrorKind::InvalidInput, chosen))?;
    Ok(format!("VACUUM INTO '{}'", text.replace('\'', "''")))
}

/// Who had the last word on a copy: the caller, who gave up on it, or the
/// rename. Whoever takes it first.
#[derive(Debug, Clone, Default)]
struct Settled(Arc<AtomicBool>);

impl Settled {
    fn take(&self) -> bool {
        !self.0.swap(true, Ordering::SeqCst)
    }
}

struct AbandonOnDrop(Settled);

impl Drop for AbandonOnDrop {
    fn drop(&mut self) {
        self.0.take();
    }
}

/// The file the copy is written to, gone with its last holder unless it
/// was renamed.
#[derive(Debug)]
struct Partial(PathBuf);

impl Partial {
    /// Made before SQLite writes to it, which would let others read it.
    fn create(path: PathBuf) -> std::io::Result<Self> {
        private_file().open(&path)?;
        let partial = Self(path);
        // Apple's SQLite refuses a file that is there, even an empty one.
        if !cipher::SUPPORTED {
            std::fs::remove_file(&partial.0)?;
        }
        Ok(partial)
    }

    fn sync(&self) -> std::io::Result<()> {
        // Windows flushes only a handle opened for writing.
        let file = std::fs::OpenOptions::new().write(true).open(&self.0)?;
        #[cfg(unix)]
        if !cipher::SUPPORTED {
            file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        }
        file.sync_all()
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        for path in sidecars(&self.0).chain([self.0.clone()]) {
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    tracing::warn!(%error, "an unfinished backup was not removed");
                }
                _ => {}
            }
        }
    }
}

#[derive(Debug)]
struct BackupTarget {
    source: PathBuf,
    /// The path the user named, which is the one an error names.
    chosen: PathBuf,
    /// The file to replace: `chosen`, or the file it links to.
    destination: PathBuf,
    partial: Arc<Partial>,
}

impl BackupTarget {
    fn prepare(source: &Path, chosen: &Path) -> Result<Self, DriverError> {
        if chosen.is_dir() {
            return Err(DriverError::FileIo {
                path: chosen.to_path_buf(),
                kind: ErrorKind::IsADirectory,
            });
        }
        let destination = match chosen.is_symlink() {
            true => std::fs::canonicalize(chosen).map_err(|error| file_error(error.kind(), chosen))?,
            false => chosen.to_path_buf(),
        };
        refuse_open_file(source, &destination, chosen)?;
        let (parent, name) = target(&destination)?;
        let partial = Partial::create(beside(parent, name)).map_err(|error| file_error(error.kind(), chosen))?;
        Ok(Self {
            source: source.to_path_buf(),
            chosen: chosen.to_path_buf(),
            destination,
            partial: Arc::new(partial),
        })
    }

    /// Put the whole copy where the user asked for it.
    fn finish(self, settled: &Settled) -> Result<(), DriverError> {
        let failed = |error: std::io::Error| file_error(error.kind(), &self.chosen);
        self.partial.sync().map_err(failed)?;
        // The copy may have taken minutes, and a window opened since then may have the file.
        let _opening = tablepro_core::opening_file_blocking();
        refuse_open_file(&self.source, &self.destination, &self.chosen)?;
        if !settled.take() {
            return Err(DriverError::Cancelled);
        }
        std::fs::rename(&self.partial.0, &self.destination).map_err(|error| rename_error(&error, &self.chosen))?;
        // What an earlier database left here would be replayed into the copy.
        remove_sidecars(&self.destination)?;
        // The copy is in place and whole, so this is no failed backup.
        if let Ok((parent, _)) = target(&self.destination)
            && let Err(error) = tablepro_core::sync_directory(parent)
        {
            tracing::warn!(%error, "the folder of a backup was not flushed");
        }
        Ok(())
    }
}

/// Refuse the database itself, what SQLite keeps beside it, and any other
/// file this app has open, which would be pulled out from under it.
fn refuse_open_file(source: &Path, destination: &Path, chosen: &Path) -> Result<(), DriverError> {
    let same_file = FileIdentity::of(source).is_some_and(|source| FileIdentity::of(destination) == Some(source));
    if same_file || is_beside(source, destination) || tablepro_core::held_by_this_process(destination) {
        return Err(DriverError::FileIo {
            path: chosen.to_path_buf(),
            kind: ErrorKind::ResourceBusy,
        });
    }
    Ok(())
}

/// Whether SQLite keeps, or would make, the journal, log or index of
/// `source` at `path`.
fn is_beside(source: &Path, path: &Path) -> bool {
    let source = std::fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
    let folder = |path: &Path| path.parent().and_then(FileIdentity::of);
    let name = |path: &Path| path.file_name().map(std::ffi::OsStr::to_ascii_lowercase);
    folder(path).is_some()
        && folder(path) == folder(&source)
        && sidecars(&source).any(|sidecar| name(&sidecar) == name(path))
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    /// A database, last week's backup of it, and a copy ready to replace
    /// that.
    fn replacing() -> (TempDir, PathBuf, BackupTarget) {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("shop.db");
        let destination = directory.path().join("backup.db");
        std::fs::write(&source, b"the database").unwrap();
        std::fs::write(&destination, b"last week").unwrap();
        let target = BackupTarget::prepare(&source, &destination).unwrap();
        std::fs::write(&target.partial.0, b"today").unwrap();
        (directory, destination, target)
    }

    fn names_in(directory: &TempDir) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_whole_copy_replaces_the_destination() {
        let (directory, destination, target) = replacing();

        assert_eq!(target.finish(&Settled::default()), Ok(()));

        assert_eq!(std::fs::read(&destination).unwrap(), b"today");
        assert_eq!(names_in(&directory), ["backup.db", "shop.db"]);
    }

    #[test]
    fn a_copy_the_caller_gave_up_on_replaces_nothing_and_is_removed() {
        let (directory, destination, target) = replacing();
        let settled = Settled::default();
        drop(AbandonOnDrop(settled.clone()));

        assert_eq!(target.finish(&settled), Err(DriverError::Cancelled));

        assert_eq!(std::fs::read(&destination).unwrap(), b"last week");
        assert_eq!(names_in(&directory), ["backup.db", "shop.db"]);
    }

    // Unix lists the descriptors this process holds; on Windows the rename itself is refused.
    #[cfg(unix)]
    #[test]
    fn a_destination_opened_during_the_copy_is_kept() {
        let (directory, destination, target) = replacing();
        let opened = std::fs::File::open(&destination).unwrap();

        assert_eq!(
            target.finish(&Settled::default()),
            Err(DriverError::FileIo {
                path: destination.clone(),
                kind: ErrorKind::ResourceBusy,
            })
        );

        drop(opened);
        assert_eq!(std::fs::read(&destination).unwrap(), b"last week");
        assert_eq!(names_in(&directory), ["backup.db", "shop.db"]);
    }

    #[cfg(all(unix, any(not(target_vendor = "apple"), feature = "sqlcipher")))]
    #[test]
    fn nobody_else_can_read_the_copy_while_it_is_written() {
        use std::os::unix::fs::PermissionsExt;

        let (_directory, _destination, target) = replacing();

        let mode = std::fs::metadata(&target.partial.0).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_quote_in_the_path_stays_inside_the_name() {
        assert_eq!(
            vacuum_into(Path::new("/tmp/o'brien/it's.db"), Path::new("/tmp/chosen.db")),
            Ok("VACUUM INTO '/tmp/o''brien/it''s.db'".to_owned())
        );
    }
}
