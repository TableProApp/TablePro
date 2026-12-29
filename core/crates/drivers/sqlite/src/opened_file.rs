//! Finding out how a file is read, and opening it so.

use std::path::{Path, PathBuf};

use secrecy::ExposeSecret as _;
use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use tablepro_core::{BusyReason, DriverError, FileKey, LivenessPolicy, WorkspaceSettings};

use crate::cipher::{self, Access, CipherVersion};
use crate::driver::{ENGINE, WORKSPACE_POOL_MAX_SIZE};
use crate::errors::{map_error, map_open_error};
use crate::open::connect_options;
use tablepro_sqlite_dialect::{SqliteVersion, check_runtime_version};

/// SQLCipher's smallest page, and so what the size of any file it wrote
/// is a multiple of.
pub(crate) const SMALLEST_PAGE: u64 = 1024;

/// The workspace's pool on a file it has read.
#[derive(Debug)]
pub(crate) struct OpenedFile {
    pub pool: SqlitePool,
    pub access: Access,
    pub library: SqliteVersion,
    /// A key was given for a file that turned out not to be encrypted.
    pub key_not_used: bool,
}

#[derive(Debug)]
pub(crate) struct FileOpener {
    pub path: PathBuf,
    pub settings: WorkspaceSettings,
    pub liveness: LivenessPolicy,
}

impl FileOpener {
    /// Open the file as a plain database, and as an encrypted one when it
    /// is not that. The store a key is kept in is read only for a file
    /// that needs one.
    pub(crate) async fn open(&self, key: Option<&FileKey>) -> Result<OpenedFile, DriverError> {
        match self.attempt(Access::Plain).await {
            Ok(plain) => self.plain_or_new(plain, key).await,
            Err(DriverError::NotADatabase { .. }) if cipher::SUPPORTED && self.may_be_encrypted() => {
                self.with_key(key).await
            }
            Err(error) => Err(error),
        }
    }

    /// A file with no page yet takes the key it is given.
    async fn plain_or_new(&self, plain: OpenedFile, key: Option<&FileKey>) -> Result<OpenedFile, DriverError> {
        let Some(key) = key.filter(|_| cipher::SUPPORTED) else {
            return Ok(plain);
        };
        let pages: i64 = match sqlx::query_scalar("PRAGMA page_count").fetch_one(&plain.pool).await {
            Ok(pages) => pages,
            Err(error) => {
                plain.pool.close().await;
                return Err(map_error(error));
            }
        };
        if pages > 0 {
            return Ok(OpenedFile {
                key_not_used: key.as_given().is_some_and(|key| !key.expose_secret().is_empty()),
                ..plain
            });
        }
        let Some(key) = key.read().await else {
            return Ok(plain);
        };
        plain.pool.close().await;
        self.attempt(Access::Encrypted {
            key,
            version: CipherVersion::V4,
        })
        .await
    }

    async fn with_key(&self, key: Option<&FileKey>) -> Result<OpenedFile, DriverError> {
        let read = match key {
            Some(key) => key.read().await,
            None => None,
        };
        let Some(key) = read else {
            return Err(DriverError::FileKeyRequired {
                path: self.path.clone(),
            });
        };
        for version in CipherVersion::NEWEST_FIRST {
            let access = Access::Encrypted {
                key: key.clone(),
                version,
            };
            match self.attempt(access).await {
                Err(DriverError::NotADatabase { .. }) => {}
                answered => return answered,
            }
        }
        Err(DriverError::FileKeyRefused {
            path: self.path.clone(),
        })
    }

    /// Whether the size is one an encrypted file can have. The content
    /// cannot say: opening the file again to look would drop the locks
    /// this process holds on it.
    fn may_be_encrypted(&self) -> bool {
        std::fs::metadata(&self.path).is_ok_and(|file| file.len() > 0 && file.len() % SMALLEST_PAGE == 0)
    }

    async fn attempt(&self, access: Access) -> Result<OpenedFile, DriverError> {
        // Until the pool holds a descriptor on the file, a header read
        // elsewhere in the process could close one and drop its locks.
        let opening = tablepro_core::opening_file().await;
        // SQLite would close a DuckDB file again on finding no database in
        // it, which drops the locks DuckDB holds on it.
        if tablepro_core::claimed_by_another(&self.path, ENGINE) {
            return Err(DriverError::Busy(BusyReason::FileLocked));
        }
        let options = connect_options(&self.path, self.settings.read_only, self.settings.lock_timeout);
        let unlocking = access.clone();
        let pool = SqlitePoolOptions::new()
            .max_connections(u32::try_from(WORKSPACE_POOL_MAX_SIZE).unwrap_or(1))
            .acquire_timeout(self.liveness.pool_wait)
            .after_connect(move |connection, _| {
                let access = unlocking.clone();
                Box::pin(async move {
                    let set_up = async {
                        access.unlock(connection).await?;
                        crate::statement_limit::install(connection).await?;
                        crate::attach_guard::install(connection).await
                    };
                    set_up.await.map_err(|error| sqlx::Error::Protocol(error.to_string()))
                })
            })
            .connect_with(options)
            .await
            .map_err(|error| map_open_error(error, &self.path))?;
        drop(opening);

        match check_file(&pool, &self.path).await {
            Ok(library) => Ok(OpenedFile {
                pool,
                access,
                library,
                key_not_used: false,
            }),
            Err(error) => {
                pool.close().await;
                Err(error)
            }
        }
    }
}

/// Read the file once, so a file that is not a database fails the
/// connect rather than the first browse, and refuse a library older
/// than the catalogue queries need.
///
/// Every statement here is part of the open, because which one reads
/// the file first depends on the library: SQLite 3.51 reads the schema
/// to compile `sqlite_version()`, 3.46 only for `sqlite_schema`.
async fn check_file(pool: &SqlitePool, path: &Path) -> Result<SqliteVersion, DriverError> {
    let version: String = sqlx::query_scalar("SELECT sqlite_version()")
        .fetch_one(pool)
        .await
        .map_err(|error| map_open_error(error, path))?;
    let version = SqliteVersion::parse(&version)
        .ok_or_else(|| DriverError::Protocol(format!("SQLite reported version {version:?}")))?;
    check_runtime_version(&version)?;
    sqlx::query("SELECT count(*) FROM sqlite_schema")
        .execute(pool)
        .await
        .map_err(|error| map_open_error(error, path))?;
    Ok(version)
}
