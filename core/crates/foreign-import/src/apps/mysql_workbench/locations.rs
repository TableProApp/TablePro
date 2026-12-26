use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{ForeignAppDirs, ForeignPlatform};

const SNAP_NAME: &str = "mysql-workbench-community";

// Where Workbench 8.0 looks for a server's socket when the connection names none: its packages' own client defaults.
const LINUX_SOCKETS: [&str; 3] = [
    "/run/mysqld/mysqld.sock",
    "/var/lib/mysql/mysql.sock",
    "/tmp/mysql.sock",
];
const MACOS_SOCKET: &str = "/tmp/mysql.sock";

// The folder Workbench 8.0 calls its user data directory.
pub(super) fn classic_folder(dirs: &ForeignAppDirs) -> PathBuf {
    match dirs.platform {
        ForeignPlatform::MacOs | ForeignPlatform::Windows => dirs.config.join("MySQL").join("Workbench"),
        ForeignPlatform::Linux => latest(classic_linux_folders(&dirs.home), "connections.xml"),
    }
}

// The MySQL Shell backend Workbench 26 keeps under Electron's userData folder.
pub(super) fn shell_database(dirs: &ForeignAppDirs) -> PathBuf {
    let database = Path::new("mysqlsh")
        .join("plugin_data")
        .join("gui_plugin")
        .join("mysqlsh_gui_backend.sqlite3");
    latest(user_data_folders(dirs), &database).join(database)
}

fn classic_linux_folders(home: &Path) -> Vec<PathBuf> {
    [home.to_path_buf(), snap_home(home)]
        .into_iter()
        .map(|home| home.join(".mysql").join("workbench"))
        .collect()
}

fn user_data_folders(dirs: &ForeignAppDirs) -> Vec<PathBuf> {
    let mut configs = vec![dirs.config.clone()];
    if dirs.platform == ForeignPlatform::Linux {
        let home_config = dirs.home.join(".config");
        if dirs.config != home_config {
            configs.push(home_config);
        }
        configs.push(snap_home(&dirs.home).join(".config"));
    }
    configs
        .into_iter()
        .map(|config| config.join("MySQL Workbench"))
        .collect()
}

// snapd gives a strict snap this folder as its home.
fn snap_home(home: &Path) -> PathBuf {
    home.join("snap").join(SNAP_NAME).join("current")
}

// Two packages can leave a copy behind; the one saved to last is the one in use, and the first stands in for none.
fn latest(folders: Vec<PathBuf>, file: impl AsRef<Path>) -> PathBuf {
    let mut chosen: Option<(Option<SystemTime>, PathBuf)> = None;
    for folder in folders {
        let modified = fs::metadata(folder.join(file.as_ref()))
            .and_then(|metadata| metadata.modified())
            .ok();
        if chosen.as_ref().is_none_or(|(newest, _)| modified > *newest) {
            chosen = Some((modified, folder));
        }
    }
    chosen.map(|(_, folder)| folder).unwrap_or_default()
}

// None on Windows, where Workbench dials a named pipe instead.
pub(super) fn default_socket(platform: ForeignPlatform) -> Option<&'static str> {
    match platform {
        ForeignPlatform::MacOs => Some(MACOS_SOCKET),
        ForeignPlatform::Linux => LINUX_SOCKETS
            .into_iter()
            .find(|socket| Path::new(socket).exists())
            .or(Some(LINUX_SOCKETS[0])),
        ForeignPlatform::Windows => None,
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::time::Duration;

    use super::*;

    #[test]
    fn each_platform_has_its_own_folders() {
        let home = Path::new("/home/me");
        let shell = "MySQL Workbench/mysqlsh/plugin_data/gui_plugin/mysqlsh_gui_backend.sqlite3";
        for (platform, classic, config) in [
            (
                ForeignPlatform::MacOs,
                "Library/Application Support/MySQL/Workbench",
                "Library/Application Support",
            ),
            (
                ForeignPlatform::Windows,
                "AppData/Roaming/MySQL/Workbench",
                "AppData/Roaming",
            ),
            (ForeignPlatform::Linux, ".mysql/workbench", ".config"),
        ] {
            let dirs = ForeignAppDirs::conventional(platform, home);
            assert_eq!(classic_folder(&dirs), home.join(classic), "{platform:?}");
            assert_eq!(shell_database(&dirs), home.join(config).join(shell), "{platform:?}");
        }
    }

    #[test]
    fn linux_reads_xdg_config_home_then_the_default_then_the_snap() {
        let home = Path::new("/home/me");
        let dirs = ForeignAppDirs {
            config: home.join("xdg"),
            ..ForeignAppDirs::conventional(ForeignPlatform::Linux, home)
        };
        assert_eq!(
            user_data_folders(&dirs),
            [
                home.join("xdg/MySQL Workbench"),
                home.join(".config/MySQL Workbench"),
                home.join("snap/mysql-workbench-community/current/.config/MySQL Workbench"),
            ]
        );
    }

    #[test]
    fn the_copy_saved_to_last_wins() {
        let home = tempfile::tempdir().expect("a home");
        let folders = classic_linux_folders(home.path());
        for (folder, age) in folders.iter().zip([300, 60]) {
            fs::create_dir_all(folder).expect("a folder");
            File::create(folder.join("connections.xml"))
                .and_then(|file| file.set_modified(SystemTime::now() - Duration::from_secs(age)))
                .expect("a file");
        }
        let dirs = ForeignAppDirs::conventional(ForeignPlatform::Linux, home.path());
        assert_eq!(classic_folder(&dirs), folders[1]);
    }
}
