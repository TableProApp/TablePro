use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;
use tablepro_core::{
    AiPolicy, AuthMode, ClientIdentity, ConfigError, DriverError, NetworkOptions, OracleLogin, SafeModeLevel,
    TlsConfig, TlsMode,
};
use tablepro_storage::{
    ConnectionColor, ConnectionIcon, FileEdit, LibraryIcon, SavedConnection, SavedSshConfig, StorageError, SymbolName,
    offers_file_access, shown_name,
};
use uuid::Uuid;

use super::ssh::edited_ssh;
use super::{ConnectionRecord, LibraryIconRecord, TlsSettings};
use crate::error::CoreError;

pub(crate) fn blank(id: Uuid) -> SavedConnection {
    SavedConnection {
        id,
        name: String::new(),
        driver_id: String::new(),
        host: String::new(),
        port: 0,
        database: String::new(),
        username: String::new(),
        tls: TlsConfig::verify_full(),
        safe_mode: SafeModeLevel::default(),
        external_access: tablepro_core::ExternalAccess::default(),
        ai_policy: tablepro_core::AiPolicy::default(),
        query_timeout_secs: None,
        auth_mode: AuthMode::default(),
        ssh: None,
        last_opened_at: None,
        color: None,
        group_id: None,
        project_id: None,
        order: 0,
        tags: Vec::new(),
        icon: None,
        options: NetworkOptions::default(),
        details: Default::default(),
        device: Default::default(),
        unknown: Default::default(),
    }
}

fn offered_tls_modes(driver_id: &str) -> &'static [TlsMode] {
    crate::drivers::registry()
        .get(driver_id)
        .and_then(|driver| driver.capabilities().tls)
        .map_or(&[], |tls| tls.modes)
}

// `tls` and `icon` are the record's, read before any write so a refused value writes nothing.
pub(crate) fn apply(
    record: &ConnectionRecord,
    tls: &TlsConfig,
    icon: Option<LibraryIcon>,
    name: String,
    group_id: Option<Uuid>,
    saved: &mut SavedConnection,
) -> Result<(), StorageError> {
    let same_driver = saved.driver_id == record.driver_id;
    let held_remote_access = saved.gives_access_on_ssh_host();
    let mode = match same_driver {
        true => TlsMode::edited(saved.tls.mode, tls.mode, offered_tls_modes(&record.driver_id)),
        false => tls.mode,
    };
    saved.name = shown_name(&name);
    saved.driver_id.clone_from(&record.driver_id);
    saved.host = record.host.trim().to_owned();
    saved.port = record.port;
    // Before the file, whose access depends on whether the tunnel opens it on the SSH host.
    saved.ssh = match &record.ssh {
        Some(settings) => Some(edited_ssh(settings, saved.ssh.as_ref())),
        // A form shows no tunnel to a database file on the SSH host, which only the Mac opens, so it stays as it is.
        None => saved.ssh.take().map(|ssh| match ssh.opens_remote_file() {
            true => ssh,
            false => SavedSshConfig { enabled: false, ..ssh },
        }),
    };
    if opens_file(&record.driver_id) {
        saved.apply_file_edit(FileEdit {
            from: record.edited_from.clone().filter(|_| same_driver),
            file: record.database.clone(),
            access: record.allows_file_access.or((!same_driver).then_some(false)),
        })?;
    } else {
        saved.set_database_file(record.database.trim().to_owned());
    }
    let oracle = record.oracle.map_or_else(|| saved.oracle_login(), OracleLogin::from);
    saved.set_oracle_login(oracle);
    // Access given for the local file does not follow it to the SSH host when this save turns that tunnel on.
    if saved.gives_access_on_ssh_host() && !held_remote_access {
        saved.set_allows_file_access(false);
    }
    saved.username = record.username.trim().to_owned();
    saved.set_login_mode(record.auth_mode.into());
    let unknown = std::mem::take(&mut saved.tls.unknown);
    saved.tls = TlsConfig {
        mode,
        unknown,
        ..tls.clone()
    };
    saved.safe_mode = SafeModeLevel::edited(saved.safe_mode, record.safe_mode.into());
    saved.query_timeout_secs = record.query_timeout_secs;
    saved.set_connect_timeout_secs(record.connect_timeout_secs);
    saved.color = record.color.as_deref().and_then(ConnectionColor::from_id);
    saved.group_id = group_id;
    if let Some(access) = record.external_access {
        saved.external_access = access.into();
    }
    if let Some(policy) = record.ai_policy {
        saved.ai_policy = AiPolicy::edited(saved.ai_policy, policy.into(), AiPolicy::Ask);
    }
    if icon.is_some() {
        saved.icon = icon;
    }
    if let Some(local_only) = record.local_only {
        saved.device.local_only = local_only;
    }
    match record.recorded_type.as_deref() {
        Some(recorded) => {
            let trimmed = recorded.trim();
            saved.device.recorded_type = (!trimmed.is_empty()
                && tablepro_storage::core_driver(trimmed) == record.driver_id
                && tablepro_storage::wire_type(&record.driver_id) != trimmed)
                .then(|| trimmed.to_owned());
        }
        None if !same_driver => saved.device.recorded_type = None,
        None => {}
    }
    saved.refuse_iam_without_tls()
}

// A file's name can start or end with a space, so only a server's database name is trimmed.
// A test opens the file the form shows. A save keeps the one a sync moved to since; a test of it would answer for
// another file.
pub(crate) fn refuse_moved_file(record: &ConnectionRecord, stored: &SavedConnection) -> Result<(), StorageError> {
    let is_left_alone = record.edited_from.as_deref() == Some(record.database.as_str());
    if opens_file(&record.driver_id)
        && stored.driver_id == record.driver_id
        && is_left_alone
        && stored.database != record.database
    {
        return Err(StorageError::ConnectionFileMoved { id: stored.id });
    }
    Ok(())
}

pub(super) fn opens_file(driver_id: &str) -> bool {
    offers_file_access(driver_id)
        || crate::drivers::registry()
            .get(driver_id)
            .is_some_and(|driver| driver.capabilities().is_file_based())
}

pub(super) fn path(text: Option<&String>) -> Option<PathBuf> {
    text.map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .map(PathBuf::from)
}

// Half a client identity is refused: dropped, it would save as none and fail later as the server's own refusal.
pub(crate) fn tls_config(settings: &TlsSettings) -> Result<TlsConfig, CoreError> {
    let mut config = TlsConfig::disabled();
    config.mode = settings.mode.into();
    config.ca_file = path(settings.ca_file.as_ref());
    config.client_identity = match (
        path(settings.client_certificate.as_ref()),
        path(settings.client_key.as_ref()),
    ) {
        (Some(certificate), Some(key)) => Some(ClientIdentity { certificate, key }),
        (None, None) => None,
        _ => return Err(DriverError::from(ConfigError::ClientIdentityIncomplete).into()),
    };
    config.server_name = settings
        .server_name
        .as_ref()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());
    Ok(config)
}

// As the library holds them: half a client identity keeps its empty side, which a connect refuses.
pub(crate) fn stored_tls(settings: &TlsSettings, unknown: BTreeMap<String, Value>) -> TlsConfig {
    let certificate = settings.client_certificate.clone().unwrap_or_default();
    let key = settings.client_key.clone().unwrap_or_default();
    TlsConfig {
        mode: settings.mode.into(),
        ca_file: settings.ca_file.as_ref().map(PathBuf::from),
        client_identity: (!certificate.is_empty() || !key.is_empty()).then(|| ClientIdentity {
            certificate: PathBuf::from(certificate),
            key: PathBuf::from(key),
        }),
        server_name: settings.server_name.clone(),
        unknown,
    }
}

pub(crate) fn library_icon(record: &LibraryIconRecord) -> Result<LibraryIcon, CoreError> {
    match record {
        LibraryIconRecord::Named { id } => ConnectionIcon::from_id(id)
            .map(LibraryIcon::Named)
            .ok_or_else(|| CoreError::failed("library.unknown_icon", format!("{id} is not an icon"))),
        LibraryIconRecord::Symbol { name } => SymbolName::new(name)
            .map(LibraryIcon::Symbol)
            .ok_or_else(|| CoreError::failed("library.invalid_icon", format!("{name} is not a symbol name"))),
    }
}
