use std::collections::HashSet;

use super::*;

const STALE: Duration = Duration::from_secs(10);

fn acquired(temp: &tempfile::TempDir) -> CredentialRoot {
    CredentialRoot::acquire(&temp.path().join("terminal").join("credentials")).unwrap()
}

fn folder_with_lock(root: &Path, id: &str, age: Duration) -> PathBuf {
    let dir = root.join(id);
    std::fs::create_dir(&dir).unwrap();
    let lock = File::create(dir.join(LOCK)).unwrap();
    lock.set_modified(SystemTime::now() - age).unwrap();
    dir
}

#[test]
fn a_session_folder_holds_its_lock_and_goes_when_dropped() {
    let temp = tempfile::tempdir().unwrap();
    let root = acquired(&temp);
    let session = root.session_dir().unwrap();
    let dir = session.path().to_owned();

    assert_eq!(dir.parent(), Some(root.path()));
    assert_eq!(dir.file_name().map(|name| name.len()), Some(2 * ID_BYTES));
    let other = File::open(dir.join(LOCK)).unwrap();
    assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));
    drop(other);

    let file = session.write("pgpass", b"secret line").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"secret line");
    drop(session);
    assert!(!dir.exists());
}

#[test]
fn two_sessions_get_two_folders() {
    let temp = tempfile::tempdir().unwrap();
    let root = acquired(&temp);

    let first = root.session_dir().unwrap();
    let second = root.session_dir().unwrap();

    assert_ne!(first.path(), second.path());
}

#[test]
fn a_name_already_written_is_never_written_over() {
    let temp = tempfile::tempdir().unwrap();
    let session = acquired(&temp).session_dir().unwrap();
    let path = session.write("my.cnf", b"first").unwrap();

    assert_eq!(
        session.write("my.cnf", b"second"),
        Err(CredentialError::Io {
            path: path.clone(),
            kind: io::ErrorKind::AlreadyExists
        })
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
}

#[test]
fn a_name_that_could_leave_the_folder_or_open_a_device_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let session = acquired(&temp).session_dir().unwrap();
    for name in [
        "",
        ".",
        "..",
        "../pgpass",
        "a/b",
        "a\\b",
        "c:pgpass",
        "pg pass",
        ".hidden",
        "trailing.",
        "lock",
        "LOCK",
        "con",
        "NUL.txt",
        "com1",
        "Lpt9.cnf",
        "pgpässword",
        &"x".repeat(MAX_NAME + 1),
    ] {
        assert_eq!(
            session.write(name, b""),
            Err(CredentialError::InvalidName { name: name.to_owned() }),
            "{name:?}"
        );
    }
    for name in ["pgpass", "my.cnf", "client-key_1.pem", "com", "console", "com10"] {
        assert!(session.write(name, b"").is_ok(), "{name:?}");
    }
}

#[test]
fn the_sweep_removes_only_an_old_folder_whose_lock_is_free() {
    let temp = tempfile::tempdir().unwrap();
    let root = acquired(&temp);
    let live = root.session_dir().unwrap();
    OpenOptions::new()
        .write(true)
        .open(live.path().join(LOCK))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    let stale = folder_with_lock(root.path(), "00000000deadbeef", Duration::from_secs(3600));
    let young = folder_with_lock(root.path(), "00000000feedface", Duration::ZERO);
    let unlocked = root.path().join("00000000c0ffee00");
    std::fs::create_dir(&unlocked).unwrap();

    assert_eq!(sweep_stale(root.path(), STALE), 1);

    assert!(!stale.exists());
    assert!(young.exists());
    assert!(unlocked.exists());
    assert!(live.path().exists());
}

#[test]
fn a_sweep_of_a_missing_root_removes_nothing() {
    let temp = tempfile::tempdir().unwrap();

    assert_eq!(sweep_stale(&temp.path().join("missing"), STALE), 0);
}

#[test]
fn a_relative_root_is_refused() {
    assert_eq!(
        CredentialRoot::acquire(Path::new("credentials")).unwrap_err(),
        CredentialError::NotAbsolute {
            path: PathBuf::from("credentials")
        }
    );
}

#[test]
fn a_file_where_the_root_goes_is_not_a_directory() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("credentials");
    std::fs::write(&file, b"").unwrap();

    assert_eq!(
        CredentialRoot::acquire(&file).unwrap_err(),
        CredentialError::NotADirectory { path: file }
    );
}

#[test]
fn every_error_has_its_own_code() {
    let path = PathBuf::from("/x");
    let errors = [
        CredentialError::NotAbsolute { path: path.clone() },
        CredentialError::NotADirectory { path: path.clone() },
        CredentialError::OtherOwner { path: path.clone() },
        CredentialError::OpenToOthers { path: path.clone() },
        CredentialError::InvalidName { name: "..".into() },
        CredentialError::Io {
            path,
            kind: io::ErrorKind::PermissionDenied,
        },
    ];
    let codes: Vec<&str> = errors.iter().map(CredentialError::code).collect();

    assert_eq!(
        codes,
        [
            "credential.not_absolute",
            "credential.not_a_directory",
            "credential.other_owner",
            "credential.open_to_others",
            "credential.invalid_name",
            "credential.io",
        ]
    );
    assert_eq!(codes.iter().collect::<HashSet<_>>().len(), codes.len());
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_root_its_levels_and_folders_are_0700_and_files_0600() {
        let temp = tempfile::tempdir().unwrap();
        let root = acquired(&temp);
        let session = root.session_dir().unwrap();
        let file = session.write("pgpass", b"line").unwrap();

        for dir in [temp.path().join("terminal").as_path(), root.path(), session.path()] {
            assert_eq!(mode(dir), 0o700, "{}", dir.display());
        }
        assert_eq!(mode(&session.path().join(LOCK)), 0o600);
        assert_eq!(mode(&file), 0o600);
    }

    #[test]
    fn a_group_writable_root_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("credentials");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o770)).unwrap();

        assert_eq!(
            CredentialRoot::acquire(&root).unwrap_err(),
            CredentialError::OpenToOthers { path: root }
        );
    }

    #[test]
    fn a_link_where_the_root_goes_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = temp.path().join("credentials");
        symlink(&real, &link).unwrap();

        assert_eq!(
            CredentialRoot::acquire(&link).unwrap_err(),
            CredentialError::NotADirectory { path: link }
        );
    }

    #[test]
    fn a_root_another_account_owns_is_refused() {
        // `/` belongs to root, and when the tests run as root it is still open to others.
        let refused = CredentialRoot::acquire(Path::new("/")).unwrap_err();
        let expected = match rustix::process::geteuid().is_root() {
            true => CredentialError::OpenToOthers { path: "/".into() },
            false => CredentialError::OtherOwner { path: "/".into() },
        };

        assert_eq!(refused, expected);
    }

    #[test]
    fn a_link_planted_at_a_files_name_is_not_written_through() {
        let temp = tempfile::tempdir().unwrap();
        let session = acquired(&temp).session_dir().unwrap();
        let outside = temp.path().join("outside");
        std::fs::write(&outside, b"untouched").unwrap();
        symlink(&outside, session.path().join("pgpass")).unwrap();

        assert!(matches!(
            session.write("pgpass", b"secret"),
            Err(CredentialError::Io {
                kind: io::ErrorKind::AlreadyExists,
                ..
            })
        ));
        assert_eq!(std::fs::read(&outside).unwrap(), b"untouched");
    }
}
