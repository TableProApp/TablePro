use std::path::PathBuf;
use std::time::Duration;

// Older than any client still running could have written, as the FFI's sweep is asked with.
pub(crate) const STALE_AFTER: Duration = Duration::from_secs(60);

// Under the runtime folder, which is tmpfs and the user's alone; a Flatpak's app folder in it has the same path on the
// host, where its client reads the files.
pub(crate) fn credential_root() -> PathBuf {
    gtk4::glib::user_runtime_dir()
        .join("app")
        .join(crate::config::APP_ID)
        .join("terminal")
}

// A crash leaves folders behind that no exit removed; nothing reads them, so they go when the module comes on and
// before the first client starts.
pub(crate) fn sweep() -> usize {
    tablepro_terminal::sweep_stale(&credential_root(), STALE_AFTER)
}

// Started with the module on, the last run's folders go now, and once more after they are old enough to go, for a
// run that ended less than a minute ago (Linux ADR 0054).
pub(crate) fn sweep_at_start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("tablepro-term-sweep".to_owned())
            .spawn(|| {
                sweep();
                std::thread::sleep(STALE_AFTER);
                sweep();
            });
        if let Err(error) = spawned {
            tracing::debug!(%error, "no thread to sweep the terminal's folders");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_sits_in_the_runtime_folder_under_the_app() {
        let root = credential_root();

        assert!(root.starts_with(gtk4::glib::user_runtime_dir()));
        assert!(root.ends_with(PathBuf::from(crate::config::APP_ID).join("terminal")));
    }
}
