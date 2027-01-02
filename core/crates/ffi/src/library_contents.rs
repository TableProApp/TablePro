use std::collections::HashMap;
use std::time::SystemTime;

use chrono::DateTime;
use tablepro_core::{AuthMode, ExternalAccess, NetworkOptions};
use tablepro_records::cloudkit::library::{icon_for_symbol, symbol_for_icon};
use tablepro_storage::{
    ConnectionDetails, ConnectionGroup, ConnectionGroupName, ConnectionList, ConnectionProject, ConnectionTag,
    ConnectionTagName, CredentialPassword, CredentialProfile, DeviceOnly, EngineNames, LibraryWrite, NamedServer,
    SavedConnection, SshProfile, StorageError,
};
use uuid::Uuid;

use crate::drivers::AuthModeTag;
use crate::error::CoreError;
use crate::library::{
    ConnectionLibrary, ConnectionRecord, GroupRecord, LibraryIconRecord, OracleLoginRecord, ProjectRecord, TagRecord,
    library_icon, optional_id, parse_id, parse_ids, project_name, stored_ssh, stored_tls, tag_color,
};
use crate::library_details::{
    ConnectionDetailsRecord, CredentialProfileRecord, DeviceSettingsRecord, SshProfileRecord,
};

// A connection with everything the library keeps for it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryConnectionRecord {
    pub connection: ConnectionRecord,
    pub details: ConnectionDetailsRecord,
    pub device: DeviceSettingsRecord,
}

// As stored: a parent or group the list lacks is kept, where the snapshot reads it as the top.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryContents {
    pub connections: Vec<LibraryConnectionRecord>,
    pub groups: Vec<GroupRecord>,
    pub tags: Vec<TagRecord>,
    pub favorites: Vec<String>,
    pub projects: Vec<ProjectRecord>,
    pub ssh_profiles: Vec<SshProfileRecord>,
    pub credential_profiles: Vec<CredentialProfileRecord>,
    // Connections this build cannot read. The file keeps them, and a library write leaves them unless it names one.
    pub unreadable: Vec<String>,
    // SSH and credential profiles this build cannot read, kept the same way.
    pub unreadable_profiles: Vec<String>,
    // The connections another device deleted, until `forget_deleted_elsewhere` names them: what the app keeps for them goes
    // as for one deleted here. One that only left this device, as with another account, is not among them (core ADR 0170).
    // A host that tags the file goes by them only once it vouches for `digest`.
    pub deleted_elsewhere: Vec<String>,
    // SHA-256 in hex of the exact bytes this came from, to check the host's tag against; a read vouches for nothing.
    pub digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryWriteRecord {
    pub connections: Vec<LibraryConnectionRecord>,
    pub groups: Vec<GroupRecord>,
    pub tags: Vec<TagRecord>,
    pub favorites: Vec<String>,
    // The whole list: a project this leaves out is deleted, and its members stay in no project.
    pub projects: Vec<ProjectRecord>,
    // The whole set: a profile the file holds that the write leaves out goes, with its secrets.
    pub ssh_profiles: Vec<SshProfileRecord>,
    pub credential_profiles: Vec<CredentialProfileRecord>,
    // Ids of connections and profiles this build cannot read that the write takes out, with their secrets.
    pub removing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryWritten {
    // SHA-256 in hex of the exact bytes the file holds after the write, the ones the host tags; None with no file.
    pub digest: Option<String>,
    // Where a rebuild put a file this build could not read.
    pub set_aside: Option<String>,
}

#[uniffi::export]
impl ConnectionLibrary {
    pub async fn library_contents(&self) -> Result<LibraryContents, CoreError> {
        self.blocking(|store| {
            let read = store.read_library_blocking()?;
            let list = read.list;
            Ok(LibraryContents {
                connections: list.connections.iter().map(LibraryConnectionRecord::from).collect(),
                groups: list.groups.iter().map(GroupRecord::from).collect(),
                tags: list.tags.iter().map(TagRecord::from).collect(),
                favorites: list.favorites.iter().map(Uuid::to_string).collect(),
                projects: list.projects.iter().map(ProjectRecord::from).collect(),
                ssh_profiles: list.ssh_profiles.iter().map(SshProfileRecord::from).collect(),
                credential_profiles: list
                    .credential_profiles
                    .iter()
                    .map(CredentialProfileRecord::from)
                    .collect(),
                unreadable: list.unreadable.iter().map(Uuid::to_string).collect(),
                unreadable_profiles: list.unreadable_profiles.iter().map(Uuid::to_string).collect(),
                deleted_elsewhere: read.deleted_elsewhere.iter().map(Uuid::to_string).collect(),
                digest: read.digest,
            })
        })
        .await
    }

    // Values as given, unlike a save; `over` is the digest of the file the host vouched for, None for no file. The
    // secrets of what it takes out go once it lands (`ConnectionStore::replace_library_blocking`).
    pub async fn replace_library(
        &self,
        library: LibraryWriteRecord,
        over: Option<String>,
    ) -> Result<LibraryWritten, CoreError> {
        let _held = self.hold_writes().await;
        let delete = self.secret_deleter();
        self.blocking(move |store| {
            let digest =
                store.replace_library_blocking(over.as_deref(), |list| library_write(library, Some(list)), delete)?;
            Ok(LibraryWritten {
                digest,
                set_aside: None,
            })
        })
        .await
    }

    // For a file its host cannot vouch for: the store holds only what this write names (rebuild_library_blocking).
    // Its ids came from that file, so no secret goes by them.
    pub async fn rebuild_library(&self, library: LibraryWriteRecord) -> Result<LibraryWritten, CoreError> {
        let _held = self.hold_writes().await;
        self.blocking(move |store| {
            let write = library_write(library, None)?;
            let rebuilt = store.rebuild_library_blocking(write, SystemTime::now())?;
            Ok(LibraryWritten {
                digest: rebuilt.digest,
                set_aside: rebuilt.set_aside.map(|path| path.display().to_string()),
            })
        })
        .await
    }
}

// What a write keeps from stored entries, such as keys a newer build wrote, comes from `stored`.
fn library_write(library: LibraryWriteRecord, stored: Option<&ConnectionList>) -> Result<LibraryWrite, CoreError> {
    let connections: HashMap<Uuid, &SavedConnection> = stored
        .map(|list| list.connections.iter().map(|saved| (saved.id, saved)).collect())
        .unwrap_or_default();
    let ssh_profiles: HashMap<Uuid, &SshProfile> = stored
        .map(|list| list.ssh_profiles.iter().map(|saved| (saved.id, saved)).collect())
        .unwrap_or_default();
    let credential_profiles: HashMap<Uuid, &CredentialProfile> = stored
        .map(|list| list.credential_profiles.iter().map(|saved| (saved.id, saved)).collect())
        .unwrap_or_default();
    Ok(LibraryWrite {
        connections: library
            .connections
            .into_iter()
            .map(|record| {
                let id = parse_id(&record.connection.id)?;
                match connections.get(&id).copied() {
                    Some(before) => stored_connection(id, record, Some(before)),
                    None => new_connection(id, record),
                }
            })
            .collect::<Result<_, CoreError>>()?,
        groups: library
            .groups
            .iter()
            .map(stored_group)
            .collect::<Result<_, CoreError>>()?,
        tags: library.tags.iter().map(stored_tag).collect::<Result<_, CoreError>>()?,
        favorites: parse_ids(&library.favorites)?,
        projects: library
            .projects
            .iter()
            .map(stored_project)
            .collect::<Result<_, CoreError>>()?,
        ssh_profiles: library
            .ssh_profiles
            .iter()
            .map(|record| {
                let id = parse_id(&record.id)?;
                stored_ssh_profile(id, record, ssh_profiles.get(&id).copied())
            })
            .collect::<Result<_, CoreError>>()?,
        credential_profiles: library
            .credential_profiles
            .into_iter()
            .map(|record| {
                let id = parse_id(&record.id)?;
                Ok(stored_credential_profile(
                    id,
                    record,
                    credential_profiles.get(&id).copied(),
                ))
            })
            .collect::<Result<_, CoreError>>()?,
        removing: parse_ids(&library.removing)?,
    })
}

fn stored_project(record: &ProjectRecord) -> Result<ConnectionProject, CoreError> {
    Ok(ConnectionProject {
        id: parse_id(&record.id)?,
        name: project_name(&record.name)?,
        order: record.order,
        color: record.color.as_deref().map(tag_color).transpose()?,
        icon: record.icon.as_ref().map(library_icon).transpose()?,
    })
}

// The icon a macOS SF Symbol name stands for, None for a name that is not one.
#[uniffi::export]
pub fn library_icon_for_symbol(symbol: String) -> Option<LibraryIconRecord> {
    icon_for_symbol(&symbol).as_ref().map(LibraryIconRecord::from)
}

// The SF Symbol a Mac draws for the icon.
#[uniffi::export]
pub fn library_icon_symbol(icon: LibraryIconRecord) -> Result<Option<String>, CoreError> {
    Ok(symbol_for_icon(&library_icon(&icon)?))
}

// The connection as a form shows it: the sign-in its details name and, for Oracle, the name and the login they hold.
#[uniffi::export]
pub fn library_connection_form(record: LibraryConnectionRecord) -> ConnectionRecord {
    let shown = record.connection.clone();
    let stored = parse_id(&shown.id).and_then(|id| stored_connection(id, record, None));
    match stored.as_ref().map(ConnectionRecord::from) {
        Ok(ConnectionRecord {
            database,
            oracle,
            auth_mode,
            ..
        }) if oracle.is_some() => ConnectionRecord {
            database,
            oracle,
            auth_mode,
            ..shown
        },
        Ok(ConnectionRecord { auth_mode, .. }) => ConnectionRecord { auth_mode, ..shown },
        Err(_) => shown,
    }
}

// The way back for a write that takes the details whole, as a team copy's edit does: the sign-in a form chose, over the
// record it was filled from.
#[uniffi::export]
pub fn library_connection_with_auth_mode(
    record: LibraryConnectionRecord,
    mode: AuthModeTag,
) -> Result<LibraryConnectionRecord, CoreError> {
    let mut saved = stored_connection(parse_id(&record.connection.id)?, record.clone(), None)?;
    saved.set_login_mode(mode.into());
    Ok(LibraryConnectionRecord {
        connection: ConnectionRecord {
            auth_mode: saved.auth_mode.into(),
            ..record.connection
        },
        details: ConnectionDetailsRecord {
            additional_fields: saved.details.additional_fields.into_iter().collect(),
            ..record.details
        },
        device: record.device,
    })
}

impl From<&SavedConnection> for LibraryConnectionRecord {
    fn from(saved: &SavedConnection) -> Self {
        Self {
            // As stored: the details hold the name and the login an Oracle connection opens with, and SQL Server's sign-in.
            connection: ConnectionRecord {
                database: saved.database.clone(),
                auth_mode: saved.auth_mode.into(),
                oracle: None,
                ..ConnectionRecord::from(saved)
            },
            details: ConnectionDetailsRecord::from(&saved.details),
            device: DeviceSettingsRecord::from(&saved.device),
        }
    }
}

// The Apple apps' library names an engine as the Mac does, and etcd's two names are one.
pub(crate) const ENGINE_NAMES: EngineNames = match cfg!(any(target_os = "macos", target_os = "ios")) {
    true => EngineNames::Mac,
    false => EngineNames::Core,
};

// Over the stored entry, as a form's save is: the file and the access change only through the store's setters, so
// moving to another file takes the access back, the Mac's file follows, and neither changes for a connection the Mac
// opens elsewhere (core ADR 0146).
pub(crate) fn stored_connection(
    id: Uuid,
    record: LibraryConnectionRecord,
    before: Option<&SavedConnection>,
) -> Result<SavedConnection, CoreError> {
    let oracle = record.connection.oracle;
    let (mut saved, file) = connection_from(id, record, before)?;
    let Some(before) = before else {
        saved.set_database_file(file);
        saved.settle_recorded_server(ENGINE_NAMES);
        take_oracle_login(&mut saved, oracle);
        return Ok(saved);
    };
    saved.follow_login_fields(before);
    let details = std::mem::replace(&mut saved.details, before.details.clone());
    if saved.driver_id == before.driver_id {
        // Against the stored entry and the file the host was given, so a mode change alone opens the Mac's file again.
        saved.set_details(details, Some(file))?;
    } else {
        // Another engine's entry opened its `database` alone, so that is the file, over any DuckDB fields it kept.
        saved.details = details;
        saved.set_database_file(file);
    }
    take_oracle_login(&mut saved, oracle);
    refuse_access_on_ssh_host(&saved, Some(before))?;
    Ok(saved)
}

// A new entry or a rebuild has no stored file to edit from: it is read as the store reads a record.
fn new_connection(id: Uuid, record: LibraryConnectionRecord) -> Result<SavedConnection, CoreError> {
    let oracle = record.connection.oracle;
    let (mut saved, _) = connection_from(id, record, None)?;
    saved.open_mac_file();
    take_oracle_login(&mut saved, oracle);
    refuse_access_on_ssh_host(&saved, None)?;
    Ok(saved)
}

// A form's login goes over the details, which name the database again; without one the details stand.
fn take_oracle_login(saved: &mut SavedConnection, login: Option<OracleLoginRecord>) {
    if let Some(login) = login {
        saved.set_oracle_login(login.into());
    }
}

// Access for a file on the SSH host would reach the Mac, which opens that file; one the entry already held stays.
fn refuse_access_on_ssh_host(saved: &SavedConnection, before: Option<&SavedConnection>) -> Result<(), CoreError> {
    if saved.gives_access_on_ssh_host() && !before.is_some_and(SavedConnection::gives_access_on_ssh_host) {
        return Err(StorageError::ConnectionFileMoved { id: saved.id }.into());
    }
    Ok(())
}

fn connection_from(
    id: Uuid,
    record: LibraryConnectionRecord,
    before: Option<&SavedConnection>,
) -> Result<(SavedConnection, String), CoreError> {
    let LibraryConnectionRecord {
        connection,
        details,
        device,
    } = record;
    let mut details = ConnectionDetails::try_from(details)?;
    if let (Some(route), Some(held)) = (
        details.ssh_route.as_mut(),
        before.and_then(|before| before.details.ssh_route.as_ref()),
    ) {
        route.unknown.clone_from(&held.unknown);
    }
    let recorded_server = device.recorded_server.clone().filter(|_| before.is_none());
    let mut device = DeviceOnly::from(device);
    if let (Some(tunnel), Some(held)) = (
        device.tunnel_command.as_mut(),
        before.and_then(|before| before.device.tunnel_command.as_ref()),
    ) {
        tunnel.unknown.clone_from(&held.unknown);
    }
    // The store names the record's own `database` from it, so a write keeps the stored one, as set_device_settings does.
    if let Some(before) = before {
        device.recorded_database.clone_from(&before.device.recorded_database);
        device.recorded_server.clone_from(&before.device.recorded_server);
        device.recorded_type.clone_from(&before.device.recorded_type);
    }
    let tls_unknown = before.map(|before| before.tls.unknown.clone()).unwrap_or_default();
    let ssh_unknown = before
        .and_then(|before| before.ssh.as_ref())
        .map(|ssh| ssh.unknown.clone())
        .unwrap_or_default();
    let mut saved = SavedConnection {
        id,
        name: connection.name,
        driver_id: connection.driver_id,
        host: connection.host,
        port: connection.port,
        database: before.map_or_else(|| connection.database.clone(), |before| before.database.clone()),
        username: connection.username,
        tls: stored_tls(&connection.tls, tls_unknown),
        safe_mode: connection.safe_mode.into(),
        external_access: connection
            .external_access
            .map(ExternalAccess::from)
            .or(before.map(|before| before.external_access))
            .unwrap_or_default(),
        ai_policy: connection
            .ai_policy
            .map(Into::into)
            .or(before.map(|before| before.ai_policy))
            .unwrap_or_default(),
        query_timeout_secs: connection.query_timeout_secs,
        auth_mode: connection.auth_mode.into(),
        ssh: connection
            .ssh
            .map(|settings| stored_ssh(&settings, ssh_unknown))
            .transpose()?,
        last_opened_at: connection
            .last_opened_ms
            .map(|ms| {
                DateTime::from_timestamp_millis(ms)
                    .ok_or_else(|| CoreError::failed("library.invalid_time", format!("{ms} is not a time")))
            })
            .transpose()?,
        color: connection.color.as_deref().map(tag_color).transpose()?,
        group_id: optional_id(connection.group_id.as_deref())?,
        project_id: optional_id(connection.project_id.as_deref())?,
        order: connection.order,
        tags: parse_ids(&connection.tags)?,
        icon: connection.icon.as_ref().map(library_icon).transpose()?,
        options: before.map_or_else(NetworkOptions::default, |before| before.options.clone()),
        details,
        device,
        unknown: before.map(|before| before.unknown.clone()).unwrap_or_default(),
    };
    // Only the details can hold it.
    if saved.auth_mode == AuthMode::EntraToken {
        saved.set_login_mode(AuthMode::EntraToken);
    }
    if let Some(server) = recorded_server {
        let recorded = NamedServer {
            driver_id: server.driver_id,
            host: server.host,
            port: server.port,
            tls_mode: server.tls_mode.into(),
            username: server.username,
            options: server
                .network_options
                .map(|options| serde_json::from_str(&options))
                .transpose()
                .map_err(|error| CoreError::failed("library.invalid_network_options", error.to_string()))?
                .unwrap_or_default(),
        };
        saved.restore_recorded_server(recorded, server.tunnelled, ENGINE_NAMES);
    }
    Ok((saved, connection.database))
}

fn stored_ssh_profile(
    id: Uuid,
    record: &SshProfileRecord,
    before: Option<&SshProfile>,
) -> Result<SshProfile, CoreError> {
    let unknown = before.map(|before| before.ssh.unknown.clone()).unwrap_or_default();
    Ok(SshProfile {
        id,
        name: record.name.clone(),
        ssh: stored_ssh(&record.ssh, unknown)?,
    })
}

fn stored_credential_profile(
    id: Uuid,
    record: CredentialProfileRecord,
    before: Option<&CredentialProfile>,
) -> CredentialProfile {
    CredentialProfile {
        id,
        name: record.name,
        username: record.username,
        password: CredentialPassword::from(record.password),
        secure_field_ids: record.secure_field_ids,
        order: record.order,
        unknown: before.map(|before| before.unknown.clone()).unwrap_or_default(),
    }
}

fn stored_group(record: &GroupRecord) -> Result<ConnectionGroup, CoreError> {
    Ok(ConnectionGroup {
        id: parse_id(&record.id)?,
        name: ConnectionGroupName::from_stored(&record.name),
        parent_id: optional_id(record.parent_id.as_deref())?,
        order: record.order,
        color: record.color.as_deref().map(tag_color).transpose()?,
        icon: record.icon.as_ref().map(library_icon).transpose()?,
        project_id: optional_id(record.project_id.as_deref())?,
    })
}

fn stored_tag(record: &TagRecord) -> Result<ConnectionTag, CoreError> {
    Ok(ConnectionTag {
        id: parse_id(&record.id)?,
        name: ConnectionTagName::from_stored(&record.name),
        color: record.color.as_deref().map(tag_color).transpose()?,
        is_preset: record.is_preset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_icon_reads_back_as_the_symbol_a_mac_draws() {
        let server = library_icon_for_symbol("server.rack".to_owned());

        assert_eq!(
            server,
            Some(LibraryIconRecord::Named {
                id: "server".to_owned()
            })
        );
        assert_eq!(
            library_icon_symbol(server.expect("an icon"))
                .expect("a symbol")
                .as_deref(),
            Some("server.rack")
        );
        assert_eq!(
            library_icon_for_symbol("cylinder.split.1x2".to_owned()),
            Some(LibraryIconRecord::Symbol {
                name: "cylinder.split.1x2".to_owned()
            })
        );
        assert_eq!(library_icon_for_symbol("Not A Symbol".to_owned()), None);
    }

    #[test]
    fn a_colour_the_core_does_not_name_is_refused() {
        let tag = TagRecord {
            id: Uuid::new_v4().to_string(),
            name: "prod".to_owned(),
            color: Some("chartreuse".to_owned()),
            is_preset: false,
        };

        assert_eq!(
            stored_tag(&tag).expect_err("an unknown colour").code(),
            "library.unknown_color"
        );
    }
}
