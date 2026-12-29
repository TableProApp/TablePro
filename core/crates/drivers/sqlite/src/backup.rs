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

use sqlx::sqlite::{LockedSqliteHandle, SqliteConnectOptions, SqliteConnection as SqlxConnection};
use sqlx::{AssertSqlSafe, Connection as _, Executor as _};
use tablepro_core::{
    CallOptions, DriverError, FileIdentity, LossPhase, OwnedCalls, StopReason, StopRequest, deadline_elapsed,
};

use crate::cipher::{self, Access};
use crate::cipher_default::CipherDefault;
use crate::connection::{StandaloneUse, open_standalone, stopped_before_running};
use crate::create_file::{beside, file_error, private_file, remove_sidecars, rename_error, sidecars, target};
use crate::errors::{extended_of, map_error};
use crate::interrupt::{InterruptFlag, SqliteStop};
use crate::sqlite_standalone::SqliteStandalone;

/// How long past the grace a stop waits for the copy to go. On Windows
/// that takes until SQLite has closed it, and a flush can slow it down.
pub(super) const HELD_UP_LIMIT: Duration = Duration::from_secs(30);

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
    put_in_place(calls, target, &options).await
}

/// Apart from the copy, since nothing interrupts a flush: a stop waits for
/// the copy to go, not for the flush, which then ends on its own.
async fn put_in_place(calls: &OwnedCalls, target: BackupTarget, options: &CallOptions) -> Result<(), DriverError> {
    let giving_up = GiveUp {
        settled: Settled::default(),
        partial: target.partial.clone(),
    };
    let settled = giving_up.settled.clone();
    let mut finishing = calls.spawn_owned(blocking(move || target.finish(&settled)));
    let stopped = tokio::select! {
        biased;
        finished = &mut finishing => return joined(finished),
        () = options.cancel().cancelled() => StopReason::Cancelled,
        () = deadline_elapsed(options.deadline()) => StopReason::DeadlineElapsed,
    };
    if !giving_up.settled.take() {
        // The new file is being put in place, which takes no time.
        return joined(finishing.await);
    }
    // Before the call answers, grace or not: the app may quit then, and nothing removes the copy after that.
    let _ = tokio::time::timeout(HELD_UP_LIMIT, remove(giving_up.partial.clone())).await;
    Err(stopped_before_running(Some(stopped)))
}

pub(super) async fn remove(partial: Arc<Partial>) {
    let _ = tokio::task::spawn_blocking(move || partial.remove()).await;
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, DriverError> + Send + 'static,
) -> Result<T, DriverError> {
    joined(tokio::task::spawn_blocking(work).await)
}

pub(super) fn joined<T>(ended: Result<Result<T, DriverError>, tokio::task::JoinError>) -> Result<T, DriverError> {
    ended.map_err(|error| DriverError::Protocol(format!("writing the backup stopped: {error}")))?
}

async fn copy(
    calls: &OwnedCalls,
    source: BackupSource,
    target: &BackupTarget,
    options: &CallOptions,
) -> Result<(), DriverError> {
    let sql = vacuum_into(&target.partial.0, &target.chosen)?;
    let chosen = target.chosen.clone();
    let BackupSource {
        path,
        options: open,
        access,
        lock_timeout,
    } = source;
    let version = access.version();
    let copied = CopiedFile {
        path: target.partial.0.clone(),
        options: open.clone().filename(&target.partial.0),
        access: access.clone(),
    };
    let (standalone, close) = SqliteStandalone::opening(open_standalone(open, access, path, StandaloneUse::Backup));
    let partial = target.partial.clone();
    let whole = Arc::new(AtomicBool::new(false));
    let copied_whole = whole.clone();
    let (removed, gone) = tokio::sync::oneshot::channel::<()>();
    let mut removed = Some(removed);
    let close = async move {
        // A disk that holds up a write holds up the close too, and the app may quit meanwhile. Windows removes no file
        // SQLite still has open.
        if cfg!(unix) && !whole.load(Ordering::SeqCst) {
            remove(partial.clone()).await;
            removed = None;
        }
        close.await;
        drop(partial);
        drop(removed);
    };
    let flag = InterruptFlag::new();
    let stop = Arc::new(SqliteStop::new(flag.clone()));
    let work = move |held: SqliteStandalone, request: StopRequest| async move {
        let opened = tokio::select! {
            biased;
            opened = held.connection() => opened,
            () = request.requested() => Err(stopped_before_running(request.reason())),
        };
        let made = async {
            let mut connection = opened?;
            flag.install(&mut connection, lock_timeout).await?;
            vacuum(&mut connection, sql, version, &chosen, &request).await
        };
        let result = match made.await {
            Ok(()) => copied.check().await,
            Err(error) => Err(error),
        };
        copied_whole.store(result.is_ok(), Ordering::SeqCst);
        (held, result)
    };
    let copied = calls
        .run_read_then_close(options.clone(), standalone, stop, work, close)
        .await;
    // The call answers at the grace, done or not, and nothing removes the copy once the app has quit.
    if copied.is_err() {
        let _ = tokio::time::timeout(HELD_UP_LIMIT, gone).await;
    }
    match copied {
        // A write held up by the disk past the grace. Only the backup's own connection went with it.
        Err(DriverError::ConnectionLost {
            during: LossPhase::Statement,
        }) if options.cancel().is_cancelled() => Err(DriverError::Cancelled),
        copied => copied,
    }
}

/// What `VACUUM INTO` wrote, before it takes the place of a file the user may have no other copy of.
struct CopiedFile {
    path: PathBuf,
    options: SqliteConnectOptions,
    access: Access,
}

impl CopiedFile {
    /// Read as the original is. SQLite takes a file of no bytes for an empty database, and a copy
    /// has a page at the least.
    async fn check(self) -> Result<(), DriverError> {
        let path = self.path.clone();
        let written = blocking(move || std::fs::metadata(&path).map_err(|error| file_error(error.kind(), &path)));
        if written.await?.len() == 0 {
            return Err(DriverError::Protocol("SQLite wrote nothing into the copy".to_owned()));
        }
        let mut connection = open_standalone(self.options, self.access, self.path, StandaloneUse::Read).await?;
        let read = connection
            .execute("SELECT count(*) FROM sqlite_schema")
            .await
            .map(|_| ())
            .map_err(map_error);
        let _ = connection.close().await;
        read
    }
}

async fn vacuum(
    connection: &mut SqlxConnection,
    sql: String,
    version: Option<cipher::CipherVersion>,
    chosen: &Path,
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
    let Err(error) = connection.execute(AssertSqlSafe(sql)).await.map_err(map_error) else {
        return Ok(());
    };
    let system = match connection.lock_handle().await {
        Ok(mut handle) => system_error(&mut handle),
        Err(_) => ErrorKind::Other,
    };
    Err(refused_write(&error, system).map_or(error, |kind| file_error(kind, chosen)))
}

/// Why the disk refused the copy, or `None` when `error` is about
/// something else. The database is open read-only, so a write that failed
/// was one to the copy. SQLite tells only a full disk apart; the rest is
/// `system`, the error number it kept.
fn refused_write(error: &DriverError, system: ErrorKind) -> Option<ErrorKind> {
    match extended_of(error)? {
        libsqlite3_sys::SQLITE_FULL => Some(ErrorKind::StorageFull),
        libsqlite3_sys::SQLITE_IOERR_WRITE
        | libsqlite3_sys::SQLITE_IOERR_FSYNC
        | libsqlite3_sys::SQLITE_IOERR_TRUNCATE => Some(match system {
            ErrorKind::FileTooLarge | ErrorKind::QuotaExceeded => system,
            _ => ErrorKind::Other,
        }),
        _ => None,
    }
}

fn system_error(handle: &mut LockedSqliteHandle<'_>) -> ErrorKind {
    let raw = handle.as_raw_handle();
    // SAFETY: the lock guard is held for the whole call, so the connection
    // is open and sqlx's worker thread makes no call on it meanwhile. The
    // function only reads a number the connection kept.
    let number = unsafe { libsqlite3_sys::sqlite3_system_errno(raw.as_ptr()) };
    std::io::Error::from_raw_os_error(number).kind()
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
pub(super) struct Settled(Arc<AtomicBool>);

impl Settled {
    pub(super) fn take(&self) -> bool {
        !self.0.swap(true, Ordering::SeqCst)
    }
}

/// Gives the copy up when its caller goes away.
pub(super) struct GiveUp {
    settled: Settled,
    partial: Arc<Partial>,
}

impl GiveUp {
    pub(super) fn new(settled: Settled, partial: Arc<Partial>) -> Self {
        Self { settled, partial }
    }
}

impl Drop for GiveUp {
    fn drop(&mut self) {
        if self.settled.take() {
            self.partial.remove();
        }
    }
}

/// The file the copy is written to, gone with its last holder unless it
/// was renamed.
#[derive(Debug)]
pub(super) struct Partial(PathBuf);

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

    /// Made with private permissions and kept open for copying bytes in.
    pub(super) fn create_file(path: PathBuf) -> std::io::Result<(Self, std::fs::File)> {
        let file = private_file().open(&path)?;
        Ok((Self(path), file))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn sync(&self) -> std::io::Result<()> {
        // Windows flushes only a handle opened for writing.
        let file = std::fs::OpenOptions::new().write(true).open(&self.0)?;
        #[cfg(unix)]
        if !cipher::SUPPORTED {
            file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        }
        file.sync_all()
    }

    /// Also run while the file is still being flushed or, on Unix, written:
    /// its name goes at once, and its space when the last handle closes.
    pub(super) fn remove(&self) {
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

impl Drop for Partial {
    fn drop(&mut self) {
        self.remove();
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
        tablepro_core::rename_over(&self.partial.0, &self.destination)
            .map_err(|error| rename_error(&error, &self.chosen))?;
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
pub(super) fn is_beside(source: &Path, path: &Path) -> bool {
    let source = std::fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
    let folder = |path: &Path| path.parent().and_then(FileIdentity::of);
    let name = |path: &Path| path.file_name().map(std::ffi::OsStr::to_ascii_lowercase);
    folder(path).is_some()
        && folder(path) == folder(&source)
        && sidecars(&source).any(|sidecar| name(&sidecar) == name(path))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods, reason = "a test makes its FIFO with mkfifo")]

    use tablepro_core::{ServerCode, ServerDiagnostics};
    use tempfile::TempDir;
    use tokio_util::sync::CancellationToken;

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

    // As an antivirus or backup tool has it, sharing reads and writes but no rename.
    #[cfg(windows)]
    #[test]
    fn a_destination_another_program_has_open_for_a_moment_is_replaced() {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
        let (directory, destination, target) = replacing();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ_WRITE)
            .open(&destination)
            .unwrap();
        let holder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(held);
        });

        assert_eq!(target.finish(&Settled::default()), Ok(()));

        holder.join().unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"today");
        assert_eq!(names_in(&directory), ["backup.db", "shop.db"]);
    }

    #[test]
    fn a_copy_the_caller_gave_up_on_replaces_nothing_and_is_removed() {
        let (directory, destination, target) = replacing();
        let settled = Settled::default();
        assert!(settled.take());

        assert_eq!(target.finish(&settled), Err(DriverError::Cancelled));

        assert_eq!(std::fs::read(&destination).unwrap(), b"last week");
        assert_eq!(names_in(&directory), ["backup.db", "shop.db"]);
    }

    // The app quits once a stopped backup has answered, and nothing removes the file after that.
    #[tokio::test]
    async fn a_copy_given_up_during_the_last_step_is_gone_before_that_step_ends() {
        let calls = OwnedCalls::new(Duration::from_secs(5));
        let held_up = tablepro_core::opening_file().await;

        let (directory, destination, target) = replacing();
        let options = CallOptions::new(None, CancellationToken::new());
        options.cancel().cancel();
        let answer = put_in_place(&calls, target, &options).await;
        assert_eq!(answer, Err(DriverError::Cancelled));
        assert_eq!(names_in(&directory), ["backup.db", "shop.db"]);
        assert_eq!(std::fs::read(&destination).unwrap(), b"last week");

        let (directory, destination, target) = replacing();
        let options = CallOptions::new(None, CancellationToken::new());
        let dropped = tokio::time::timeout(Duration::from_millis(50), put_in_place(&calls, target, &options)).await;
        assert!(dropped.is_err(), "the last step was not held up");
        assert_eq!(names_in(&directory), ["backup.db", "shop.db"]);

        drop(held_up);
        calls.shutdown().await;
        assert_eq!(names_in(&directory), ["backup.db", "shop.db"]);
        assert_eq!(std::fs::read(&destination).unwrap(), b"last week");
    }

    // A flush can slow the removal down. Here it waits for the only blocking thread, which is busy.
    #[test]
    fn a_copy_given_up_during_the_last_step_with_no_grace_left_is_gone_when_the_stop_answers() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let calls = OwnedCalls::new(Duration::from_millis(1));
            let (directory, destination, target) = replacing();
            let options = CallOptions::new(None, CancellationToken::new());
            options.cancel().cancel();
            let (let_go, held_up) = std::sync::mpsc::channel::<()>();
            let busy = tokio::task::spawn_blocking(move || held_up.recv());
            let letting_go = async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                drop(let_go);
            };

            let stopping = async {
                let answer = put_in_place(&calls, target, &options).await;
                (answer, names_in(&directory))
            };
            let ((answer, names), ()) = tokio::join!(stopping, letting_go);

            assert_eq!(answer, Err(DriverError::Cancelled));
            assert_eq!(names, ["backup.db", "shop.db"]);
            assert_eq!(std::fs::read(&destination).unwrap(), b"last week");
            assert!(busy.await.unwrap().is_err());
            calls.shutdown().await;
        });
    }

    #[tokio::test]
    async fn a_copy_with_nothing_in_it_or_that_is_no_database_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        for (bytes, refused) in [(vec![], "SQLite wrote nothing into the copy"), (vec![7; 4096], "")] {
            let path = directory.path().join("copy.db");
            std::fs::write(&path, bytes).unwrap();
            let copied = CopiedFile {
                path: path.clone(),
                options: SqliteConnectOptions::new().filename(&path).read_only(true),
                access: Access::Plain,
            };

            let error = copied.check().await.unwrap_err();

            assert!(error.to_string().contains(refused), "{error:?}");
        }
    }

    // A write a disk holds up holds up the close too. Here it is the open, of a FIFO nothing writes to.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_copy_held_up_past_the_grace_is_gone_when_the_stop_answers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shop.db");
        let made = std::process::Command::new("mkfifo").arg(&path).status().unwrap();
        assert!(made.success());
        let calls = OwnedCalls::new(Duration::from_millis(500));
        let source = BackupSource {
            path: path.clone(),
            options: SqliteConnectOptions::new().filename(&path).read_only(true),
            access: Access::Plain,
            lock_timeout: Duration::from_secs(1),
        };
        let cancel = CancellationToken::new();
        let options = CallOptions::new(None, cancel.clone());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            cancel.cancel();
        });

        let stopped = back_up(&calls, source, &directory.path().join("backup.db"), options).await;

        assert_eq!(stopped, Err(DriverError::Cancelled));
        assert_eq!(names_in(&directory), ["shop.db"]);
        // Lets the open end, and the connection with it.
        drop(std::fs::OpenOptions::new().write(true).open(&path).unwrap());
        calls.shutdown().await;
    }

    // The grace is over before SQLite has let go of the copy, as when the disk holds up a write.
    #[tokio::test]
    async fn a_copy_stopped_with_no_grace_left_is_gone_when_the_stop_answers() {
        // A copy that stays is logged with the system's own error number.
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shop.db");
        let filled = SqliteConnectOptions::new().filename(&path).create_if_missing(true);
        let mut filling = SqlxConnection::connect_with(&filled).await.unwrap();
        for sql in [
            "CREATE TABLE t (body BLOB)",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60000) \
             INSERT INTO t SELECT randomblob(1000) FROM n",
        ] {
            filling.execute(sql).await.unwrap();
        }
        filling.close().await.unwrap();
        let calls = OwnedCalls::new(Duration::from_millis(1));
        let source = BackupSource {
            path: path.clone(),
            options: SqliteConnectOptions::new().filename(&path).read_only(true),
            access: Access::Plain,
            lock_timeout: Duration::from_secs(1),
        };
        let cancel = CancellationToken::new();
        let options = CallOptions::new(None, cancel.clone());
        let written = || {
            std::fs::read_dir(directory.path())
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
                // Windows updates the size the folder lists late, once the copy is closed.
                .filter_map(|entry| std::fs::metadata(entry.path()).ok())
                .any(|copy| copy.len() > 0)
        };
        let stopping = async {
            while !written() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            cancel.cancel();
        };

        let destination = directory.path().join("backup.db");
        let (stopped, ()) = tokio::join!(back_up(&calls, source, &destination, options), stopping);

        assert_eq!(stopped, Err(DriverError::Cancelled));
        assert_eq!(names_in(&directory), ["shop.db"]);
        calls.shutdown().await;
    }

    #[test]
    fn only_a_refused_write_is_about_the_copy() {
        let reported = |extended: i32| {
            DriverError::reported(ServerDiagnostics::new(
                Some(ServerCode::Sqlite {
                    primary: extended & 0xff,
                    extended,
                }),
                "disk I/O error".to_owned(),
            ))
        };
        let write = reported(libsqlite3_sys::SQLITE_IOERR_WRITE);

        assert_eq!(
            refused_write(&reported(libsqlite3_sys::SQLITE_FULL), ErrorKind::Other),
            Some(ErrorKind::StorageFull)
        );
        for kind in [ErrorKind::FileTooLarge, ErrorKind::QuotaExceeded] {
            assert_eq!(refused_write(&write, kind), Some(kind));
        }
        // A number some earlier call left behind says nothing about the write.
        assert_eq!(refused_write(&write, ErrorKind::NotFound), Some(ErrorKind::Other));
        assert_eq!(
            refused_write(&reported(libsqlite3_sys::SQLITE_IOERR_READ), ErrorKind::FileTooLarge),
            None
        );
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
