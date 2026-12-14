use std::fs::{DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::{CredentialError, io_error};

// The missing levels are made 0700 too. The root itself is read without following a link, and must be this account's
// and closed to everyone else, as the SSH runtime folder is (ssh/src/runtime.rs).
pub(super) fn private_root(root: &Path) -> Result<(), CredentialError> {
    let created = DirBuilder::new().recursive(true).mode(0o700).create(root);
    // Something already at the root, a file or a link, fails the checks below rather than as an I/O error.
    let metadata =
        std::fs::symlink_metadata(root).map_err(|error| io_error(root, created.err().as_ref().unwrap_or(&error)))?;
    if !metadata.is_dir() {
        return Err(CredentialError::NotADirectory { path: root.to_owned() });
    }
    if metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(CredentialError::OtherOwner { path: root.to_owned() });
    }
    if metadata.mode() & 0o077 != 0 {
        return Err(CredentialError::OpenToOthers { path: root.to_owned() });
    }
    Ok(())
}

pub(super) fn create_private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

// O_EXCL fails on any existing name, a symbolic link included, and the mode applies as the file is made.
pub(super) fn create_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}
