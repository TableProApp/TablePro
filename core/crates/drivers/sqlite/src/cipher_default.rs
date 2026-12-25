//! The settings SQLCipher gives a file it opens beside the main one.
//!
//! `ATTACH … KEY` and `VACUUM INTO` take them from one default for the
//! whole process, not from the main file. A copy of a version 3 file made
//! under version 4's default could not be opened as either, and a version
//! 3 file could not be attached. So a statement that opens such a file
//! runs with the default it needs, and every other one waits: the default
//! is version 4 whenever nobody holds it.

use std::time::Duration;

use tokio::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::cipher::CipherVersion;

static TURNS: RwLock<()> = RwLock::const_new(());

/// How often a wait for the default looks whether its run was stopped.
const STOP_CHECK: Duration = Duration::from_millis(50);

/// The process's default, held for one statement. Statements that want
/// the newest version change nothing, so they run side by side.
#[derive(Debug)]
pub(crate) enum CipherDefault {
    Newest { _shared: RwLockReadGuard<'static, ()> },
    Older { _alone: RwLockWriteGuard<'static, ()> },
}

impl Drop for CipherDefault {
    fn drop(&mut self) {
        if matches!(self, Self::Older { .. }) {
            set(CipherVersion::V4);
        }
    }
}

impl CipherDefault {
    /// `None` when the run was stopped while another statement held a
    /// default of its own, which a copy of a large file can do for long.
    pub(crate) async fn holding(version: CipherVersion, halt: impl Fn() -> bool) -> Option<Self> {
        loop {
            let turn = async {
                match version {
                    CipherVersion::V4 => Self::Newest {
                        _shared: TURNS.read().await,
                    },
                    older => {
                        let held = Self::Older {
                            _alone: TURNS.write().await,
                        };
                        set(older);
                        held
                    }
                }
            };
            if let Ok(held) = tokio::time::timeout(STOP_CHECK, turn).await {
                return Some(held);
            }
            if halt() {
                return None;
            }
        }
    }
}

/// The pragma sets the process's default whichever connection runs it, so
/// it runs on one of its own that touches no file.
fn set(version: CipherVersion) {
    let Ok(pragma) = std::ffi::CString::new(version.pragma("cipher_default_compatibility")) else {
        return;
    };
    let mut database = std::ptr::null_mut();
    // SAFETY: the name and the pragma are NUL-terminated and outlive the
    // calls, and SQLite sets `database` even when the open fails, to a
    // connection only this function has and closes.
    let code = unsafe {
        let opened = libsqlite3_sys::sqlite3_open(c":memory:".as_ptr(), &mut database);
        let code = match opened {
            libsqlite3_sys::SQLITE_OK => libsqlite3_sys::sqlite3_exec(
                database,
                pragma.as_ptr(),
                None,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ),
            code => code,
        };
        libsqlite3_sys::sqlite3_close(database);
        code
    };
    if code != libsqlite3_sys::SQLITE_OK {
        tracing::warn!(code, ?version, "SQLCipher's default settings could not be changed");
    }
}
