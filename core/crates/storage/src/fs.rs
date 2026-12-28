use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::error::StorageError;

// Windows keeps a profile's folders to their user through their ACLs,
// which every file and folder made in them inherits.
#[cfg(unix)]
const PRIVATE_DIR: u32 = 0o700;
#[cfg(unix)]
const PRIVATE_FILE: u32 = 0o600;

fn private_dir_builder() -> DirBuilder {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(PRIVATE_DIR);
    builder
}

fn private_file_options() -> OpenOptions {
    #[cfg(unix)]
    {
        let mut options = OpenOptions::new();
        options.mode(PRIVATE_FILE);
        options
    }
    #[cfg(windows)]
    OpenOptions::new()
}

/// Create the directory and everything above it, then force 0700 on the
/// leaf. `DirBuilder::mode` only applies to directories this call
/// creates, so an existing world-readable directory still needs fixing.
///
/// This sets the mode to exactly 0700, which also restores owner write on
/// a directory that lost it. These are the app's own directories, and it
/// has to be able to write to them.
pub fn ensure_private_dir(path: &Path) -> Result<(), StorageError> {
    private_dir_builder().create(path).map_err(|source| StorageError::Io {
        path: path.to_owned(),
        source,
    })?;
    #[cfg(unix)]
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(PRIVATE_DIR)).map_err(|source| {
        StorageError::Permissions {
            path: path.to_owned(),
            source,
        }
    })?;
    Ok(())
}

#[cfg(windows)]
const ERROR_ACCESS_DENIED: i32 = 5;
#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;
#[cfg(windows)]
const RENAME_RETRY_DELAYS_MS: [u64; 5] = [10, 20, 40, 80, 160];

#[cfg(windows)]
fn is_non_retryable_target(to: &Path) -> bool {
    std::fs::symlink_metadata(to)
        .map(|metadata| metadata.is_dir() || metadata.permissions().readonly())
        .unwrap_or(false)
}

// Antivirus and indexers on Windows briefly hold target files without delete sharing.
// Short-circuit directory and read-only targets so real failures return immediately.
#[cfg(windows)]
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) => {
                let retryable = matches!(
                    error.raw_os_error(),
                    Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                );
                let Some(&delay_ms) = RENAME_RETRY_DELAYS_MS.get(attempt) else {
                    return Err(error);
                };
                if !retryable || is_non_retryable_target(to) {
                    return Err(error);
                }
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                attempt += 1;
            }
        }
    }
}

#[cfg(windows)]
fn write_temp_and_rename(directory: &Path, name: &str, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // tempfile sets FILE_ATTRIBUTE_TEMPORARY, which stays on the replaced file after rename.
    let temp_path = directory.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut temporary = OpenOptions::new().write(true).create_new(true).open(&temp_path)?;
    let write_result = temporary.write_all(bytes).and_then(|()| temporary.sync_all());
    drop(temporary);
    let result = write_result.and_then(|()| rename_with_retry(&temp_path, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    result
}

/// Write bytes so a reader sees either the old file or the new one, and
/// so the new one survives a power cut: a 0600 temporary file beside it,
/// synced, renamed over it, and the directory synced so the rename lasts
/// too. The rename replaces a symbolic link rather than its target, and
/// leaves a hard link's other names on the old file.
pub fn write_private_blocking(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    let write_error = |source| StorageError::Write {
        path: path.to_owned(),
        source,
    };
    let directory = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    #[cfg(unix)]
    {
        let mut temporary = tempfile::Builder::new()
            .prefix(&format!(".{name}."))
            .suffix(".tmp")
            .tempfile_in(directory)
            .map_err(write_error)?;
        temporary.write_all(bytes).map_err(write_error)?;
        temporary.as_file().sync_all().map_err(write_error)?;
        temporary.persist(path).map_err(|error| write_error(error.error))?;
    }
    #[cfg(windows)]
    write_temp_and_rename(directory, &name, path, bytes).map_err(write_error)?;
    tablepro_core::sync_directory(directory).map_err(write_error)
}

/// Create an empty 0600 file when it is absent, so a library that opens
/// it later (SQLite and its WAL and SHM siblings) inherits the mode
/// instead of picking one from the umask.
pub fn create_private_file_if_missing(path: &Path) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    match private_file_options().write(true).create_new(true).open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(source) => Err(StorageError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Add bytes to the end of a file, creating it 0600 under a 0700
/// directory when it is absent. Unlike `write_private_blocking` it never
/// replaces what is there, so a second write in the same moment adds to
/// the first.
pub fn append_private_blocking(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    let io_error = |source| StorageError::Io {
        path: path.to_owned(),
        source,
    };
    let mut file: File = private_file_options()
        .append(true)
        .create(true)
        .open(path)
        .map_err(io_error)?;
    file.write_all(bytes).map_err(io_error)?;
    file.sync_all().map_err(io_error)
}

// A lock file the file system refuses (NFS without lockd, SMB) only warns: the caller's re-read still guards it.
pub(crate) fn lock_beside_blocking(path: &Path) -> Option<File> {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let lock = PathBuf::from(name);
    let opened = path
        .parent()
        .map_or(Ok(()), ensure_private_dir)
        .map_err(|error| error.to_string())
        .and_then(|()| {
            private_file_options()
                .write(true)
                .create(true)
                .truncate(false)
                .open(&lock)
                .map_err(|error| error.to_string())
        });
    let file = match opened {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(path = %lock.display(), %error, "no lock file; writing after a re-read alone");
            return None;
        }
    };
    if let Err(error) = file.lock() {
        tracing::warn!(path = %lock.display(), %error, "the lock was refused; writing after a re-read alone");
        return None;
    }
    Some(file)
}

/// Rename a file out of the way, returning the name it now has.
///
/// The caller shows that name, so the user can find the file again. The
/// suffix counter handles two resets in the same second.
pub fn move_aside_blocking(path: &Path, now: std::time::SystemTime) -> Result<std::path::PathBuf, StorageError> {
    let seconds = now
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    let parent = path.parent().unwrap_or(Path::new("."));

    for attempt in 0..MAX_MOVE_ASIDE_ATTEMPTS {
        let candidate = if attempt == 0 {
            parent.join(format!("{name}{MOVED_ASIDE}{seconds}"))
        } else {
            parent.join(format!("{name}{MOVED_ASIDE}{seconds}-{attempt}"))
        };
        match std::fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                std::fs::rename(path, &candidate).map_err(|source| StorageError::Io {
                    path: path.to_owned(),
                    source,
                })?;
                return Ok(candidate);
            }
            Ok(_) => continue,
            Err(source) => {
                return Err(StorageError::Io {
                    path: candidate,
                    source,
                });
            }
        }
    }
    Err(StorageError::Io {
        path: path.to_owned(),
        source: std::io::Error::new(ErrorKind::AlreadyExists, "no free name to move the file aside"),
    })
}

const MAX_MOVE_ASIDE_ATTEMPTS: u32 = 1_000;

/// What `move_aside_blocking` puts between the old name and the time.
const MOVED_ASIDE: &str = ".corrupt-";

/// Whether a copy of `path` that `move_aside_blocking` moved aside is
/// still beside it.
pub fn moved_aside_exists_blocking(path: &Path) -> Result<bool, StorageError> {
    let Some(name) = path.file_name() else {
        return Ok(false);
    };
    let prefix = format!("{}{MOVED_ASIDE}", name.to_string_lossy());
    let parent = path.parent().unwrap_or(Path::new("."));
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(source) => {
            return Err(StorageError::Io {
                path: parent.to_owned(),
                source,
            });
        }
    };
    for entry in entries {
        let entry = entry.map_err(|source| StorageError::Io {
            path: parent.to_owned(),
            source,
        })?;
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Delete every copy of `path` that `move_aside_blocking` moved aside,
/// for a file whose owner is gone. Returns how many there were.
pub fn remove_moved_aside_blocking(path: &Path) -> Result<usize, StorageError> {
    let Some(name) = path.file_name() else {
        return Ok(0);
    };
    let prefix = format!("{}{MOVED_ASIDE}", name.to_string_lossy());
    let parent = path.parent().unwrap_or(Path::new("."));
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        Err(source) => {
            return Err(StorageError::Io {
                path: parent.to_owned(),
                source,
            });
        }
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry.map_err(|source| StorageError::Io {
            path: parent.to_owned(),
            source,
        })?;
        if !entry.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let copy = entry.path();
        match std::fs::remove_file(&copy) {
            Ok(()) => removed += 1,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(source) => return Err(StorageError::Io { path: copy, source }),
        }
    }
    Ok(removed)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::fs::Permissions;

    use super::*;

    fn mode_of(path: &Path) -> u32 {
        std::fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    #[test]
    fn ensure_private_dir_sets_0700_on_existing_0755_dir() {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join("nested").join("leaf");
        std::fs::create_dir_all(&dir).expect("create");
        std::fs::set_permissions(&dir, Permissions::from_mode(0o755)).expect("chmod");

        ensure_private_dir(&dir).expect("ensure");

        assert_eq!(mode_of(&dir), 0o700);
    }

    #[test]
    fn write_private_creates_0600() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("sub").join("secret.json");

        write_private_blocking(&file, b"{}").expect("write");

        assert_eq!(mode_of(&file), 0o600);
        assert_eq!(mode_of(file.parent().expect("parent")), 0o700);
        assert_eq!(std::fs::read(&file).expect("read"), b"{}");
    }

    #[test]
    fn rewrite_of_0644_file_is_0600() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("loose.json");
        std::fs::write(&file, b"old").expect("seed");
        std::fs::set_permissions(&file, Permissions::from_mode(0o644)).expect("chmod");

        write_private_blocking(&file, b"new").expect("write");

        assert_eq!(mode_of(&file), 0o600);
        assert_eq!(std::fs::read(&file).expect("read"), b"new");
    }

    #[test]
    fn write_under_a_file_parent_is_an_io_error() {
        let root = tempfile::tempdir().expect("tempdir");
        let not_a_dir = root.path().join("regular-file");
        std::fs::write(&not_a_dir, b"x").expect("seed");

        let result = write_private_blocking(&not_a_dir.join("child.json"), b"payload");

        assert!(matches!(result, Err(StorageError::Io { .. })), "{result:?}");
    }

    #[test]
    fn a_tightened_dir_stays_writable() {
        // ensure_private_dir sets exactly 0700, so a directory that lost
        // owner write gets it back rather than failing every later write.
        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join("locked");
        std::fs::create_dir(&dir).expect("create");
        std::fs::set_permissions(&dir, Permissions::from_mode(0o500)).expect("chmod");
        let file = dir.join("data.json");

        write_private_blocking(&file, b"replacement").expect("write");

        assert_eq!(mode_of(&dir), 0o700);
        assert_eq!(std::fs::read(&file).expect("read"), b"replacement");
    }

    #[test]
    fn a_rewrite_replaces_the_contents_whole() {
        // A temporary file renamed over the old one, so a reader sees the
        // old bytes or the new ones, never a mix.
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("data.json");
        write_private_blocking(&file, b"a-much-longer-original-payload").expect("seed");

        write_private_blocking(&file, b"short").expect("rewrite");

        assert_eq!(std::fs::read(&file).expect("read"), b"short");
    }

    #[test]
    fn a_write_leaves_no_temporary_file_and_replaces_a_link_not_its_target() {
        let root = tempfile::tempdir().expect("tempdir");
        let target = root.path().join("target.json");
        std::fs::write(&target, b"target").expect("seed");
        let link = root.path().join("link.json");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        let hard = root.path().join("hard.json");
        std::fs::hard_link(&target, &hard).expect("hard link");

        write_private_blocking(&link, b"through the link").expect("write");
        write_private_blocking(&hard, b"through the hard link").expect("write");

        assert!(!std::fs::symlink_metadata(&link).expect("metadata").is_symlink());
        assert_eq!(std::fs::read(&link).expect("read"), b"through the link");
        assert_eq!(std::fs::read(&hard).expect("read"), b"through the hard link");
        assert_eq!(std::fs::read(&target).expect("read"), b"target");
        let mut names: Vec<_> = std::fs::read_dir(root.path())
            .expect("list")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["hard.json", "link.json", "target.json"]);
    }

    #[test]
    fn a_failed_rename_keeps_what_was_there_and_leaves_no_temporary_file() {
        let root = tempfile::tempdir().expect("tempdir");
        let occupied = root.path().join("data.json");
        std::fs::create_dir(&occupied).expect("create");
        std::fs::write(occupied.join("kept"), b"kept").expect("seed");

        let result = write_private_blocking(&occupied, b"new");

        assert!(matches!(result, Err(StorageError::Write { .. })), "{result:?}");
        assert_eq!(std::fs::read(occupied.join("kept")).expect("read"), b"kept");
        let names: Vec<_> = std::fs::read_dir(root.path())
            .expect("list")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["data.json"]);
    }

    #[test]
    fn move_aside_picks_suffix_on_collision() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("connections.json");
        let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);

        std::fs::write(&file, b"first").expect("seed");
        let first = move_aside_blocking(&file, now).expect("first move");
        std::fs::write(&file, b"second").expect("reseed");
        let second = move_aside_blocking(&file, now).expect("second move");

        assert_eq!(first.file_name().expect("name"), "connections.json.corrupt-1700000000");
        assert_eq!(
            second.file_name().expect("name"),
            "connections.json.corrupt-1700000000-1"
        );
        assert_eq!(std::fs::read(&first).expect("read"), b"first");
        assert_eq!(std::fs::read(&second).expect("read"), b"second");
        assert!(!file.exists(), "the original was left behind");
    }

    #[test]
    fn moved_aside_exists_only_for_that_file() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("a.json");
        let other = root.path().join("a.json2");
        std::fs::write(&file, b"a").expect("seed");
        std::fs::write(&other, b"b").expect("seed");
        assert!(!moved_aside_exists_blocking(&file).expect("list"));

        move_aside_blocking(&other, std::time::SystemTime::now()).expect("move");
        assert!(!moved_aside_exists_blocking(&file).expect("list"));
        move_aside_blocking(&file, std::time::SystemTime::now()).expect("move");

        assert!(moved_aside_exists_blocking(&file).expect("list"));
        assert!(!moved_aside_exists_blocking(&root.path().join("missing").join("a.json")).expect("no directory"));
    }

    #[test]
    fn remove_moved_aside_takes_only_that_files_copies() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("a.json");
        let other = root.path().join("a.json2");
        for path in [&file, &other] {
            std::fs::write(path, b"x").expect("seed");
            move_aside_blocking(path, std::time::SystemTime::now()).expect("move");
        }
        std::fs::write(&file, b"current").expect("seed");

        assert_eq!(remove_moved_aside_blocking(&file).expect("remove"), 1);

        assert!(!moved_aside_exists_blocking(&file).expect("list"));
        assert!(
            moved_aside_exists_blocking(&other).expect("list"),
            "another file's copy went"
        );
        assert_eq!(std::fs::read(&file).expect("read"), b"current");
        assert_eq!(
            remove_moved_aside_blocking(&root.path().join("missing").join("a.json")).expect("no directory"),
            0
        );
    }

    #[test]
    fn append_private_creates_0600_under_0700_and_adds_to_the_end() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("crashes").join("crash.txt");

        append_private_blocking(&file, b"first\n").expect("append");
        append_private_blocking(&file, b"second\n").expect("append");

        assert_eq!(mode_of(&file), 0o600);
        assert_eq!(mode_of(file.parent().expect("parent")), 0o700);
        assert_eq!(std::fs::read(&file).expect("read"), b"first\nsecond\n");
    }

    #[test]
    fn a_held_lock_makes_a_second_holder_wait_until_it_is_dropped() {
        let root = tempfile::tempdir().expect("tempdir");
        let list = root.path().join("config").join("list.json");
        let held = lock_beside_blocking(&list).expect("lock");
        let (taken, waited) = std::sync::mpsc::channel();

        let second = {
            let list = list.clone();
            std::thread::spawn(move || {
                let lock = lock_beside_blocking(&list).expect("second lock");
                taken.send(()).expect("send");
                drop(lock);
            })
        };

        assert!(
            waited.recv_timeout(std::time::Duration::from_millis(200)).is_err(),
            "a second holder took the lock while it was held"
        );
        drop(held);
        waited
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the lock once it was dropped");
        second.join().expect("join");
        assert_eq!(mode_of(&root.path().join("config").join("list.json.lock")), 0o600);
    }

    #[test]
    fn a_lock_file_that_cannot_be_opened_is_no_lock_rather_than_an_error() {
        let root = tempfile::tempdir().expect("tempdir");
        let list = root.path().join("list.json");
        std::fs::create_dir(root.path().join("list.json.lock")).expect("a directory in its place");

        assert!(lock_beside_blocking(&list).is_none());
    }

    #[test]
    fn create_private_file_if_missing_keeps_existing_contents() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("db").join("history.db");

        create_private_file_if_missing(&file).expect("create");
        std::fs::write(&file, b"payload").expect("fill");
        create_private_file_if_missing(&file).expect("second call");

        assert_eq!(std::fs::read(&file).expect("read"), b"payload");
        assert_eq!(mode_of(&file), 0o600);
    }
}

#[cfg(test)]
#[cfg(windows)]
mod tests {
    use std::io::Read;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::time::{Duration, Instant};

    use super::*;

    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const FILE_SHARE_DELETE: u32 = 4;
    const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;

    fn dir_names(dir: &Path) -> Vec<std::ffi::OsString> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .expect("list")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn replaces_file_held_open_with_delete_sharing() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("data.json");
        std::fs::write(&file, b"old").expect("seed");
        let mut holder = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(&file)
            .expect("open holder");

        write_private_blocking(&file, b"new").expect("replace");

        let mut held_bytes = Vec::new();
        holder.read_to_end(&mut held_bytes).expect("read holder");
        assert_eq!(held_bytes, b"old");
        assert_eq!(std::fs::read(&file).expect("read new"), b"new");
        assert_eq!(dir_names(root.path()), ["data.json"]);
    }

    #[test]
    fn replaces_file_after_transient_share_read_lock_releases() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("data.json");
        std::fs::write(&file, b"old").expect("seed");
        let holder = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&file)
            .expect("open holder");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            drop(holder);
        });

        write_private_blocking(&file, b"new").expect("replace after release");
        release.join().expect("join");

        assert_eq!(std::fs::read(&file).expect("read"), b"new");
        assert_eq!(dir_names(root.path()), ["data.json"]);
    }

    #[test]
    fn fails_cleanly_when_share_read_lock_outlasts_retries() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("data.json");
        std::fs::write(&file, b"old").expect("seed");
        let _holder = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&file)
            .expect("open holder");

        let result = write_private_blocking(&file, b"new");

        match result {
            Err(StorageError::Write { source, .. }) => {
                assert!(
                    matches!(
                        source.raw_os_error(),
                        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                    ),
                    "unexpected os error: {source:?}"
                );
            }
            other => panic!("expected write error, got {other:?}"),
        }
        assert_eq!(std::fs::read(&file).expect("read"), b"old");
        assert_eq!(dir_names(root.path()), ["data.json"]);
    }

    #[test]
    fn fails_fast_on_directory_and_readonly_targets() {
        let root = tempfile::tempdir().expect("tempdir");
        let occupied = root.path().join("dir.json");
        std::fs::create_dir(&occupied).expect("create dir");
        std::fs::write(occupied.join("kept"), b"kept").expect("seed");

        let start = Instant::now();
        let dir_result = write_private_blocking(&occupied, b"new");
        let dir_elapsed = start.elapsed();

        assert!(matches!(dir_result, Err(StorageError::Write { .. })), "{dir_result:?}");
        assert!(
            dir_elapsed < Duration::from_millis(250),
            "retried directory: {dir_elapsed:?}"
        );
        assert_eq!(std::fs::read(occupied.join("kept")).expect("read"), b"kept");

        let readonly = root.path().join("readonly.json");
        std::fs::write(&readonly, b"locked").expect("seed");
        let mut perms = std::fs::metadata(&readonly).expect("metadata").permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&readonly, perms).expect("set readonly");

        let start = Instant::now();
        let ro_result = write_private_blocking(&readonly, b"new");
        let ro_elapsed = start.elapsed();

        assert!(matches!(ro_result, Err(StorageError::Write { .. })), "{ro_result:?}");
        assert!(
            ro_elapsed < Duration::from_millis(250),
            "retried readonly: {ro_elapsed:?}"
        );
        assert_eq!(std::fs::read(&readonly).expect("read"), b"locked");
        assert_eq!(dir_names(root.path()), ["dir.json", "readonly.json"]);

        let mut perms = std::fs::metadata(&readonly).expect("metadata").permissions();
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "Windows-only test clears read-only before tempdir cleanup"
        )]
        perms.set_readonly(false);
        std::fs::set_permissions(&readonly, perms).expect("clear readonly");
    }

    #[test]
    fn written_file_does_not_have_temporary_attribute() {
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("data.json");

        write_private_blocking(&file, b"first").expect("create");
        let created_attrs = std::fs::metadata(&file).expect("metadata").file_attributes();
        assert_eq!(created_attrs & FILE_ATTRIBUTE_TEMPORARY, 0, "attrs: {created_attrs:#x}");

        write_private_blocking(&file, b"second").expect("overwrite");
        let replaced_attrs = std::fs::metadata(&file).expect("metadata").file_attributes();
        assert_eq!(
            replaced_attrs & FILE_ATTRIBUTE_TEMPORARY,
            0,
            "attrs: {replaced_attrs:#x}"
        );
        assert_eq!(std::fs::read(&file).expect("read"), b"second");
        assert_eq!(dir_names(root.path()), ["data.json"]);
    }
}
