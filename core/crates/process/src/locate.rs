// A tool found as the user's shell finds it: that shell's PATH first, then the folders installers leave off PATH.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::environment::{self, EnvironmentError, ResolvedEnvironment};
use crate::launch;

#[cfg(target_os = "macos")]
const SYSTEM_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
];
#[cfg(all(unix, not(target_os = "macos")))]
const SYSTEM_DIRS: &[&str] = &["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"];
#[cfg(not(unix))]
const SYSTEM_DIRS: &[&str] = &[];

#[cfg(target_os = "macos")]
const HOMEBREW_PREFIXES: &[&str] = &["/opt/homebrew", "/usr/local"];
// Linuxbrew's shared prefix can belong to another account, and its shellenv puts it on PATH when it is the user's.
#[cfg(not(target_os = "macos"))]
const HOMEBREW_PREFIXES: &[&str] = &[];

// A 32-bit process reads Program Files (x86) as ProgramFiles; ProgramW6432 is the 64-bit folder either way.
#[cfg(windows)]
const PROGRAM_FILES_VARIABLES: &[&str] = &["ProgramFiles", "ProgramW6432"];
#[cfg(not(windows))]
const PROGRAM_FILES_VARIABLES: &[&str] = &[];

const NVM_ALIAS_DEPTH: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolFamily {
    Postgres,
    MySql,
    Sqlite,
    Mongo,
    Node,
    Dotnet,
    Other,
}

// Names in the caller's order of preference: the first name found anywhere in a tier wins over the next.
#[derive(Debug, Clone, Copy)]
pub struct ToolQuery<'a> {
    pub names: &'a [&'a str],
    pub family: ToolFamily,
    pub override_path: Option<&'a Path>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocatedVia {
    Override,
    Path { index: usize },
    Fallback,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub path: PathBuf,
    pub name: String,
    pub via: LocatedVia,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocatedSet {
    pub found: Vec<Located>,
    pub searched: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LocateError {
    #[error("{} is not an executable file", .path.display())]
    OverrideNotExecutable { path: PathBuf },

    #[error("{} is in none of the {} folders searched", .names.join(" or "), .searched.len())]
    NotFound {
        names: Vec<String>,
        searched: Vec<PathBuf>,
        // The resolve error's code when the shell's environment could not be read.
        environment_code: Option<&'static str>,
    },
}

impl LocateError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::OverrideNotExecutable { .. } => "tool.override_not_executable",
            Self::NotFound { .. } => "tool.not_found",
        }
    }
}

pub fn locate(
    query: &ToolQuery<'_>,
    environment: &Result<ResolvedEnvironment, EnvironmentError>,
) -> Result<Located, LocateError> {
    Roots::system(environment.as_ref().ok()).locate(query, environment)
}

// Every hit over both tiers, each file once, in the order `locate` would pick them.
pub fn locate_all(query: &ToolQuery<'_>, environment: &Result<ResolvedEnvironment, EnvironmentError>) -> LocatedSet {
    Roots::system(environment.as_ref().ok()).locate_all(query, environment)
}

pub(crate) fn system_dirs() -> Vec<PathBuf> {
    SYSTEM_DIRS.iter().map(PathBuf::from).collect()
}

// A child's PATH and a lookup's folders when the shell could not be read: the inherited PATH, then the system's.
pub(crate) fn unresolved_dirs() -> Vec<PathBuf> {
    Roots::system(None).unresolved_dirs()
}

pub(crate) fn join(dirs: Vec<PathBuf>) -> OsString {
    let joinable = dirs.into_iter().filter(|dir| std::env::join_paths([dir]).is_ok());
    std::env::join_paths(joinable).unwrap_or_default()
}

struct Roots {
    home: Option<PathBuf>,
    homebrew: Vec<PathBuf>,
    nvm: Option<PathBuf>,
    fnm: Option<PathBuf>,
    applications: PathBuf,
    library: PathBuf,
    usr_local: PathBuf,
    etc: PathBuf,
    system: Vec<PathBuf>,
    program_files: Vec<PathBuf>,
    inherited_path: Option<OsString>,
}

struct Tiers {
    first: Vec<(PathBuf, LocatedVia)>,
    second: Vec<(PathBuf, LocatedVia)>,
}

impl Tiers {
    fn searched(&self) -> Vec<PathBuf> {
        self.first
            .iter()
            .chain(&self.second)
            .map(|(dir, _)| dir.clone())
            .collect()
    }
}

impl Roots {
    fn system(environment: Option<&ResolvedEnvironment>) -> Self {
        let variable = |name: &str| {
            environment
                .and_then(|environment| environment.get(name))
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let mut homebrew: Vec<PathBuf> = variable("HOMEBREW_PREFIX").into_iter().collect();
        for prefix in HOMEBREW_PREFIXES.iter().map(PathBuf::from) {
            if !homebrew.contains(&prefix) {
                homebrew.push(prefix);
            }
        }
        let mut program_files: Vec<PathBuf> = Vec::new();
        for root in PROGRAM_FILES_VARIABLES
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
        {
            if root.is_absolute() && !program_files.contains(&root) {
                program_files.push(root);
            }
        }
        Self {
            home: environment
                .and_then(|environment| environment.home.clone())
                .or_else(environment::user_home),
            homebrew,
            nvm: variable("NVM_DIR"),
            fnm: variable("FNM_DIR"),
            applications: PathBuf::from("/Applications"),
            library: PathBuf::from("/Library"),
            usr_local: PathBuf::from("/usr/local"),
            etc: PathBuf::from("/etc"),
            system: system_dirs(),
            program_files,
            inherited_path: std::env::var_os("PATH"),
        }
    }

    fn locate(
        &self,
        query: &ToolQuery<'_>,
        environment: &Result<ResolvedEnvironment, EnvironmentError>,
    ) -> Result<Located, LocateError> {
        if let Some(path) = query.override_path {
            return self.located_override(path);
        }
        let tiers = self.tiers(query.family, environment);
        let names = usable_names(query.names);
        for tier in [&tiers.first, &tiers.second] {
            for name in &names {
                if let Some(found) = tier.iter().find_map(|(dir, via)| found_in(dir, name, *via)) {
                    return Ok(found);
                }
            }
        }
        Err(LocateError::NotFound {
            names: query.names.iter().map(|name| (*name).to_owned()).collect(),
            searched: tiers.searched(),
            environment_code: environment.as_ref().err().map(EnvironmentError::code),
        })
    }

    fn locate_all(
        &self,
        query: &ToolQuery<'_>,
        environment: &Result<ResolvedEnvironment, EnvironmentError>,
    ) -> LocatedSet {
        let tiers = self.tiers(query.family, environment);
        let names = usable_names(query.names);
        let chosen = query.override_path.and_then(|path| self.located_override(path).ok());
        let tiered = [&tiers.first, &tiers.second].into_iter().flat_map(|tier| {
            names
                .iter()
                .flat_map(move |name| tier.iter().filter_map(move |(dir, via)| found_in(dir, name, *via)))
        });
        // One entry per file: a PATH link and the keg it points into are the same tool.
        let mut seen = HashSet::new();
        let found = chosen
            .into_iter()
            .chain(tiered)
            .filter(|located| {
                seen.insert(std::fs::canonicalize(&located.path).unwrap_or_else(|_| located.path.clone()))
            })
            .collect();
        LocatedSet {
            found,
            searched: tiers.searched(),
        }
    }

    // Kept exactly as given, a missing or unrunnable override is an error, never a reason to look elsewhere.
    fn located_override(&self, path: &Path) -> Result<Located, LocateError> {
        let path = match self.home.as_deref() {
            Some(home) => environment::expand_tilde(path, home).unwrap_or_else(|| path.to_path_buf()),
            None => path.to_path_buf(),
        };
        if !path.is_absolute() || !launch::is_executable_file(&path) {
            return Err(LocateError::OverrideNotExecutable { path });
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Located {
            path,
            name,
            via: LocatedVia::Override,
        })
    }

    // The second tier skips a folder that is missing or already in the first, by its canonical path.
    fn tiers(&self, family: ToolFamily, environment: &Result<ResolvedEnvironment, EnvironmentError>) -> Tiers {
        let first = self.first_tier(environment);
        let mut seen: HashSet<PathBuf> = first
            .iter()
            .filter_map(|(dir, _)| std::fs::canonicalize(dir).ok())
            .collect();
        let second = self
            .second_tier(family)
            .into_iter()
            .filter(|dir| dir.is_dir())
            .filter(|dir| std::fs::canonicalize(dir).is_ok_and(|canonical| seen.insert(canonical)))
            .map(|dir| (dir, LocatedVia::Fallback))
            .collect();
        Tiers { first, second }
    }

    fn first_tier(&self, environment: &Result<ResolvedEnvironment, EnvironmentError>) -> Vec<(PathBuf, LocatedVia)> {
        if let Ok(environment) = environment {
            return environment
                .path_dirs()
                .into_iter()
                .enumerate()
                .map(|(index, dir)| (dir, LocatedVia::Path { index }))
                .collect();
        }
        let inherited = self.inherited_dirs().len();
        self.unresolved_dirs()
            .into_iter()
            .enumerate()
            .map(|(index, dir)| {
                let via = match index < inherited {
                    true => LocatedVia::Path { index },
                    false => LocatedVia::Fallback,
                };
                (dir, via)
            })
            .collect()
    }

    fn inherited_dirs(&self) -> Vec<PathBuf> {
        let entries = self
            .inherited_path
            .as_deref()
            .map(|path| std::env::split_paths(path).collect::<Vec<_>>())
            .unwrap_or_default();
        environment::absolute_dirs(entries, None)
    }

    fn unresolved_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = self.inherited_dirs();
        for dir in self.system.iter().cloned().chain(self.etc_paths()) {
            if dir.is_absolute() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        dirs
    }

    // /etc/paths, then each file in /etc/paths.d by name, as path_helper reads them on a Mac.
    fn etc_paths(&self) -> Vec<PathBuf> {
        if !cfg!(target_os = "macos") {
            return Vec::new();
        }
        let mut listed: Vec<PathBuf> = std::fs::read_dir(self.etc.join("paths.d"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        listed.sort();
        std::iter::once(self.etc.join("paths"))
            .chain(listed)
            .filter_map(|file| std::fs::read_to_string(file).ok())
            .flat_map(|text| {
                text.lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && !line.starts_with('#'))
                    .map(PathBuf::from)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn second_tier(&self, family: ToolFamily) -> Vec<PathBuf> {
        // A shell PATH without Homebrew's or the system's bin folders still finds what they hold, after the shell's own.
        let mut dirs = self.system.clone();
        for prefix in &self.homebrew {
            dirs.extend([prefix.join("bin"), prefix.join("sbin")]);
        }
        dirs.extend(self.home.iter().map(|home| home.join(".local/bin")));
        dirs.push(self.usr_local.join("mysql/bin"));
        dirs.push(self.applications.join("Postgres.app/Contents/Versions/latest/bin"));
        dirs.extend(self.home.iter().map(|home| home.join("google-cloud-sdk/bin")));
        for prefix in &self.homebrew {
            dirs.extend(keg_dirs(&prefix.join("opt"), family));
        }
        match family {
            ToolFamily::Postgres => {
                dirs.extend(versioned_dirs(
                    &self.applications.join("Postgres.app/Contents/Versions"),
                ));
                dirs.extend(versioned_dirs(&self.library.join("PostgreSQL")));
                dirs.extend(installer_dirs(&self.program_files, Some("PostgreSQL"), ""));
            }
            // MySQL's before MariaDB's, as the kegs are: a MariaDB folder also holds a mysql.exe.
            ToolFamily::MySql => {
                dirs.extend(installer_dirs(&self.program_files, Some("MySQL"), "MySQL Server "));
                dirs.extend(installer_dirs(&self.program_files, None, "MariaDB "));
            }
            ToolFamily::Node => dirs.extend(self.node_dirs()),
            ToolFamily::Dotnet => dirs.extend(self.home.iter().map(|home| home.join(".dotnet/tools"))),
            ToolFamily::Sqlite | ToolFamily::Mongo | ToolFamily::Other => {}
        }
        dirs
    }

    // Version managers whose shims or bins a shell that loads them lazily has not put on PATH yet.
    fn node_dirs(&self) -> Vec<PathBuf> {
        let Some(home) = &self.home else {
            return Vec::new();
        };
        let mut dirs = vec![home.join(".claude/local"), home.join(".claude/bin")];
        dirs.extend(nvm_dirs(&self.nvm.clone().unwrap_or_else(|| home.join(".nvm"))));
        dirs.push(home.join(".volta/bin"));
        let fnm_roots = match &self.fnm {
            Some(root) => vec![root.clone()],
            None => vec![
                home.join(".local/share/fnm"),
                home.join("Library/Application Support/fnm"),
                home.join(".fnm"),
            ],
        };
        dirs.extend(fnm_roots.into_iter().map(|root| root.join("aliases/default/bin")));
        dirs.extend(
            [".local/share/mise/shims", ".asdf/shims", ".bun/bin", ".npm-global/bin"].map(|dir| home.join(dir)),
        );
        dirs
    }
}

fn usable_names<'a>(names: &[&'a str]) -> Vec<&'a str> {
    names
        .iter()
        .copied()
        .filter(|name| !name.is_empty() && *name != "." && *name != ".." && !name.contains(['/', '\\', '\0']))
        .collect()
}

fn found_in(dir: &Path, name: &str, via: LocatedVia) -> Option<Located> {
    candidate_names(name).into_iter().find_map(|candidate| {
        let path = dir.join(candidate);
        launch::is_executable_file(&path).then(|| Located {
            path,
            name: name.to_owned(),
            via,
        })
    })
}

fn candidate_names(name: &str) -> Vec<String> {
    if cfg!(windows) && Path::new(name).extension().is_none() {
        return vec![name.to_owned(), format!("{name}.exe")];
    }
    vec![name.to_owned()]
}

fn keg_patterns(family: ToolFamily) -> &'static [&'static str] {
    match family {
        ToolFamily::Postgres => &["libpq", "libpq@", "postgresql@", "postgresql"],
        ToolFamily::MySql => &[
            "mysql-client",
            "mysql-client@",
            "mysql",
            "mysql@",
            "mariadb",
            "mariadb@",
        ],
        ToolFamily::Sqlite => &["sqlite"],
        ToolFamily::Mongo => &["mongodb-database-tools"],
        ToolFamily::Node | ToolFamily::Dotnet | ToolFamily::Other => &[],
    }
}

// Keg-only formulae are never linked onto PATH. A pattern ending in `@` stands for every version, newest first, so a
// new version needs no change here.
fn keg_dirs(opt: &Path, family: ToolFamily) -> Vec<PathBuf> {
    let patterns = keg_patterns(family);
    if patterns.is_empty() {
        return Vec::new();
    }
    let names = entry_names(opt);
    let mut dirs = Vec::new();
    for pattern in patterns {
        if pattern.ends_with('@') {
            let mut versions: Vec<(Vec<u64>, &String)> = names
                .iter()
                .filter_map(|name| {
                    let version = name.strip_prefix(pattern)?;
                    (!version.is_empty()).then(|| (version_key(version), name))
                })
                .collect();
            versions.sort_by(|left, right| right.cmp(left));
            dirs.extend(versions.into_iter().map(|(_, name)| opt.join(name).join("bin")));
        } else if names.iter().any(|name| name == pattern) {
            dirs.push(opt.join(pattern).join("bin"));
        }
    }
    dirs
}

// Folders named by a version number, as Postgres.app and the EDB installer lay them out, newest first.
fn versioned_dirs(root: &Path) -> Vec<PathBuf> {
    newest_first(versions_in(root, ""))
}

// `<root>\<parent>\<prefix><version>\bin` as the Windows installers lay them out, newest first over every root.
fn installer_dirs(roots: &[PathBuf], parent: Option<&str>, prefix: &str) -> Vec<PathBuf> {
    newest_first(
        roots
            .iter()
            .flat_map(|root| versions_in(&parent.map_or_else(|| root.clone(), |parent| root.join(parent)), prefix))
            .collect(),
    )
}

fn versions_in(root: &Path, prefix: &str) -> Vec<(Vec<u64>, String, PathBuf)> {
    entry_names(root)
        .into_iter()
        .filter_map(|name| {
            let version = name.strip_prefix(prefix)?;
            let key = version
                .starts_with(|first: char| first.is_ascii_digit())
                .then(|| version_key(version))?;
            let dir = root.join(&name).join("bin");
            Some((key, name, dir))
        })
        .collect()
}

// A version in two roots keeps the roots' order.
fn newest_first(mut versions: Vec<(Vec<u64>, String, PathBuf)>) -> Vec<PathBuf> {
    versions.sort_by(|left, right| (&right.0, &right.1).cmp(&(&left.0, &left.1)));
    versions.into_iter().map(|(_, _, dir)| dir).collect()
}

fn entry_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

// "17", "8.4", "10.11.2": each number in turn; a part that is not a number reads as 0.
fn version_key(text: &str) -> Vec<u64> {
    text.split(['.', '_', '-'])
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

// The version nvm's default alias names, as a new shell would use it, then the newest installed.
fn nvm_dirs(nvm: &Path) -> Vec<PathBuf> {
    let versions_root = nvm.join("versions/node");
    let installed = nvm_versions(&versions_root);
    let mut dirs: Vec<PathBuf> = Vec::new();
    for version in nvm_default(nvm, &installed).into_iter().chain(installed.first()) {
        let dir = versions_root.join(version).join("bin");
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

fn nvm_versions(root: &Path) -> Vec<String> {
    let mut versions: Vec<(Vec<u64>, String)> = entry_names(root)
        .into_iter()
        .filter_map(|name| {
            let key = name
                .strip_prefix('v')
                .filter(|number| number.starts_with(|first: char| first.is_ascii_digit()))
                .map(version_key)?;
            Some((key, name))
        })
        .collect();
    versions.sort_by(|left, right| right.cmp(left));
    versions.into_iter().map(|(_, name)| name).collect()
}

// An alias names a version, a prefix of one ("20"), node or stable, or another alias such as lts/*.
fn nvm_default<'a>(nvm: &Path, installed: &'a [String]) -> Option<&'a String> {
    let mut spec = read_nvm_alias(nvm, "default")?;
    for _ in 0..NVM_ALIAS_DEPTH {
        match spec.as_str() {
            "node" | "stable" => return installed.first(),
            "system" | "" => return None,
            _ => {}
        }
        if let Some(found) = matching_version(installed, &spec) {
            return Some(found);
        }
        spec = read_nvm_alias(nvm, &spec)?;
    }
    None
}

fn read_nvm_alias(nvm: &Path, name: &str) -> Option<String> {
    if name
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    let text = std::fs::read_to_string(nvm.join("alias").join(name)).ok()?;
    text.lines().next().map(|line| line.trim().to_owned())
}

fn matching_version<'a>(installed: &'a [String], spec: &str) -> Option<&'a String> {
    let wanted = spec.strip_prefix('v').unwrap_or(spec);
    if !wanted.starts_with(|first: char| first.is_ascii_digit()) {
        return None;
    }
    installed.iter().find(|name| {
        let number = name.strip_prefix('v').unwrap_or(name.as_str());
        number == wanted || number.strip_prefix(wanted).is_some_and(|rest| rest.starts_with('.'))
    })
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::Duration;

    use super::*;
    use crate::environment::{EnvironmentOrigin, LoginShell, ShellKind, ShellSource};

    struct Tree {
        root: tempfile::TempDir,
    }

    impl Tree {
        fn new() -> Self {
            Self {
                root: tempfile::tempdir().expect("a temp folder"),
            }
        }

        fn path(&self, relative: &str) -> PathBuf {
            self.root.path().join(relative)
        }

        fn file(&self, relative: &str, text: &str) -> PathBuf {
            let path = self.path(relative);
            fs::create_dir_all(path.parent().expect("a parent")).expect("its folders");
            fs::write(&path, text).expect("the file");
            path
        }

        fn tool(&self, relative: &str) -> PathBuf {
            let path = self.file(relative, "#!/bin/sh\n");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("an executable mode");
            path
        }

        fn roots(&self) -> Roots {
            Roots {
                home: Some(self.path("home")),
                homebrew: vec![self.path("brew")],
                nvm: None,
                fnm: None,
                applications: self.path("Applications"),
                library: self.path("Library"),
                usr_local: self.path("usr-local"),
                etc: self.path("etc"),
                system: Vec::new(),
                program_files: Vec::new(),
                inherited_path: None,
            }
        }

        // PATH entries under the tree, except a `~` entry, which stays as the shell wrote it.
        fn shell_path(&self, entries: &[&str], shell: &str) -> Result<ResolvedEnvironment, EnvironmentError> {
            let path = entries
                .iter()
                .map(|entry| match entry.starts_with('~') {
                    true => (*entry).to_owned(),
                    false => self.path(entry).display().to_string(),
                })
                .collect::<Vec<_>>()
                .join(":");
            let origin = EnvironmentOrigin::LoginShell(LoginShell {
                path: PathBuf::from(shell),
                kind: ShellKind::of(Path::new(shell)),
                source: ShellSource::Passwd,
            });
            Ok(ResolvedEnvironment::from_variables(
                [(OsString::from("PATH"), OsString::from(path))],
                origin,
                Some(self.path("home")),
            ))
        }
    }

    fn query<'a>(names: &'a [&'a str], family: ToolFamily) -> ToolQuery<'a> {
        ToolQuery {
            names,
            family,
            override_path: None,
        }
    }

    fn overridden<'a>(names: &'a [&'a str], path: &'a Path) -> ToolQuery<'a> {
        ToolQuery {
            names,
            family: ToolFamily::Postgres,
            override_path: Some(path),
        }
    }

    fn paths(set: LocatedSet) -> Vec<PathBuf> {
        set.found.into_iter().map(|located| located.path).collect()
    }

    #[test]
    fn a_keg_only_tool_off_path_is_found_in_its_keg() {
        let tree = Tree::new();
        let keg = tree.tool("brew/opt/mysql-client/bin/mysqldump");
        fs::create_dir_all(tree.path("bin")).expect("the PATH folder");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");

        let found = tree
            .roots()
            .locate(&query(&["mysqldump"], ToolFamily::MySql), &environment)
            .expect("the keg's tool");

        assert_eq!(found.path, keg);
        assert_eq!(found.via, LocatedVia::Fallback);
    }

    #[test]
    fn a_shell_path_without_homebrew_still_finds_homebrew_s_bin() {
        let tree = Tree::new();
        let brewed = tree.tool("brew/bin/cloudflared");
        fs::create_dir_all(tree.path("bin")).expect("the PATH folder");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");

        let found = tree
            .roots()
            .locate(&query(&["cloudflared"], ToolFamily::Other), &environment)
            .expect("Homebrew's tool");

        assert_eq!((found.path, found.via), (brewed, LocatedVia::Fallback));
    }

    #[test]
    fn a_tool_on_the_shell_s_path_beats_a_keg() {
        let tree = Tree::new();
        tree.tool("brew/opt/libpq/bin/pg_dump");
        let linked = tree.tool("bin/pg_dump");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");

        let found = tree
            .roots()
            .locate(&query(&["pg_dump"], ToolFamily::Postgres), &environment)
            .expect("the linked tool");

        assert_eq!(found.path, linked);
        assert_eq!(found.via, LocatedVia::Path { index: 0 });
    }

    #[test]
    fn the_shell_s_order_decides_and_the_first_name_wins_across_the_path() {
        let tree = Tree::new();
        tree.tool("a/mysqldump");
        let earlier = tree.tool("b/mysqldump");
        let preferred = tree.tool("a/mariadb-dump");
        let environment = tree.shell_path(&["b", "a"], "/bin/zsh");
        let roots = tree.roots();

        let by_order = roots
            .locate(&query(&["mysqldump"], ToolFamily::MySql), &environment)
            .expect("mysqldump");
        let by_name = roots
            .locate(&query(&["mariadb-dump", "mysqldump"], ToolFamily::MySql), &environment)
            .expect("mariadb-dump");

        assert_eq!((by_order.path, by_order.via), (earlier, LocatedVia::Path { index: 0 }));
        assert_eq!((by_name.path, by_name.via), (preferred, LocatedVia::Path { index: 1 }));
    }

    #[test]
    fn bash_finds_a_tool_in_a_tilde_folder_and_zsh_does_not() {
        let tree = Tree::new();
        let tool = tree.tool("home/sqlpackage/sqlpackage");
        let roots = tree.roots();
        let names = ["sqlpackage"];

        let bash = roots.locate(
            &query(&names, ToolFamily::Other),
            &tree.shell_path(&["~/sqlpackage"], "/bin/bash"),
        );
        let zsh = roots.locate(
            &query(&names, ToolFamily::Other),
            &tree.shell_path(&["~/sqlpackage"], "/bin/zsh"),
        );

        assert_eq!(bash.map(|found| found.path), Ok(tool));
        assert_eq!(zsh.map_err(|error| error.code()), Err("tool.not_found"));
    }

    #[test]
    fn nvm_s_default_alias_comes_before_the_newest_version() {
        let tree = Tree::new();
        let default = tree.tool("home/.nvm/versions/node/v20.11.0/bin/agent");
        let newest = tree.tool("home/.nvm/versions/node/v22.1.0/bin/agent");
        tree.file("home/.nvm/alias/default", "20\n");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");

        let found = tree
            .roots()
            .locate_all(&query(&["agent"], ToolFamily::Node), &environment);

        assert_eq!(paths(found), vec![default, newest]);
    }

    #[test]
    fn an_lts_alias_is_followed_to_its_version() {
        let tree = Tree::new();
        let lts = tree.tool("home/.nvm/versions/node/v18.20.4/bin/agent");
        tree.tool("home/.nvm/versions/node/v22.1.0/bin/agent");
        tree.file("home/.nvm/alias/default", "lts/*\n");
        tree.file("home/.nvm/alias/lts/*", "lts/hydrogen\n");
        tree.file("home/.nvm/alias/lts/hydrogen", "v18.20.4\n");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");

        let found = tree
            .roots()
            .locate(&query(&["agent"], ToolFamily::Node), &environment)
            .expect("the LTS version");

        assert_eq!(found.path, lts);
    }

    #[test]
    fn without_an_alias_the_numerically_newest_node_is_used() {
        let tree = Tree::new();
        tree.tool("home/.nvm/versions/node/v9.1.0/bin/agent");
        let newest = tree.tool("home/.nvm/versions/node/v10.0.0/bin/agent");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");

        let found = tree
            .roots()
            .locate(&query(&["agent"], ToolFamily::Node), &environment)
            .expect("the newest version");

        assert_eq!(found.path, newest);
    }

    #[test]
    fn kegs_come_newest_version_first() {
        let tree = Tree::new();
        let libpq = tree.tool("brew/opt/libpq/bin/pg_dump");
        let libpq_sixteen = tree.tool("brew/opt/libpq@16/bin/pg_dump");
        let libpq_seventeen = tree.tool("brew/opt/libpq@17/bin/pg_dump");
        let fifteen = tree.tool("brew/opt/postgresql@15/bin/pg_dump");
        let seventeen = tree.tool("brew/opt/postgresql@17/bin/pg_dump");
        let sixteen = tree.tool("brew/opt/postgresql@16/bin/pg_dump");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");

        let found = tree
            .roots()
            .locate_all(&query(&["pg_dump"], ToolFamily::Postgres), &environment);

        assert_eq!(
            paths(found),
            vec![libpq, libpq_seventeen, libpq_sixteen, seventeen, sixteen, fifteen]
        );
    }

    #[test]
    fn a_path_link_into_a_keg_is_listed_once_as_the_path_hit() {
        let tree = Tree::new();
        let keg = tree.tool("brew/opt/postgresql@17/bin/pg_dump");
        fs::create_dir_all(tree.path("bin")).expect("the PATH folder");
        symlink(&keg, tree.path("bin/pg_dump")).expect("the link");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");

        let found = tree
            .roots()
            .locate_all(&query(&["pg_dump"], ToolFamily::Postgres), &environment);

        assert_eq!(found.found.len(), 1);
        assert_eq!(found.found[0].path, tree.path("bin/pg_dump"));
        assert_eq!(found.found[0].via, LocatedVia::Path { index: 0 });
    }

    #[test]
    fn an_override_is_used_as_given_and_never_falls_through() {
        let tree = Tree::new();
        let custom = tree.tool("home/tools/pg_dump");
        tree.tool("bin/pg_dump");
        tree.file("home/notes.txt", "not a tool");
        let environment = tree.shell_path(&["bin"], "/bin/zsh");
        let roots = tree.roots();
        let names = ["pg_dump"];

        let used = roots.locate(&overridden(&names, Path::new("~/tools/pg_dump")), &environment);
        let refused = roots.locate(&overridden(&names, Path::new("~/notes.txt")), &environment);

        assert_eq!(
            used,
            Ok(Located {
                path: custom,
                name: "pg_dump".to_owned(),
                via: LocatedVia::Override,
            })
        );
        assert_eq!(
            refused.map_err(|error| error.code()),
            Err("tool.override_not_executable")
        );
    }

    #[test]
    fn a_miss_names_each_folder_searched_and_why_the_shell_was_not_read() {
        let tree = Tree::new();
        let keg = tree.tool("brew/opt/mysql-client/bin/mysql");
        let mut roots = tree.roots();
        roots.inherited_path = Some(tree.path("inherited").into_os_string());
        let environment = Err(EnvironmentError::TimedOut {
            shell: PathBuf::from("/bin/zsh"),
            after: Duration::from_secs(10),
        });

        let Err(LocateError::NotFound {
            names,
            searched,
            environment_code,
        }) = roots.locate(&query(&["mysqldump"], ToolFamily::MySql), &environment)
        else {
            panic!("mysqldump is nowhere in the tree");
        };

        assert_eq!(names, vec!["mysqldump".to_owned()]);
        assert_eq!(searched.first(), Some(&tree.path("inherited")));
        assert!(searched.contains(&keg.parent().expect("the keg's bin").to_path_buf()));
        assert_eq!(environment_code, Some("shell_env.timed_out"));
    }

    #[test]
    fn unusable_names_are_never_joined_to_a_folder() {
        assert_eq!(
            usable_names(&["", ".", "..", "../ssh", "a/b", "nul\0", "psql"]),
            vec!["psql"]
        );
    }
}

#[cfg(test)]
mod installer_tests {
    use std::fs;

    use super::*;
    use crate::environment::EnvironmentOrigin;

    struct Tree {
        root: tempfile::TempDir,
    }

    impl Tree {
        fn new() -> Self {
            Self {
                root: tempfile::tempdir().expect("a temp folder"),
            }
        }

        fn path(&self, relative: &str) -> PathBuf {
            relative
                .split('/')
                .fold(self.root.path().to_path_buf(), |path, part| path.join(part))
        }

        fn tool(&self, relative: &str) -> PathBuf {
            let path = self.path(relative);
            fs::create_dir_all(path.parent().expect("a parent")).expect("its folders");
            fs::write(&path, "").expect("the file");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("an executable mode");
            }
            path
        }

        fn roots(&self, program_files: &[&str]) -> Roots {
            Roots {
                home: None,
                homebrew: Vec::new(),
                nvm: None,
                fnm: None,
                applications: self.path("Applications"),
                library: self.path("Library"),
                usr_local: self.path("usr-local"),
                etc: self.path("etc"),
                system: Vec::new(),
                program_files: program_files.iter().map(|root| self.path(root)).collect(),
                inherited_path: None,
            }
        }

        fn path_of(&self, entries: &[&str]) -> Result<ResolvedEnvironment, EnvironmentError> {
            let path = std::env::join_paths(entries.iter().map(|entry| self.path(entry))).expect("a PATH");
            Ok(ResolvedEnvironment::from_variables(
                [(OsString::from("PATH"), path)],
                EnvironmentOrigin::Inherited,
                None,
            ))
        }
    }

    fn query<'a>(names: &'a [&'a str], family: ToolFamily) -> ToolQuery<'a> {
        ToolQuery {
            names,
            family,
            override_path: None,
        }
    }

    fn found(set: LocatedSet) -> Vec<(PathBuf, LocatedVia)> {
        set.found
            .into_iter()
            .map(|located| (located.path, located.via))
            .collect()
    }

    #[test]
    fn postgres_installer_folders_come_after_path_newest_version_first() {
        let tree = Tree::new();
        let on_path = tree.tool("bin/psql.exe");
        let nine = tree.tool("Program Files/PostgreSQL/9.6/bin/psql.exe");
        let seventeen = tree.tool("Program Files/PostgreSQL/17/bin/psql.exe");
        let sixteen = tree.tool("Program Files/PostgreSQL/16/bin/psql.exe");
        tree.tool("Program Files/PostgreSQL/pgAdmin 4/bin/psql.exe");
        let environment = tree.path_of(&["bin"]);

        let set = tree
            .roots(&["Program Files"])
            .locate_all(&query(&["psql.exe"], ToolFamily::Postgres), &environment);

        assert_eq!(
            found(set),
            vec![
                (on_path, LocatedVia::Path { index: 0 }),
                (seventeen, LocatedVia::Fallback),
                (sixteen, LocatedVia::Fallback),
                (nine, LocatedVia::Fallback),
            ]
        );
    }

    #[test]
    fn psql_off_path_is_found_in_the_newest_installer_folder() {
        let tree = Tree::new();
        tree.tool("Program Files/PostgreSQL/16/bin/psql.exe");
        let seventeen = tree.tool("Program Files/PostgreSQL/17/bin/psql.exe");
        fs::create_dir_all(tree.path("bin")).expect("the PATH folder");
        let environment = tree.path_of(&["bin"]);

        let located = tree
            .roots(&["Program Files"])
            .locate(&query(&["psql.exe"], ToolFamily::Postgres), &environment)
            .expect("the installer's psql");

        assert_eq!((located.path, located.via), (seventeen, LocatedVia::Fallback));
    }

    #[test]
    fn mysql_server_folders_come_before_mariadb_s_each_newest_first() {
        let tree = Tree::new();
        let mysql_eight = tree.tool("Program Files/MySQL/MySQL Server 8.0/bin/mysql.exe");
        let mysql_nine = tree.tool("Program Files/MySQL/MySQL Server 9.1/bin/mysql.exe");
        let mysql_eight_four = tree.tool("Program Files/MySQL/MySQL Server 8.4/bin/mysql.exe");
        tree.tool("Program Files/MySQL/MySQL Router 9.1/bin/mysql.exe");
        let mariadb_ten = tree.tool("Program Files/MariaDB 10.11/bin/mysql.exe");
        let mariadb_eleven = tree.tool("Program Files/MariaDB 11.4/bin/mysql.exe");
        tree.tool("Program Files/MariaDB Connector C 64-bit/bin/mysql.exe");
        let environment = tree.path_of(&[]);

        let set = tree
            .roots(&["Program Files"])
            .locate_all(&query(&["mysql.exe"], ToolFamily::MySql), &environment);

        let paths: Vec<PathBuf> = found(set).into_iter().map(|(path, _)| path).collect();
        assert_eq!(
            paths,
            vec![mysql_nine, mysql_eight_four, mysql_eight, mariadb_eleven, mariadb_ten]
        );
    }

    #[test]
    fn the_first_name_wins_across_the_installer_folders() {
        let tree = Tree::new();
        tree.tool("Program Files/MySQL/MySQL Server 8.4/bin/mysql.exe");
        let mariadb = tree.tool("Program Files/MariaDB 11.4/bin/mariadb.exe");
        tree.tool("Program Files/MariaDB 11.4/bin/mysql.exe");
        let environment = tree.path_of(&[]);

        let located = tree
            .roots(&["Program Files"])
            .locate(&query(&["mariadb.exe", "mysql.exe"], ToolFamily::MySql), &environment)
            .expect("mariadb");

        assert_eq!(located.path, mariadb);
    }

    #[test]
    fn the_newest_version_wins_across_both_program_files_folders() {
        let tree = Tree::new();
        let old = tree.tool("Program Files (x86)/PostgreSQL/9.6/bin/psql.exe");
        let new = tree.tool("Program Files/PostgreSQL/17/bin/psql.exe");
        let environment = tree.path_of(&[]);

        let set = tree
            .roots(&["Program Files (x86)", "Program Files"])
            .locate_all(&query(&["psql.exe"], ToolFamily::Postgres), &environment);

        let paths: Vec<PathBuf> = found(set).into_iter().map(|(path, _)| path).collect();
        assert_eq!(paths, vec![new, old]);
    }

    #[test]
    fn installer_folders_are_only_searched_for_their_own_family() {
        let tree = Tree::new();
        tree.tool("Program Files/PostgreSQL/17/bin/mysql.exe");
        tree.tool("Program Files/MySQL/MySQL Server 8.4/bin/psql.exe");
        let environment = tree.path_of(&[]);
        let roots = tree.roots(&["Program Files"]);

        let mysql = roots.locate(&query(&["mysql.exe"], ToolFamily::MySql), &environment);
        let psql = roots.locate(&query(&["psql.exe"], ToolFamily::Postgres), &environment);

        assert_eq!(mysql.map_err(|error| error.code()), Err("tool.not_found"));
        assert_eq!(psql.map_err(|error| error.code()), Err("tool.not_found"));
    }

    #[cfg(windows)]
    #[test]
    fn program_files_is_read_first_and_each_folder_once() {
        let roots = Roots::system(None).program_files;

        let first = std::env::var_os("ProgramFiles").map(PathBuf::from);
        assert_eq!(roots.first(), first.as_ref());
        let unique: HashSet<&PathBuf> = roots.iter().collect();
        assert_eq!(unique.len(), roots.len(), "{roots:?}");
    }
}
