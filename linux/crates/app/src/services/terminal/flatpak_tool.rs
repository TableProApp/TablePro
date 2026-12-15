use std::time::Duration;

use tablepro_process::{HostEnvironment, Program, ToolFamily, ToolQuery, flatpak, locate};
use tablepro_terminal::{CliEngine, CliFlavour, CliTool, classify_flavour, version_argument};

const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToolLookup {
    // Outside a Flatpak: the path prepare checks and asks for its version itself.
    Local(std::path::PathBuf),
    // In a Flatpak: a host program, which the sandbox cannot check, so the flavour comes from what the host's prints.
    Host(CliTool),
    NotFound,
    HostUnavailable,
}

// Blocks: the login shell's reading on first use, and the host's `command -v` and version probe in a Flatpak.
pub(crate) fn find(names: &[&'static str], family: ToolFamily, engine: CliEngine) -> ToolLookup {
    if flatpak::is_flatpak() {
        return on_host(names, engine);
    }
    let snapshot = HostEnvironment::shared().current();
    let query = ToolQuery {
        names,
        family,
        override_path: None,
    };
    match locate(&query, &snapshot.environment) {
        Ok(found) => ToolLookup::Local(found.path),
        Err(_) => {
            let fresh = HostEnvironment::shared().refresh_after_miss();
            match locate(&query, &fresh.environment) {
                Ok(found) => ToolLookup::Local(found.path),
                Err(_) => ToolLookup::NotFound,
            }
        }
    }
}

fn on_host(names: &[&'static str], engine: CliEngine) -> ToolLookup {
    if !flatpak::host_access() {
        return ToolLookup::HostUnavailable;
    }
    let found = match flatpak::locate_on_host(names) {
        Ok(found) => found,
        Err(flatpak::FlatpakError::HostUnavailable) => return ToolLookup::HostUnavailable,
        Err(error) => {
            tracing::debug!(code = error.code(), "the host's clients could not be listed");
            return ToolLookup::NotFound;
        }
    };
    // The caller's order of preference wins over the order the host printed them in.
    let Some((_, program)) = names
        .iter()
        .find_map(|name| found.iter().find(|(found, _)| found == name))
    else {
        return ToolLookup::NotFound;
    };
    ToolLookup::Host(CliTool {
        program: program.clone(),
        flavour: host_flavour(program, engine),
    })
}

fn host_flavour(program: &Program, engine: CliEngine) -> CliFlavour {
    if !engine.probes_version() {
        return CliFlavour::Unidentified;
    }
    let name = program
        .path()
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default();
    let output = match flatpak::host_output(program, &[version_argument(name)], VERSION_TIMEOUT) {
        Ok(output) => Some(String::from_utf8_lossy(&output).into_owned()),
        Err(error) => {
            tracing::debug!(code = error.code(), "the host client's version could not be read");
            None
        }
    };
    classify_flavour(name, output.as_deref())
}
