// The folder a client's credential files live in while it runs: a root only this account can open, one folder per
// session whose `lock` is held for the folder's life, and a sweep for the folders a stopped app left behind.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use thiserror::Error;
use uuid::Uuid;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

const LOCK: &str = "lock";
const ID_BYTES: usize = 8;
const MAX_NAME: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CredentialError {
    #[error("{} is not an absolute path", .path.display())]
    NotAbsolute { path: PathBuf },

    #[error("{} is not a directory", .path.display())]
    NotADirectory { path: PathBuf },

    #[error("{} belongs to another account", .path.display())]
    OtherOwner { path: PathBuf },

    #[error("{} is open to other accounts", .path.display())]
    OpenToOthers { path: PathBuf },

    #[error("{name:?} is not a credential file name")]
    InvalidName { name: String },

    #[error("{} failed: {kind}", .path.display())]
    Io { path: PathBuf, kind: io::ErrorKind },
}

impl CredentialError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotAbsolute { .. } => "credential.not_absolute",
            Self::NotADirectory { .. } => "credential.not_a_directory",
            Self::OtherOwner { .. } => "credential.other_owner",
            Self::OpenToOthers { .. } => "credential.open_to_others",
            Self::InvalidName { .. } => "credential.invalid_name",
            Self::Io { .. } => "credential.io",
        }
    }
}

#[derive(Debug)]
pub struct CredentialRoot {
    path: PathBuf,
}

impl CredentialRoot {
    pub fn acquire(root: &Path) -> Result<Self, CredentialError> {
        if !root.is_absolute() {
            return Err(CredentialError::NotAbsolute { path: root.to_owned() });
        }
        platform::private_root(root)?;
        Ok(Self { path: root.to_owned() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn session_dir(&self) -> Result<SessionDir, CredentialError> {
        let path = loop {
            let id: String = Uuid::new_v4().as_bytes()[..ID_BYTES]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let path = self.path.join(id);
            match platform::create_private_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(io_error(&path, &error)),
            }
        };
        // Built before the lock, so a failure from here on removes the folder.
        let mut session = SessionDir { path, lock: None };
        let lock_path = session.path.join(LOCK);
        let lock = platform::create_private_file(&lock_path).map_err(|error| io_error(&lock_path, &error))?;
        lock.try_lock()
            .map_err(|error| io_error(&lock_path, &io::Error::from(error)))?;
        session.lock = Some(lock);
        Ok(session)
    }
}

#[derive(Debug)]
pub struct SessionDir {
    path: PathBuf,
    lock: Option<File>,
}

impl SessionDir {
    pub fn path(&self) -> &Path {
        &self.path
    }

    // Created new with owner-only access from the first byte, so no other account ever reads it and an existing file or
    // a link planted at the name is never written through.
    pub fn write(&self, name: &str, contents: &[u8]) -> Result<PathBuf, CredentialError> {
        check_name(name)?;
        let path = self.path.join(name);
        let mut file = platform::create_private_file(&path).map_err(|error| io_error(&path, &error))?;
        if let Err(error) = file.write_all(contents) {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(io_error(&path, &error));
        }
        Ok(path)
    }
}

impl Drop for SessionDir {
    fn drop(&mut self) {
        // Windows keeps a folder that still holds an open file.
        drop(self.lock.take());
        match std::fs::remove_dir_all(&self.path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(%error, dir = %self.path.display(), "could not remove a credential folder");
            }
        }
    }
}

// A folder's lock is free once the app that held it stopped. One younger than `min_age` may be one whose lock is not
// taken yet.
pub fn sweep_stale(root: &Path, min_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| is_stale(&entry.path(), min_age))
        .filter(|entry| match std::fs::remove_dir_all(entry.path()) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, dir = %entry.path().display(), "could not remove a stale credential folder");
                false
            }
        })
        .count()
}

fn is_stale(dir: &Path, min_age: Duration) -> bool {
    let Ok(lock) = OpenOptions::new().read(true).write(true).open(dir.join(LOCK)) else {
        return false;
    };
    let age = lock
        .metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok());
    if age.is_none_or(|age| age < min_age) {
        return false;
    }
    match lock.try_lock() {
        Ok(()) => true,
        Err(TryLockError::WouldBlock) => false,
        Err(TryLockError::Error(error)) => {
            tracing::debug!(%error, dir = %dir.display(), "could not lock a credential folder");
            false
        }
    }
}

// Plain names only: no separator, no `..`, nothing hidden, the lock's own name taken, and none Windows opens as a
// device whatever folder it is in.
fn check_name(name: &str) -> Result<(), CredentialError> {
    let stem = name.split('.').next().unwrap_or(name);
    let device = matches!(stem.to_ascii_uppercase().as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && stem
                .get(..3)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
            && stem.ends_with(|character: char| character.is_ascii_digit()));
    let plain = !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    match plain && !device && !name.eq_ignore_ascii_case(LOCK) {
        true => Ok(()),
        false => Err(CredentialError::InvalidName { name: name.to_owned() }),
    }
}

fn io_error(path: &Path, error: &io::Error) -> CredentialError {
    tracing::debug!(%error, path = %path.display(), "a credential folder step failed");
    CredentialError::Io {
        path: path.to_owned(),
        kind: error.kind(),
    }
}

#[cfg(test)]
mod tests;
