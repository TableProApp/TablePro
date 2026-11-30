// The organization's managed values (core ADR 0055), read at launch and again whenever GIO reports a change to the
// policy file while the app runs. Flatpak mounts its extension only at launch, so there a change waits for the next.

use gio::prelude::*;
use tablepro_account::ManagedPolicy;
use tablepro_linux_platform::PolicyLocation;
use tokio::sync::watch;

pub struct PolicyService {
    values: watch::Sender<ManagedPolicy>,
    _monitors: Vec<gio::FileMonitor>,
}

impl PolicyService {
    // Reads the file on the calling thread: it is a few hundred bytes, and every service that acts on the values
    // starts from them.
    pub fn read(location: PolicyLocation) -> Self {
        let values = watch::Sender::new(location.read().into_policy());
        let mut monitors = Vec::new();
        // The file's own changes, and through its parent the folder's owner and mode, which a file monitor does
        // not report.
        let file = gio::File::for_path(location.file())
            .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
        let folder = location.dir.parent().map(|parent| {
            gio::File::for_path(parent).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        });
        for (monitor, only) in [(Some(file), None), (folder, Some(location.dir.clone()))] {
            let Some(monitor) = monitor else {
                continue;
            };
            let monitor = match monitor {
                Ok(monitor) => monitor,
                Err(error) => {
                    tracing::warn!(%error, "some changes to the organization's policy apply at the next launch");
                    continue;
                }
            };
            let (sender, location) = (values.clone(), location.clone());
            monitor.connect_changed(move |_, file, other, event| {
                let concerned = only.as_ref().is_none_or(|folder| {
                    file.path().as_ref() == Some(folder) || other.and_then(gio::File::path).as_ref() == Some(folder)
                });
                if concerned && rereads(event) {
                    reread(&sender, &location);
                }
            });
            monitors.push(monitor);
        }
        Self {
            values,
            _monitors: monitors,
        }
    }

    // No file at all, as for an instance that only hands its command line over, and in tests.
    pub fn fixed(policy: ManagedPolicy) -> Self {
        Self {
            values: watch::Sender::new(policy),
            _monitors: Vec::new(),
        }
    }

    pub fn current(&self) -> ManagedPolicy {
        self.values.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<ManagedPolicy> {
        self.values.subscribe()
    }
}

// An owner or mode change can refuse the file as surely as new text, so attribute changes read it again too.
fn rereads(event: gio::FileMonitorEvent) -> bool {
    matches!(
        event,
        gio::FileMonitorEvent::ChangesDoneHint
            | gio::FileMonitorEvent::Created
            | gio::FileMonitorEvent::Deleted
            | gio::FileMonitorEvent::AttributeChanged
            | gio::FileMonitorEvent::MovedIn
            | gio::FileMonitorEvent::MovedOut
            | gio::FileMonitorEvent::Renamed
    )
}

fn reread(values: &watch::Sender<ManagedPolicy>, location: &PolicyLocation) {
    let policy = location.read().into_policy();
    values.send_if_modified(|held| {
        let changed = *held != policy;
        if changed {
            tracing::info!("the organization's policy changed");
            *held = policy;
        }
        changed
    });
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    use tablepro_account::PolicyValues;
    use tablepro_linux_platform::policy::Owner;

    use super::*;

    fn owned_here(dir: &std::path::Path) -> PolicyLocation {
        PolicyLocation {
            dir: dir.to_owned(),
            owner: Owner::Is(std::fs::metadata(dir).unwrap().uid()),
            mounts: None,
        }
    }

    fn write(location: &PolicyLocation, text: &str) {
        std::fs::write(location.file(), text).unwrap();
        std::fs::set_permissions(location.file(), std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    fn wait_for(values: &mut watch::Receiver<ManagedPolicy>, wanted: &ManagedPolicy) {
        let context = glib::MainContext::default();
        while &*values.borrow_and_update() != wanted {
            context.iteration(true);
        }
    }

    #[gtk4::test]
    fn a_file_written_while_the_app_runs_applies_and_a_change_to_it_applies_again() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("tablepro");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let location = owned_here(&dir);
        let service = PolicyService::read(location.clone());
        let mut values = service.watch();
        assert_eq!(service.current(), ManagedPolicy::default());

        write(&location, r#"{"UsageDataAllowed": false}"#);
        let off = ManagedPolicy::Values(PolicyValues {
            usage_data_allowed: Some(false),
            ..PolicyValues::default()
        });
        wait_for(&mut values, &off);

        std::fs::set_permissions(location.file(), std::fs::Permissions::from_mode(0o666)).unwrap();
        wait_for(&mut values, &ManagedPolicy::Refused);
        std::fs::set_permissions(location.file(), std::fs::Permissions::from_mode(0o644)).unwrap();
        wait_for(&mut values, &off);

        // The folder's mode refuses as surely as the file's.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        wait_for(&mut values, &ManagedPolicy::Refused);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        wait_for(&mut values, &off);

        std::fs::remove_file(location.file()).unwrap();
        wait_for(&mut values, &ManagedPolicy::default());
    }
}
