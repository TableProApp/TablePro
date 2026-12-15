use std::path::{Path, PathBuf};

use super::{local_directory, local_path};

fn on_mini(uri: &str) -> Option<PathBuf> {
    local_path(uri, Some("mini.local"))
}

#[cfg(unix)]
#[test]
fn a_file_url_from_this_machine_names_its_path() {
    assert_eq!(
        on_mini("file://mini.local/Users/tp/src"),
        Some(PathBuf::from("/Users/tp/src"))
    );
    assert_eq!(on_mini("FILE://MINI.LOCAL/Users/tp"), Some(PathBuf::from("/Users/tp")));
    assert_eq!(on_mini("file:///Users/tp"), Some(PathBuf::from("/Users/tp")));
    assert_eq!(on_mini("file://localhost/Users/tp"), Some(PathBuf::from("/Users/tp")));
    assert_eq!(on_mini("file://mini/Users/tp"), Some(PathBuf::from("/Users/tp")));
    assert_eq!(
        local_path("file://mini.local/tmp", Some("mini")),
        Some(PathBuf::from("/tmp"))
    );
}

#[cfg(unix)]
#[test]
fn percent_escapes_are_decoded_and_a_query_or_fragment_is_not_part_of_the_path() {
    assert_eq!(
        on_mini("file:///Users/tp/My%20Folder"),
        Some(PathBuf::from("/Users/tp/My Folder"))
    );
    assert_eq!(
        on_mini("file:///Users/tp/caf%C3%A9"),
        Some(PathBuf::from("/Users/tp/café"))
    );
    assert_eq!(on_mini("file:///Users/tp/a?b#c"), Some(PathBuf::from("/Users/tp/a")));
}

#[test]
fn another_machine_or_a_bare_path_names_nothing() {
    assert_eq!(on_mini("file://build-server/home/tp"), None);
    assert_eq!(on_mini("file://mini.example.com/home/tp"), None);
    assert_eq!(local_path("file://mini/home/tp", None), None);
    assert_eq!(on_mini("/Users/tp"), None);
    assert_eq!(on_mini("x-shell-cwd://mini.local/Users/tp"), None);
    assert_eq!(on_mini("file://mini.local"), None);
    assert_eq!(on_mini(""), None);
}

#[test]
fn a_broken_escape_or_a_nul_names_nothing() {
    assert_eq!(on_mini("file:///Users/tp/%2"), None);
    assert_eq!(on_mini("file:///Users/tp/%zz"), None);
    assert_eq!(on_mini("file:///Users/tp/%00/x"), None);
}

#[cfg(windows)]
#[test]
fn a_windows_file_url_puts_the_drive_first() {
    assert_eq!(on_mini("file:///C:/Users/tp"), Some(PathBuf::from("C:/Users/tp")));
    assert_eq!(on_mini("file:///Users/tp"), None);
}

#[cfg(windows)]
#[test]
fn a_share_is_refused_before_anything_asks_its_server() {
    assert_eq!(on_mini("file:////server/share"), None);
    assert_eq!(on_mini("file:///%5C%5Cserver%5Cshare"), None);
    assert_eq!(on_mini("file:////?/UNC/server/share"), None);
}

#[cfg(unix)]
#[test]
fn a_folder_this_account_may_not_enter_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().expect("a temporary folder");
    let closed = folder.path().join("closed");
    std::fs::create_dir(&closed).expect("a folder");
    let url = file_url(&closed);
    assert_eq!(local_directory(&url), Some(closed.clone()));

    std::fs::set_permissions(&closed, PermissionsExt::from_mode(0o600)).expect("no search permission");
    // Root enters any folder, as a container's test run does.
    if !rustix::process::geteuid().is_root() {
        assert_eq!(local_directory(&url), None);
    }
}

#[test]
fn only_a_folder_that_exists_is_handed_back() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let path = folder.path().canonicalize().expect("the folder's path");
    let url = file_url(&path);
    assert_eq!(local_directory(&url), Some(path.clone()));

    let file = path.join("notes.txt");
    std::fs::write(&file, "x").expect("a file");
    assert_eq!(local_directory(&file_url(&file)), None);
    assert_eq!(local_directory(&file_url(&path.join("missing"))), None);
}

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/").replace(' ', "%20");
    match text.starts_with('/') {
        true => format!("file://{text}"),
        false => format!("file:///{text}"),
    }
}
