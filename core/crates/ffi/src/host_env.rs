// The login shell's environment and the tools it finds, for an app that starts its own processes (core ADR 0131).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tablepro_process::{
    EnvironmentError, EnvironmentOrigin, HostEnvironment, LocateError, Located, LocatedVia, Snapshot, ToolFamily,
    ToolQuery, locate, locate_all,
};

use crate::error::CoreError;
use crate::masking::off_the_caller;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ShellEnvironmentState {
    Resolved,
    Inherited,
    Sandboxed,
    Unsupported,
    Failed,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ToolchainVariable {
    pub name: String,
    pub value: String,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ToolEnvironmentInfo {
    pub state: ShellEnvironmentState,
    // The resolve error's code when the last reading failed, even when an earlier good one is kept.
    pub failure_code: Option<String>,
    pub path: String,
    pub toolchain: Vec<ToolchainVariable>,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ToolFamilyKind {
    Postgres,
    MySql,
    Sqlite,
    Mongo,
    Node,
    Dotnet,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ToolSource {
    Override,
    ShellPath,
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LocatedTool {
    pub path: String,
    pub name: String,
    pub source: ToolSource,
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ToolLookup {
    Found {
        tool: LocatedTool,
    },
    NotFound {
        searched: Vec<String>,
        environment_code: Option<String>,
    },
    OverrideNotExecutable {
        path: String,
    },
}

// Waits for the first reading, up to the core's budget; later calls answer at once.
#[uniffi::export]
pub async fn tool_environment() -> Result<ToolEnvironmentInfo, CoreError> {
    off_the_caller(|| Ok(environment_info(&HostEnvironment::shared().current()))).await
}

#[uniffi::export]
pub async fn refresh_tool_environment() -> Result<ToolEnvironmentInfo, CoreError> {
    off_the_caller(|| Ok(environment_info(&HostEnvironment::shared().refresh()))).await
}

// An override is used as given or refused, never replaced by a tool found elsewhere.
#[uniffi::export]
pub async fn locate_tool(
    names: Vec<String>,
    family: ToolFamilyKind,
    override_path: Option<String>,
) -> Result<ToolLookup, CoreError> {
    off_the_caller(move || {
        let chosen = override_path.as_deref().filter(|path| !path.is_empty()).map(Path::new);
        Ok(lookup(HostEnvironment::shared(), &names, family.into(), chosen))
    })
    .await
}

#[uniffi::export]
pub async fn locate_tools(names: Vec<String>, family: ToolFamilyKind) -> Result<Vec<LocatedTool>, CoreError> {
    off_the_caller(move || {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let query = ToolQuery {
            names: &names,
            family: family.into(),
            override_path: None,
        };
        let snapshot = HostEnvironment::shared().current();
        Ok(locate_all(&query, &snapshot.environment)
            .found
            .into_iter()
            .map(LocatedTool::from)
            .collect())
    })
    .await
}

fn lookup(host: &HostEnvironment, names: &[String], family: ToolFamily, chosen: Option<&Path>) -> ToolLookup {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let query = ToolQuery {
        names: &names,
        family,
        override_path: chosen,
    };
    let first = host.current();
    let mut result = locate(&query, &first.environment);
    if matches!(result, Err(LocateError::NotFound { .. })) {
        let again = host.refresh_after_miss();
        // The same reading searches the same folders, so only a new one is worth a second look.
        if !Arc::ptr_eq(&again, &first) {
            result = locate(&query, &again.environment);
        }
    }
    match result {
        Ok(located) => ToolLookup::Found {
            tool: LocatedTool::from(located),
        },
        Err(LocateError::OverrideNotExecutable { path }) => ToolLookup::OverrideNotExecutable { path: text(&path) },
        Err(LocateError::NotFound {
            searched,
            environment_code,
            ..
        }) => ToolLookup::NotFound {
            searched: searched.iter().map(|dir| text(dir)).collect(),
            environment_code: environment_code.map(str::to_owned),
        },
    }
}

fn environment_info(snapshot: &Snapshot) -> ToolEnvironmentInfo {
    let state = match &snapshot.environment {
        Ok(environment) => match environment.origin {
            EnvironmentOrigin::LoginShell(_) => ShellEnvironmentState::Resolved,
            EnvironmentOrigin::Inherited => ShellEnvironmentState::Inherited,
        },
        Err(EnvironmentError::Sandboxed) => ShellEnvironmentState::Sandboxed,
        Err(EnvironmentError::Unsupported) => ShellEnvironmentState::Unsupported,
        Err(_) => ShellEnvironmentState::Failed,
    };
    let toolchain = snapshot
        .toolchain_vars()
        .into_iter()
        .filter_map(|(name, value)| {
            Some(ToolchainVariable {
                name: name.into_string().ok()?,
                value: value.into_string().ok()?,
            })
        })
        .collect();
    ToolEnvironmentInfo {
        state,
        failure_code: snapshot.failure().map(|error| error.code().to_owned()),
        path: path_text(snapshot.effective_path()),
        toolchain,
        generation: snapshot.generation,
    }
}

// A folder that is not UTF-8, or holds the separator, cannot be written into the string the app sets PATH to.
fn path_text(dirs: Vec<PathBuf>) -> String {
    let separator = if cfg!(windows) { ";" } else { ":" };
    dirs.iter()
        .filter_map(|dir| dir.to_str())
        .filter(|dir| !dir.contains(separator))
        .collect::<Vec<_>>()
        .join(separator)
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl From<ToolFamily> for ToolFamilyKind {
    fn from(family: ToolFamily) -> Self {
        match family {
            ToolFamily::Postgres => Self::Postgres,
            ToolFamily::MySql => Self::MySql,
            ToolFamily::Sqlite => Self::Sqlite,
            ToolFamily::Mongo => Self::Mongo,
            ToolFamily::Node => Self::Node,
            ToolFamily::Dotnet => Self::Dotnet,
            ToolFamily::Other => Self::Other,
        }
    }
}

impl From<ToolFamilyKind> for ToolFamily {
    fn from(kind: ToolFamilyKind) -> Self {
        match kind {
            ToolFamilyKind::Postgres => Self::Postgres,
            ToolFamilyKind::MySql => Self::MySql,
            ToolFamilyKind::Sqlite => Self::Sqlite,
            ToolFamilyKind::Mongo => Self::Mongo,
            ToolFamilyKind::Node => Self::Node,
            ToolFamilyKind::Dotnet => Self::Dotnet,
            ToolFamilyKind::Other => Self::Other,
        }
    }
}

impl From<Located> for LocatedTool {
    fn from(located: Located) -> Self {
        let source = match located.via {
            LocatedVia::Override => ToolSource::Override,
            LocatedVia::Path { .. } => ToolSource::ShellPath,
            LocatedVia::Fallback => ToolSource::Fallback,
        };
        Self {
            path: text(&located.path),
            name: located.name,
            source,
        }
    }
}

// PATH and the toolchain values come from the user's shell files: only their counts are ever printed.
impl fmt::Debug for ToolchainVariable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ToolchainVariable")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for ToolEnvironmentInfo {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ToolEnvironmentInfo")
            .field("state", &self.state)
            .field("failure_code", &self.failure_code)
            .field("path_bytes", &self.path.len())
            .field("toolchain", &self.toolchain)
            .field("generation", &self.generation)
            .finish()
    }
}

impl fmt::Debug for ToolLookup {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Found { tool } => formatter.debug_struct("Found").field("tool", tool).finish(),
            Self::NotFound {
                searched,
                environment_code,
            } => formatter
                .debug_struct("NotFound")
                .field("searched", &searched.len())
                .field("environment_code", environment_code)
                .finish(),
            Self::OverrideNotExecutable { path } => formatter
                .debug_struct("OverrideNotExecutable")
                .field("path", path)
                .finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::time::Duration;

    use tablepro_process::{HostPolicy, ResolvedEnvironment};

    use super::*;

    fn resolved(path: &str) -> ResolvedEnvironment {
        ResolvedEnvironment::from_variables(
            [
                (OsString::from("PATH"), OsString::from(path)),
                (OsString::from("DOTNET_ROOT"), OsString::from("/usr/local/share/dotnet")),
            ],
            EnvironmentOrigin::Inherited,
            None,
        )
    }

    fn snapshot(environment: Result<ResolvedEnvironment, EnvironmentError>) -> Snapshot {
        Snapshot {
            environment,
            generation: 3,
            last_failure: None,
        }
    }

    #[test]
    fn a_reading_maps_to_its_state_path_and_toolchain() {
        let info = environment_info(&snapshot(Ok(resolved("/opt/custom/bin:/usr/bin"))));

        assert_eq!(info.state, ShellEnvironmentState::Inherited);
        assert_eq!(info.failure_code, None);
        assert_eq!(info.generation, 3);
        assert!(cfg!(windows) || info.path.starts_with("/opt/custom/bin"));
        assert_eq!(
            info.toolchain,
            vec![ToolchainVariable {
                name: "DOTNET_ROOT".to_owned(),
                value: "/usr/local/share/dotnet".to_owned(),
            }]
        );
    }

    #[test]
    fn a_failure_names_its_code_and_still_gives_a_path() {
        let timed_out = EnvironmentError::TimedOut {
            shell: PathBuf::from("/bin/zsh"),
            after: Duration::from_secs(10),
        };

        let failed = environment_info(&snapshot(Err(timed_out.clone())));
        let kept = environment_info(&Snapshot {
            last_failure: Some(timed_out),
            ..snapshot(Ok(resolved("/usr/bin")))
        });
        let sandboxed = environment_info(&snapshot(Err(EnvironmentError::Sandboxed)));

        assert_eq!(failed.state, ShellEnvironmentState::Failed);
        assert_eq!(failed.failure_code.as_deref(), Some("shell_env.timed_out"));
        assert!(!failed.path.is_empty() || cfg!(windows));
        assert_eq!(kept.state, ShellEnvironmentState::Inherited);
        assert_eq!(kept.failure_code.as_deref(), Some("shell_env.timed_out"));
        assert_eq!(sandboxed.state, ShellEnvironmentState::Sandboxed);
    }

    #[test]
    fn a_missing_override_is_refused_without_a_search() {
        let host = HostEnvironment::with_resolver(HostPolicy::default(), || Ok(resolved("/usr/bin")));
        let names = vec!["pg_dump".to_owned()];

        let lookup = lookup(&host, &names, ToolFamily::Postgres, Some(Path::new("/no/such/pg_dump")));

        assert_eq!(
            lookup,
            ToolLookup::OverrideNotExecutable {
                path: "/no/such/pg_dump".to_owned()
            }
        );
    }

    #[test]
    fn debug_prints_no_path_or_toolchain_value() {
        let info = environment_info(&snapshot(Ok(resolved("/opt/sentinel-path/bin"))));

        let printed = format!("{info:?}");

        assert!(!printed.contains("sentinel-path"));
        assert!(!printed.contains("/usr/local/share/dotnet"));
    }
}
