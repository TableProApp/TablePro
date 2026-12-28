use std::io;
use std::path::Path;

/// Rename `from` over `to`. On Windows that fails while another program has `to` open without sharing it for delete, as
/// antivirus, backup and indexing tools do for a moment, so there it is tried again for about 300 ms.
#[cfg(unix)]
pub fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

#[cfg(windows)]
pub fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const WAITS_MS: [u64; 5] = [10, 20, 40, 80, 160];

    for wait in WAITS_MS {
        match std::fs::rename(from, to) {
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                ) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(wait));
            }
            settled => return settled,
        }
    }
    std::fs::rename(from, to)
}

#[cfg(all(test, windows))]
mod tests {
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;

    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const FILE_SHARE_DELETE: u32 = 4;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("tablepro-rename-over-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("old"), b"old").unwrap();
            std::fs::write(path.join("new"), b"new").unwrap();
            Self(path)
        }

        fn hold(&self, share: u32) -> File {
            OpenOptions::new()
                .read(true)
                .share_mode(share)
                .open(self.0.join("old"))
                .unwrap()
        }

        fn rename(&self) -> io::Result<()> {
            rename_over(&self.0.join("new"), &self.0.join("old"))
        }

        fn held(&self) -> Vec<u8> {
            std::fs::read(self.0.join("old")).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_open_elsewhere_with_delete_sharing_is_replaced() {
        let folder = Folder::new();
        let mut reader = folder.hold(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);

        folder.rename().unwrap();

        let mut seen = Vec::new();
        reader.read_to_end(&mut seen).unwrap();
        assert_eq!((seen.as_slice(), folder.held().as_slice()), (&b"old"[..], &b"new"[..]));
    }

    #[test]
    fn a_file_held_for_a_moment_is_replaced_once_it_is_let_go() {
        let folder = Folder::new();
        let reader = folder.hold(FILE_SHARE_READ);
        let holder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(reader);
        });

        folder.rename().unwrap();

        holder.join().unwrap();
        assert_eq!(folder.held(), b"new");
    }

    #[test]
    fn a_file_that_stays_held_keeps_its_content() {
        let folder = Folder::new();
        let _reader = folder.hold(FILE_SHARE_READ);

        assert!(folder.rename().is_err());
        assert_eq!(folder.held(), b"old");
        assert!(folder.0.join("new").exists());
    }
}
