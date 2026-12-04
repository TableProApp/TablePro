// The organization's managed values, read from `policy.json` under the rules of core ADRs 0044 (App configuration)
// and 0055, which this host turns into the core's `ManagedPolicy`.

use std::io::Read as _;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use rustix::fs::{FileType, Mode, OFlags};
use rustix::io::Errno;
use serde::Deserialize;
use serde_json::Value;
use tablepro_account::{ManagedPolicy, PolicyValues};

pub const POLICY_FILE: &str = "policy.json";
pub const HOST_POLICY_DIR: &str = "/etc/tablepro";
// Where Flatpak mounts the `app.tablepro.TablePro.Policy` extension.
pub const FLATPAK_POLICY_DIR: &str = "/app/etc/tablepro";
const EXTENSION: &str = "app.tablepro.TablePro.Policy";
const MOUNTINFO: &str = "/proc/self/mountinfo";
// The host folder 0044 has the administrator link the system extension to.
const LINKED_FOLDER: &str = "/etc/tablepro";
const FLATPAK_INFO: &str = "/.flatpak-info";
// A policy is a handful of keys; a file past this is not one.
const POLICY_LIMIT: u64 = 64 * 1024;
// The code the core logs a value it skips under, so a refused key and a skipped one read the same in a log.
const POLICY_IGNORED: &str = "account.policy_ignored";

// Who may own the folder and the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Is(u32),
    // A root-owned file shows as the overflow uid inside the sandbox, so the only owner Flatpak can rule out is the
    // person, whose own copy under $XDG_DATA_HOME would hide the system extension.
    IsNot(u32),
}

impl Owner {
    fn allows(self, uid: u32) -> bool {
        match self {
            Self::Is(owner) => uid == owner,
            Self::IsNot(person) => uid != person,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyLocation {
    pub dir: PathBuf,
    pub owner: Owner,
    // Inside Flatpak, the mount table that says where the folder came from. Flatpak mounts a person's own copy of the
    // extension in place of the system one, and hides their copies from the sandbox, so a copy that links to a
    // root-owned folder with no policy would otherwise pass every check as no policy at all.
    pub mounts: Option<PathBuf>,
}

impl PolicyLocation {
    pub fn for_this_build() -> Self {
        if !Path::new(FLATPAK_INFO).exists() {
            return Self::host();
        }
        Self::flatpak(rustix::process::getuid().as_raw())
    }

    pub fn host() -> Self {
        Self {
            dir: PathBuf::from(HOST_POLICY_DIR),
            owner: Owner::Is(0),
            mounts: None,
        }
    }

    pub fn flatpak(person: u32) -> Self {
        Self {
            dir: PathBuf::from(FLATPAK_POLICY_DIR),
            owner: Owner::IsNot(person),
            mounts: Some(PathBuf::from(MOUNTINFO)),
        }
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join(POLICY_FILE)
    }

    pub fn read(&self) -> PolicyFile {
        match self.read_text() {
            Ok(None) => PolicyFile::Absent,
            // A struct deserializes from a JSON array too, so the top level is checked to be an object.
            Ok(Some(text)) if text.trim_ascii_start().first() != Some(&b'{') => {
                PolicyFile::Refused(PolicyRefusal::Unreadable("the top level is not an object".to_owned()))
            }
            Ok(Some(text)) => match serde_json::from_slice::<Keys>(&text) {
                Ok(keys) => PolicyFile::Read(keys.values()),
                Err(error) => PolicyFile::Refused(PolicyRefusal::Unreadable(error.to_string())),
            },
            Err(refusal) => PolicyFile::Refused(refusal),
        }
    }

    fn read_text(&self) -> Result<Option<Vec<u8>>, PolicyRefusal> {
        if let Some(mounts) = &self.mounts {
            let table = std::fs::read_to_string(mounts)
                .map_err(|error| PolicyRefusal::Open(mounts.clone(), error.to_string()))?;
            // Nothing mounted is the build's own empty folder, which a person's own installation owns: no extension, so
            // no policy, whoever owns it.
            match mounted_from(&table, &self.dir) {
                None => return Ok(None),
                Some(source) if !trusted_source(&source) => return Err(PolicyRefusal::Source(source)),
                Some(_) => {}
            }
        }
        let dir = match rustix::fs::open(
            &self.dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(dir) => dir,
            Err(Errno::NOENT) => return Ok(None),
            Err(error) => return Err(PolicyRefusal::Open(self.dir.clone(), error.to_string())),
        };
        self.check(&dir, &self.dir, FileType::Directory)?;
        // Non-blocking, so a FIFO in its place fails the file check instead of waiting for a writer.
        let file = match rustix::fs::openat(
            &dir,
            POLICY_FILE,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
            Mode::empty(),
        ) {
            Ok(file) => file,
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP) => return Err(PolicyRefusal::Link(self.file())),
            Err(error) => return Err(PolicyRefusal::Open(self.file(), error.to_string())),
        };
        self.check(&file, &self.file(), FileType::RegularFile)?;
        let mut text = Vec::new();
        std::fs::File::from(file)
            .take(POLICY_LIMIT + 1)
            .read_to_end(&mut text)
            .map_err(|error| PolicyRefusal::Open(self.file(), error.to_string()))?;
        if text.len() as u64 > POLICY_LIMIT {
            return Err(PolicyRefusal::TooLarge(self.file()));
        }
        Ok(Some(text))
    }

    // Checked on what was opened, so a path swapped after the check cannot pass it.
    fn check(&self, opened: &OwnedFd, path: &Path, kind: FileType) -> Result<(), PolicyRefusal> {
        let stat =
            rustix::fs::fstat(opened).map_err(|error| PolicyRefusal::Open(path.to_owned(), error.to_string()))?;
        if FileType::from_raw_mode(stat.st_mode) != kind {
            return Err(PolicyRefusal::NotAFile(path.to_owned()));
        }
        if !self.owner.allows(stat.st_uid) {
            return Err(PolicyRefusal::Owner(path.to_owned(), stat.st_uid));
        }
        let writable = Mode::from_raw_mode(stat.st_mode) & (Mode::WGRP | Mode::WOTH);
        if !writable.is_empty() {
            return Err(PolicyRefusal::Writable(path.to_owned()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyFile {
    Absent,
    Read(PolicyValues),
    Refused(PolicyRefusal),
}

impl PolicyFile {
    // Logs why a refused source is refused, since the app shows only that the policy could not be read.
    pub fn into_policy(self) -> ManagedPolicy {
        match self {
            Self::Absent => ManagedPolicy::default(),
            Self::Read(values) => ManagedPolicy::Values(values),
            Self::Refused(refusal) => {
                tracing::error!(
                    code = "account.policy_refused",
                    reason = refusal.reason(),
                    %refusal,
                    "the organization's policy file is refused, so everything it could withhold is withheld"
                );
                ManagedPolicy::Refused
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyRefusal {
    #[error("{path} could not be opened: {detail}", path = .0.display(), detail = .1)]
    Open(PathBuf, String),
    #[error("{} is a symbolic link", .0.display())]
    Link(PathBuf),
    #[error("{} is not of the kind a policy needs", .0.display())]
    NotAFile(PathBuf),
    #[error("{path} is owned by uid {uid}", path = .0.display(), uid = .1)]
    Owner(PathBuf, u32),
    #[error("{} is writable by its group or others", .0.display())]
    Writable(PathBuf),
    #[error("{} is larger than a policy", .0.display())]
    TooLarge(PathBuf),
    #[error("the policy folder is mounted from {0}, not from {linked} or a system copy of the extension", linked = LINKED_FOLDER)]
    Source(String),
    #[error("the policy file is not a JSON object of policy keys: {0}")]
    Unreadable(String),
}

impl PolicyRefusal {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Open(..) => "open",
            Self::Link(_) => "link",
            Self::NotAFile(_) => "kind",
            Self::Owner(..) => "owner",
            Self::Writable(_) => "mode",
            Self::TooLarge(_) => "size",
            Self::Source(_) => "source",
            Self::Unreadable(_) => "parse",
        }
    }
}

// The root, within its file system, of the last mount at `point`. A person's own extension links to a folder of their
// choosing, which shows here; the system extension shows the folder the administrator linked it to, or itself.
fn mounted_from(table: &str, point: &Path) -> Option<String> {
    table.lines().rev().find_map(|line| {
        let mut fields = line.split(' ');
        let root = fields.nth(3)?;
        let at = fields.next()?;
        (Path::new(&unescape(at)) == point).then(|| unescape(root))
    })
}

// The linked host folder, or a system extension's own `<arch>/1`. Any other folder inside the extension's tree, such
// as `<arch>` itself, holds no policy and would read as none.
fn trusted_source(root: &str) -> bool {
    if root == LINKED_FOLDER {
        return true;
    }
    let Some((_, inside)) = root.split_once(&format!("/flatpak/extension/{EXTENSION}/")) else {
        return false;
    };
    matches!(inside.split('/').collect::<Vec<_>>().as_slice(), [arch, "1"] if !arch.is_empty())
}

// proc(5) writes a space, tab, newline and backslash in a path as three octal digits after a backslash.
fn unescape(field: &str) -> String {
    let mut text = String::with_capacity(field.len());
    let mut rest = field;
    while let Some(at) = rest.find('\\') {
        text.push_str(&rest[..at]);
        let digits = rest.get(at + 1..at + 4);
        match digits.and_then(|digits| u8::from_str_radix(digits, 8).ok()) {
            Some(byte) => {
                text.push(char::from(byte));
                rest = &rest[at + 4..];
            }
            None => {
                text.push('\\');
                rest = &rest[at + 1..];
            }
        }
    }
    text.push_str(rest);
    text
}

// The keys of 0055's table that apply on Linux, each held as sent so a value of the wrong type is skipped and logged
// rather than refusing the file. A key that does not apply here, or an unknown one, is left alone.
#[derive(Deserialize)]
struct Keys {
    #[serde(rename = "AccountServerURL")]
    account_server_url: Option<Value>,
    #[serde(rename = "AllowOtherAccountServers")]
    allow_other_account_servers: Option<Value>,
    #[serde(rename = "PersonalSyncProvider")]
    personal_sync_provider: Option<Value>,
    #[serde(rename = "UsageDataAllowed")]
    usage_data_allowed: Option<Value>,
    #[serde(rename = "UpdateChecksAllowed")]
    update_checks_allowed: Option<Value>,
}

impl Keys {
    fn values(self) -> PolicyValues {
        PolicyValues {
            account_server_url: text("AccountServerURL", self.account_server_url),
            allow_other_account_servers: switch("AllowOtherAccountServers", self.allow_other_account_servers),
            personal_sync_provider: list("PersonalSyncProvider", self.personal_sync_provider),
            usage_data_allowed: switch("UsageDataAllowed", self.usage_data_allowed),
            plugin_catalog_allowed: None,
            update_checks_allowed: switch("UpdateChecksAllowed", self.update_checks_allowed),
            icloud_sync_allowed: None,
        }
    }
}

fn skipped(key: &str, wanted: &str) {
    tracing::warn!(
        code = POLICY_IGNORED,
        key,
        wanted,
        "a policy value of another type counts as absent"
    );
}

fn text(key: &str, value: Option<Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text),
        _ => {
            skipped(key, "string");
            None
        }
    }
}

fn switch(key: &str, value: Option<Value>) -> Option<bool> {
    match value? {
        Value::Bool(on) => Some(on),
        _ => {
            skipped(key, "boolean");
            None
        }
    }
}

// An entry that is not a string is the host's to skip (0055, PersonalSyncProvider); the core skips unknown names.
fn list(key: &str, value: Option<Value>) -> Option<Vec<String>> {
    match value? {
        Value::Array(entries) => Some(
            entries
                .into_iter()
                .filter_map(|entry| match entry {
                    Value::String(name) => Some(name),
                    _ => {
                        skipped(key, "string entry");
                        None
                    }
                })
                .collect(),
        ),
        _ => {
            skipped(key, "list of strings");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    fn me() -> u32 {
        rustix::process::getuid().as_raw()
    }

    // A folder this test owns, read under a rule that names the test's own uid as the one owner allowed.
    fn folder(text: Option<&str>) -> (tempfile::TempDir, PolicyLocation) {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("tablepro");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        if let Some(text) = text {
            let file = dir.join(POLICY_FILE);
            std::fs::write(&file, text).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let location = PolicyLocation {
            dir,
            owner: Owner::Is(me()),
            mounts: None,
        };
        (temp, location)
    }

    fn refusal(location: &PolicyLocation) -> &'static str {
        match location.read() {
            PolicyFile::Refused(refusal) => refusal.reason(),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn the_host_reads_etc_tablepro_owned_by_root_and_flatpak_the_extension_owned_by_anyone_but_the_person() {
        assert_eq!(PolicyLocation::host().file(), Path::new("/etc/tablepro/policy.json"));
        assert_eq!(PolicyLocation::host().owner, Owner::Is(0));
        let flatpak = PolicyLocation::flatpak(1000);
        assert_eq!(flatpak.file(), Path::new("/app/etc/tablepro/policy.json"));
        assert_eq!(flatpak.mounts.as_deref(), Some(Path::new("/proc/self/mountinfo")));
        assert!(flatpak.owner.allows(65534));
        assert!(!flatpak.owner.allows(1000));
    }

    #[test]
    fn no_folder_and_no_file_are_both_absence() {
        let temp = tempfile::tempdir().unwrap();
        let missing = PolicyLocation {
            dir: temp.path().join("tablepro"),
            owner: Owner::Is(me()),
            mounts: None,
        };
        assert_eq!(missing.read(), PolicyFile::Absent);
        let (_temp, empty) = folder(None);
        assert_eq!(empty.read(), PolicyFile::Absent);
        assert_eq!(PolicyFile::Absent.into_policy(), ManagedPolicy::default());
    }

    #[test]
    fn every_linux_key_is_read_with_its_type() {
        let (_temp, location) = folder(Some(
            r#"{
                "AccountServerURL": "https://tablepro.example.com",
                "AllowOtherAccountServers": false,
                "PersonalSyncProvider": ["tablepro-sync", "off"],
                "UsageDataAllowed": false,
                "UpdateChecksAllowed": true,
                "ICloudSyncAllowed": false,
                "PluginCatalogAllowed": false,
                "SomethingNew": 1
            }"#,
        ));
        let expected = PolicyValues {
            account_server_url: Some("https://tablepro.example.com".to_owned()),
            allow_other_account_servers: Some(false),
            personal_sync_provider: Some(vec!["tablepro-sync".to_owned(), "off".to_owned()]),
            usage_data_allowed: Some(false),
            update_checks_allowed: Some(true),
            ..PolicyValues::default()
        };
        assert_eq!(location.read(), PolicyFile::Read(expected));
    }

    #[test]
    fn a_value_of_another_type_is_absent_and_a_list_drops_entries_that_are_not_strings() {
        let (_temp, location) = folder(Some(
            r#"{
                "AccountServerURL": 42,
                "AllowOtherAccountServers": "false",
                "PersonalSyncProvider": ["off", 1, null, "tablepro-sync"],
                "UsageDataAllowed": 0
            }"#,
        ));
        let expected = PolicyValues {
            personal_sync_provider: Some(vec!["off".to_owned(), "tablepro-sync".to_owned()]),
            ..PolicyValues::default()
        };
        assert_eq!(location.read(), PolicyFile::Read(expected));
        let (_temp, location) = folder(Some(r#"{"PersonalSyncProvider": "off"}"#));
        assert_eq!(location.read(), PolicyFile::Read(PolicyValues::default()));
    }

    #[test]
    fn a_file_that_does_not_parse_or_is_not_an_object_is_refused_not_absent() {
        for text in [
            "{",
            "[null, null, null, null, false]",
            "\"policy\"",
            "",
            r#"{"UsageDataAllowed": false, "UsageDataAllowed": true}"#,
        ] {
            let (_temp, location) = folder(Some(text));
            assert_eq!(refusal(&location), "parse", "{text:?}");
        }
        let (_temp, location) = folder(Some("{}"));
        assert_eq!(location.read().into_policy(), ManagedPolicy::default());
        let (_temp, location) = folder(Some("{"));
        assert_eq!(location.read().into_policy(), ManagedPolicy::Refused);
    }

    #[test]
    fn a_file_or_folder_others_could_write_is_refused() {
        let (_temp, location) = folder(Some("{}"));
        std::fs::set_permissions(location.file(), std::fs::Permissions::from_mode(0o664)).unwrap();
        assert_eq!(refusal(&location), "mode");
        std::fs::set_permissions(location.file(), std::fs::Permissions::from_mode(0o646)).unwrap();
        assert_eq!(refusal(&location), "mode");
        std::fs::set_permissions(location.file(), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&location.dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(refusal(&location), "mode");
    }

    #[test]
    fn an_owner_the_rule_does_not_allow_is_refused() {
        let (_temp, host) = folder(Some("{}"));
        let not_mine = PolicyLocation {
            owner: Owner::Is(me() + 1),
            ..host.clone()
        };
        assert_eq!(refusal(&not_mine), "owner");
        // The person's own copy, as one under $XDG_DATA_HOME/flatpak/extension that hides the system extension.
        let person = PolicyLocation {
            owner: Owner::IsNot(me()),
            ..host
        };
        assert_eq!(refusal(&person), "owner");
    }

    #[test]
    fn a_policy_file_that_is_a_symbolic_link_or_a_folder_is_refused() {
        let (temp, location) = folder(None);
        let elsewhere = temp.path().join("elsewhere.json");
        std::fs::write(&elsewhere, "{}").unwrap();
        std::os::unix::fs::symlink(&elsewhere, location.file()).unwrap();
        assert_eq!(refusal(&location), "link");
        std::fs::remove_file(location.file()).unwrap();
        std::fs::create_dir(location.file()).unwrap();
        std::fs::set_permissions(location.file(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(refusal(&location), "kind");
    }

    fn mount_line(root: &str, point: &Path) -> String {
        format!(
            "812 790 8:2 {root} {} ro,nosuid,nodev,relatime - ext4 /dev/sda2 rw\n",
            point.display()
        )
    }

    // The person links their own extension to a root-owned folder with no policy.json in it, such as /usr/share.
    #[test]
    fn inside_flatpak_only_the_linked_host_folder_or_a_system_extension_is_trusted() {
        let (temp, mounted) = folder(Some("{}"));
        let table = temp.path().join("mountinfo");
        let location = PolicyLocation {
            mounts: Some(table.clone()),
            ..mounted
        };
        let other = "799 790 0:40 / /proc rw - proc proc rw\n";
        std::fs::write(&table, other).unwrap();
        assert_eq!(location.read(), PolicyFile::Absent, "nothing mounted");
        for root in [
            "/etc/tablepro",
            "/var/lib/flatpak/extension/app.tablepro.TablePro.Policy/x86_64/1",
            "/lib/flatpak/extension/app.tablepro.TablePro.Policy/aarch64/1",
        ] {
            std::fs::write(&table, format!("{other}{}", mount_line(root, &location.dir))).unwrap();
            assert_eq!(location.read(), PolicyFile::Read(PolicyValues::default()), "{root}");
        }
        for root in [
            "/usr/share",
            "/home/ada/policy",
            "/",
            "/var/lib/flatpak/extension/app.tablepro.TablePro.Policy/x86_64",
            "/var/lib/flatpak/extension/app.tablepro.TablePro.Policy/x86_64/1/sub",
            "/var/lib/flatpak/extension/app.tablepro.TablePro.Policy",
        ] {
            std::fs::write(&table, mount_line(root, &location.dir)).unwrap();
            assert_eq!(refusal(&location), "source", "{root}");
        }
        // A later mount over the same point is the one the app reads.
        let stacked = format!(
            "{}{}",
            mount_line("/etc/tablepro", &location.dir),
            mount_line("/usr/share", &location.dir)
        );
        std::fs::write(&table, stacked).unwrap();
        assert_eq!(refusal(&location), "source");
    }

    // A person's own installation owns the build's empty mount point.
    #[test]
    fn with_nothing_mounted_a_folder_the_person_owns_is_no_policy_not_a_refusal() {
        let (temp, mounted) = folder(Some("{}"));
        let table = temp.path().join("mountinfo");
        std::fs::write(&table, "799 790 0:40 / /proc rw - proc proc rw\n").unwrap();
        let location = PolicyLocation {
            owner: Owner::IsNot(me()),
            mounts: Some(table),
            ..mounted
        };
        assert_eq!(location.read(), PolicyFile::Absent);
    }

    #[test]
    fn a_mount_path_with_a_space_reads_as_proc_writes_it() {
        let table = "812 790 8:2 /etc/table\\040pro /app/etc/tablepro ro - ext4 /dev/sda2 rw\n";
        assert_eq!(
            mounted_from(table, Path::new("/app/etc/tablepro")).as_deref(),
            Some("/etc/table pro")
        );
    }

    #[test]
    fn a_fifo_in_place_of_the_file_is_refused_without_waiting_for_a_writer() {
        let (_temp, location) = folder(None);
        rustix::fs::mknodat(
            rustix::fs::CWD,
            location.file(),
            FileType::Fifo,
            Mode::from_raw_mode(0o644),
            0,
        )
        .unwrap();
        assert_eq!(refusal(&location), "kind");
    }

    #[test]
    fn a_file_larger_than_a_policy_is_refused() {
        let padding = " ".repeat(usize::try_from(POLICY_LIMIT).unwrap());
        let (_temp, location) = folder(Some(&format!("{{{padding}}}")));
        assert_eq!(refusal(&location), "size");
    }
}
