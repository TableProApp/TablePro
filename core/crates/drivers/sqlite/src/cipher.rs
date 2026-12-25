//! Encrypted files, as SQLCipher writes them.
//!
//! Setting a key never fails: a wrong key, a key for a plain file and an
//! encrypted file without one are all "not a database" at the first
//! read. So a file is opened without a key first, and then with the key
//! under each version's settings, newest first, until one can read it.

use secrecy::SecretString;
use sqlx::Executor as _;
use sqlx::sqlite::SqliteConnection as SqlxConnection;
use tablepro_core::DriverError;

use crate::errors::map_error;

/// Whether the SQLite this driver is linked with reads encrypted files.
/// The one Apple ships does not.
pub(crate) const SUPPORTED: bool = cfg!(any(not(target_vendor = "apple"), feature = "sqlcipher"));

/// The SQLCipher major version whose defaults a file was written with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CipherVersion {
    V1,
    V2,
    V3,
    V4,
}

impl CipherVersion {
    pub(crate) const NEWEST_FIRST: [Self; 4] = [Self::V4, Self::V3, Self::V2, Self::V1];

    /// The statement that sets the pragma `name` to this version.
    pub(crate) fn pragma(self, name: &str) -> String {
        let number = match self {
            Self::V1 => 1,
            Self::V2 => 2,
            Self::V3 => 3,
            Self::V4 => 4,
        };
        format!("PRAGMA {name} = {number}")
    }
}

/// How every connection to the file reads it, once the first one has
/// found out.
#[derive(Debug, Clone)]
pub(crate) enum Access {
    Plain,
    Encrypted { key: SecretString, version: CipherVersion },
}

impl Access {
    pub(crate) fn version(&self) -> Option<CipherVersion> {
        match self {
            Self::Plain => None,
            Self::Encrypted { version, .. } => Some(*version),
        }
    }

    /// Set a new connection up before it reads the file.
    pub(crate) async fn unlock(&self, connection: &mut SqlxConnection) -> Result<(), DriverError> {
        match self {
            // SQLCipher keeps temporary tables and sorts in memory, so
            // that nothing it decrypts reaches the disk. A file that is
            // not encrypted has nothing to hide, and a sort of a large
            // one would not fit.
            Self::Plain if SUPPORTED => run(connection, "PRAGMA temp_store = FILE").await,
            Self::Plain => Ok(()),
            Self::Encrypted { key, version } => {
                set_key(connection, key).await?;
                // Keeps the passphrase beside the derived key, for a file
                // attached or copied from this one with settings of its
                // own.
                run(connection, "PRAGMA cipher_store_pass = 1").await?;
                run(connection, version.pragma("cipher_compatibility")).await
            }
        }
    }
}

async fn run(connection: &mut SqlxConnection, sql: impl Into<String>) -> Result<(), DriverError> {
    connection
        .execute(sqlx::AssertSqlSafe(sql.into()))
        .await
        .map(|_| ())
        .map_err(map_error)
}

/// A call rather than `PRAGMA key`, so the key is in no statement: not in
/// one a trace could show, and not in one a quote in the key could end.
#[cfg(any(not(target_vendor = "apple"), feature = "sqlcipher"))]
async fn set_key(connection: &mut SqlxConnection, key: &SecretString) -> Result<(), DriverError> {
    use secrecy::ExposeSecret as _;

    let key = key.expose_secret().as_bytes();
    let length = std::ffi::c_int::try_from(key.len())
        .map_err(|_| DriverError::Protocol("the encryption key is too long for SQLCipher".to_owned()))?;
    let mut handle = connection.lock_handle().await.map_err(map_error)?;
    let raw = handle.as_raw_handle().as_ptr();
    // SAFETY: `raw` comes from the locked handle, so the connection is
    // open and nothing runs on it meanwhile. SQLCipher copies `length`
    // bytes of the key before it returns.
    let code = unsafe { sqlcipher_sys::sqlite3_key_v2(raw, c"main".as_ptr(), key.as_ptr().cast(), length) };
    match code {
        libsqlite3_sys::SQLITE_OK => Ok(()),
        code => Err(DriverError::Protocol(format!(
            "SQLCipher refused to take a key with code {code}"
        ))),
    }
}

#[cfg(not(any(not(target_vendor = "apple"), feature = "sqlcipher")))]
async fn set_key(_connection: &mut SqlxConnection, _key: &SecretString) -> Result<(), DriverError> {
    Err(DriverError::Protocol("this SQLite reads no encrypted files".to_owned()))
}
