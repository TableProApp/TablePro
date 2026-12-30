//! Replacing what a database holds with a backup, through SQLite's
//! online backup API.
//!
//! The pages are written into the open file in one transaction, under
//! SQLite's own locks and journal. The file is never swapped: a tab or
//! another program that has it open would go on writing to the old one,
//! and SQLite would replay the old journal into the new one. A stop, a
//! failure or a crash leaves the database as it was.

use std::ffi::c_int;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection as SqlxConnection};
use sqlx::{AssertSqlSafe, Connection as _, Executor as _};
use tablepro_core::{
    CallOptions, CallResource, DriverError, FileIdentity, OwnedCalls, StopRequest, WriteAtomicity, WriteLedger,
    WriteReport,
};
use tokio::runtime::Handle;

use crate::backup::{Partial, is_beside, vacuum, vacuum_into};
use crate::cipher::Access;
use crate::connection::{StandaloneUse, open_standalone, stopped_before_running};
use crate::create_file::{beside, file_error, target};
use crate::driver::ENGINE;
use crate::errors::{code_error, map_open_error, primary_of};
use crate::interrupt::{InterruptFlag, SqliteStop};

/// 4 MiB at SQLite's default page size: how much is copied between two
/// looks at the stop.
const PAGES_PER_STEP: c_int = 1024;

/// What `quick_check` puts before a fault in the file itself. The rows
/// it reports about a constraint start otherwise: a database can hold
/// those and work.
const DAMAGE: &str = "*** in database";

/// The backup to read and the database to write it into, both opened
/// with the database's own key.
#[derive(Debug)]
pub(crate) struct Restore {
    pub source: PathBuf,
    pub read: SqliteConnectOptions,
    pub database: PathBuf,
    pub write: SqliteConnectOptions,
    pub access: Access,
    pub lock_timeout: Duration,
}

pub(crate) async fn restore(calls: &OwnedCalls, job: Restore, options: CallOptions) -> Result<(), DriverError> {
    let ledger = Arc::new(WriteLedger::new(WriteAtomicity::Transactional));
    let flag = InterruptFlag::new();
    let stop = Arc::new(SqliteStop::new(flag.clone()));
    let recorded = ledger.clone();
    let restored = calls
        .run_write(
            options,
            RestoreCall::default(),
            stop,
            ledger,
            move |call, request| async move {
                let runtime = Handle::current();
                // The steps block. Given up past the grace, the thread still sees the stop and closes both files.
                let ended = tokio::task::spawn_blocking(move || runtime.block_on(job.run(&flag, &request, &recorded)));
                let result = ended
                    .await
                    .unwrap_or_else(|error| Err(DriverError::Protocol(format!("the restore stopped: {error}"))));
                (call, result.map(|()| WriteReport::default()))
            },
        )
        .await;
    match restored {
        Ok(_) => Ok(()),
        Err(DriverError::RolledBack { source, .. }) => Err(*source),
        Err(error) => Err(error),
    }
}

/// The restore opens and closes its own connections, so the call holds
/// none.
#[derive(Debug, Default)]
struct RestoreCall(Arc<AtomicBool>);

impl CallResource for RestoreCall {
    fn abandon_flag(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }

    fn discard(self) {}
}

impl Restore {
    async fn run(&self, flag: &InterruptFlag, request: &StopRequest, ledger: &WriteLedger) -> Result<(), DriverError> {
        let restored = self.check_and_copy(flag, request, ledger).await;
        match restored {
            Err(error) if flag.stopped(&error) => Err(stopped_before_running(request.reason())),
            restored => restored,
        }
    }

    async fn check_and_copy(
        &self,
        flag: &InterruptFlag,
        request: &StopRequest,
        ledger: &WriteLedger,
    ) -> Result<(), DriverError> {
        let opening = tablepro_core::opening_file().await;
        self.refuse_source()?;
        let mut backup = self.open(&self.read, &self.source, flag).await?;
        drop(opening);
        let restored = async {
            check(&mut backup, &self.source)
                .await
                .map_err(|error| self.unreadable(error))?;
            let mut database = self.open(&self.write, &self.database, flag).await?;
            let restored = self.copy_into(&mut backup, &mut database, flag, request, ledger).await;
            let _ = database.close().await;
            restored
        }
        .await;
        let _ = backup.close().await;
        restored
    }

    async fn copy_into(
        &self,
        backup: &mut SqlxConnection,
        database: &mut SqlxConnection,
        flag: &InterruptFlag,
        request: &StopRequest,
        ledger: &WriteLedger,
    ) -> Result<(), DriverError> {
        // Apple's SQLite holds up to 80 MB of changed pages, which the last step would write without a look at the stop.
        database
            .execute("PRAGMA cache_spill = 1")
            .await
            .map_err(|error| map_open_error(error, &self.database))?;
        let Some(fitting) = self.with_fitting_pages(backup, database, request).await? else {
            return copy_pages(backup, database, request, ledger).await;
        };
        let options = self.read.clone().filename(fitting.path());
        let mut backup = self.open(&options, fitting.path(), flag).await?;
        let restored = copy_pages(&mut backup, database, request, ledger).await;
        let _ = backup.close().await;
        restored
    }

    /// A database in WAL mode takes only pages of the size it has, so a
    /// backup with others is written again with that size.
    async fn with_fitting_pages(
        &self,
        backup: &mut SqlxConnection,
        database: &mut SqlxConnection,
        request: &StopRequest,
    ) -> Result<Option<Partial>, DriverError> {
        let failed = |error| map_open_error(error, &self.database);
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&mut *database)
            .await
            .map_err(failed)?;
        let wanted = page_size(database).await.map_err(failed)?;
        let given = page_size(backup)
            .await
            .map_err(|error| map_open_error(error, &self.source))?;
        if mode != "wal" || given == wanted {
            return Ok(None);
        }
        let (parent, name) = target(&self.database)?;
        let fitting =
            Partial::create(beside(parent, name)).map_err(|error| file_error(error.kind(), &self.database))?;
        backup
            .execute(AssertSqlSafe(format!("PRAGMA page_size = {wanted}")))
            .await
            .map_err(|error| map_open_error(error, &self.source))?;
        let sql = vacuum_into(fitting.path(), &self.database)?;
        vacuum(backup, sql, self.access.version(), &self.database, request).await?;
        Ok(Some(fitting))
    }

    async fn open(
        &self,
        options: &SqliteConnectOptions,
        path: &Path,
        flag: &InterruptFlag,
    ) -> Result<SqlxConnection, DriverError> {
        let opening = open_standalone(
            options.clone(),
            self.access.clone(),
            path.to_path_buf(),
            StandaloneUse::Copy,
        );
        let mut connection = opening.await?;
        match flag.install(&mut connection, self.lock_timeout).await {
            Ok(()) => Ok(connection),
            Err(error) => {
                let _ = connection.close().await;
                Err(error)
            }
        }
    }

    /// Refuse the database itself, what SQLite keeps beside it, and a
    /// file another engine has open, whose locks closing it would drop.
    fn refuse_source(&self) -> Result<(), DriverError> {
        let source = &self.source;
        let resolved = std::fs::canonicalize(source).map_err(|error| file_error(error.kind(), source))?;
        // A FIFO would hold the open until something wrote to it.
        if !resolved.is_file() {
            return Err(DriverError::NotADatabase { path: source.clone() });
        }
        let database = FileIdentity::of(&self.database);
        if (database.is_some() && FileIdentity::of(&resolved) == database)
            || is_beside(&self.database, &resolved)
            || tablepro_core::claimed_by_another(&resolved, ENGINE)
        {
            return Err(DriverError::FileIo {
                path: source.clone(),
                kind: ErrorKind::ResourceBusy,
            });
        }
        Ok(())
    }

    /// The key is the database's own, so a backup it does not open was
    /// made from another database, or is not encrypted.
    fn unreadable(&self, error: DriverError) -> DriverError {
        let path = self.source.clone();
        match error {
            DriverError::NotADatabase { .. } if self.access.version().is_some() => DriverError::FileKeyRefused { path },
            error if primary_of(&error) == Some(libsqlite3_sys::SQLITE_CORRUPT) => DriverError::NotADatabase { path },
            error => error,
        }
    }
}

/// Read the whole backup before any of it reaches the database. The
/// copy takes the pages as they are, so a damaged one would replace a
/// good one.
async fn check(backup: &mut SqlxConnection, path: &Path) -> Result<(), DriverError> {
    let failed = |error| map_open_error(error, path);
    let found: String = sqlx::query_scalar("PRAGMA quick_check(1)")
        .fetch_one(&mut *backup)
        .await
        .map_err(failed)?;
    let pages: i64 = sqlx::query_scalar("PRAGMA page_count")
        .fetch_one(backup)
        .await
        .map_err(failed)?;
    // SQLite takes a file of no bytes for an empty database, which would empty this one.
    match pages > 0 && !found.starts_with(DAMAGE) {
        true => Ok(()),
        false => Err(DriverError::NotADatabase {
            path: path.to_path_buf(),
        }),
    }
}

async fn page_size(connection: &mut SqlxConnection) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("PRAGMA page_size").fetch_one(connection).await
}

/// Write every page of `backup` into `database` as one transaction. It
/// blocks its thread, on the disk and on another connection's lock.
async fn copy_pages(
    backup: &mut SqlxConnection,
    database: &mut SqlxConnection,
    request: &StopRequest,
    ledger: &WriteLedger,
) -> Result<(), DriverError> {
    // One read of the backup throughout: without it, a program writing to it would start the copy over each time.
    backup
        .execute("BEGIN; SELECT count(*) FROM sqlite_schema")
        .await
        .map_err(crate::errors::map_error)?;
    let mut from = backup.lock_handle().await.map_err(crate::errors::map_error)?;
    let mut into = database.lock_handle().await.map_err(crate::errors::map_error)?;
    let (from, into) = (from.as_raw_handle().as_ptr(), into.as_raw_handle().as_ptr());
    // SAFETY: both handles stay locked to the end of this function, so both connections are open and nothing else
    // calls SQLite on them before `sqlite3_backup_finish`. The names are C strings.
    let copy = unsafe { libsqlite3_sys::sqlite3_backup_init(into, c"main".as_ptr(), from, c"main".as_ptr()) };
    if copy.is_null() {
        // SAFETY: `into` is open, as above.
        return Err(code_error(unsafe { libsqlite3_sys::sqlite3_extended_errcode(into) }));
    }
    // A step of no pages takes the lock and counts them, so the wait for the lock comes before the step that commits.
    let mut pages = 0;
    let ended = loop {
        if request.is_requested() {
            break None;
        }
        // SAFETY: `copy` is live until `sqlite3_backup_finish`, and only this thread uses it.
        if pages > 0 && unsafe { libsqlite3_sys::sqlite3_backup_remaining(copy) } <= pages {
            ledger.commit_sending(None);
        }
        // SAFETY: as above.
        match unsafe { libsqlite3_sys::sqlite3_backup_step(copy, pages) } {
            libsqlite3_sys::SQLITE_OK => pages = PAGES_PER_STEP,
            code => break Some(code),
        }
    };
    // SAFETY: as above, and `copy` is not used after this. It rolls back a copy that is not whole.
    let finished = unsafe { libsqlite3_sys::sqlite3_backup_finish(copy) };
    match (ended, finished) {
        (None, _) => Err(stopped_before_running(request.reason())),
        (Some(libsqlite3_sys::SQLITE_DONE), libsqlite3_sys::SQLITE_OK) => Ok(()),
        // SQLite doesn't promise that a lock which ended a step is what the finish returns.
        (Some(step), libsqlite3_sys::SQLITE_OK) => Err(code_error(step)),
        (Some(_), code) => Err(code_error(code)),
    }
}
