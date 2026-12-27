use std::path::{Path, PathBuf};

use secrecy::SecretString;
use tablepro_core::credentials::SecretKind;
use tablepro_core::unicode_blank::is_default_ignorable;
use tablepro_core::{
    AiPolicy, AuthMode, ClientIdentity, DatabaseDriver, DriverCapabilities, ExternalAccess, NetworkOption,
    NetworkOptions, OracleLogin, SafeModeLevel, TlsCapabilities, TlsConfig, TlsMode,
};
use tablepro_storage::{ConnectionColor, SavedConnection, SavedSshAuth, SavedSshConfig, SshJumpHost};
use uuid::Uuid;

use super::notes::{RowNote, TlsFileReason};
use crate::engine::{self, LocalFilePathField};
use crate::{
    ForeignAppDirs, ForeignColor, ForeignConnection, ForeignCredentials, ForeignJumpHost, ForeignSsh, ForeignSshAuth,
    ForeignSsl, ForeignSslMode,
};

const PROMPT_FOR_PASSWORD: &str = "promptForPassword";
// The macOS MongoDB driver's switch for a DNS seed list and its auth database, which the core
// keeps in NetworkOptions.
const MONGO_USE_SRV: &str = "mongoUseSrv";
const MONGO_AUTH_SOURCE: &str = "mongoAuthSource";
const ORACLE_CONNECTION_TYPE: &str = "oracleConnectionType";
const LIBSQL_MODE: &str = "libsqlMode";
const LIBSQL_FILE_PATH: &str = "libsqlFilePath";
const DATABASE_URL: &str = "databaseUrl";

const DRIVER_IDS: &[(&str, &str)] = &[
    ("MySQL", "mysql"),
    ("MariaDB", "mysql"),
    ("PostgreSQL", "postgres"),
    ("SQLite", "sqlite"),
    ("DuckDB", "duckdb"),
    ("libSQL", "libsql"),
    ("Turso", "libsql"),
    ("SQL Server", "mssql"),
    ("ClickHouse", "clickhouse"),
    ("Cassandra", "cassandra"),
    ("ScyllaDB", "cassandra"),
    ("Redis", "redis"),
    ("MongoDB", "mongodb"),
    ("Oracle", "oracle"),
];

#[derive(Debug, Clone)]
pub struct ImportedSecret {
    pub kind: SecretKind,
    pub secret: SecretString,
}

pub(super) struct Mapped {
    pub(super) connection: SavedConnection,
    pub(super) notes: Vec<RowNote>,
    pub(super) secrets: Vec<ImportedSecret>,
}

fn is_local_libsql(settings: &ForeignConnection) -> bool {
    let mode = settings.additional_fields.get(LIBSQL_MODE).map(String::as_str);
    if mode == Some("local") {
        return true;
    }
    mode.is_none()
        && settings
            .additional_fields
            .get(DATABASE_URL)
            .is_none_or(|url| url.trim().is_empty())
        && settings
            .additional_fields
            .get(LIBSQL_FILE_PATH)
            .is_some_and(|path| !path.trim().is_empty())
}

pub(super) fn driver_id(settings: &ForeignConnection) -> Option<&'static str> {
    let id = DRIVER_IDS
        .iter()
        .find(|(name, _)| *name == settings.engine)
        .or_else(|| {
            DRIVER_IDS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&settings.engine))
        })
        .map(|(_, id)| *id)?;
    if id == "libsql" && is_local_libsql(settings) {
        return None;
    }
    Some(id)
}

pub(super) fn map(
    settings: &ForeignConnection,
    credentials: Option<&ForeignCredentials>,
    driver: &dyn DatabaseDriver,
    dirs: &ForeignAppDirs,
) -> Mapped {
    let caps = driver.capabilities();
    let mut notes = Vec::new();
    if settings
        .additional_fields
        .contains_key(crate::record::TLS_FROM_DRIVER_DEFAULT)
        && let Some(ssl) = &settings.ssl
    {
        notes.push(RowNote::TlsFromDriverDefault { mode: ssl.mode });
    }
    let tls_unread = settings.additional_fields.contains_key(crate::TLS_SETTINGS_UNREAD);
    let file_based = caps.is_file_based();
    let (host, port, database, username, tls, auth_mode, ssh) = if file_based {
        if settings.ssh.is_some() {
            notes.push(RowNote::SshNotKept);
        }
        let tls = map_tls(settings.ssl.as_ref(), None, tls_unread, dirs, &mut notes);
        let path = dirs.expand_home(file_path(settings)).display().to_string();
        (String::new(), 0, path, String::new(), tls, AuthMode::Password, None)
    } else {
        let port = match settings.port {
            0 => caps.default_port().unwrap_or(0),
            port => port,
        };
        let tls = map_tls(settings.ssl.as_ref(), caps.tls.as_ref(), tls_unread, dirs, &mut notes);
        let ssh = settings
            .ssh
            .as_ref()
            .map(|ssh| map_ssh(ssh, credentials, dirs, &mut notes));
        notes.extend(ssh_config_file_note(settings));
        let (host, port, tls) = libsql_url_override(driver.id(), settings, caps, tls_unread, &tls)
            .unwrap_or_else(|| (settings.host.trim().to_owned(), port, tls));
        (
            host,
            port,
            settings.database.clone(),
            settings.username.clone(),
            tls,
            caps.auth_modes.first().copied().unwrap_or_default(),
            ssh,
        )
    };
    if tls_unread {
        notes.push(RowNote::TlsSettingsNotRead { mode: tls.mode });
    }
    let EngineFields { options, oracle, kept } = engine_fields(settings, caps, driver.id());
    let dropped = dropped_fields(settings, &kept);
    if !dropped.is_empty() {
        notes.push(RowNote::FieldsNotKept { fields: dropped });
    }
    let mut connection = SavedConnection {
        id: Uuid::nil(),
        name: connection_name(&settings.name, &host, &database, &settings.engine),
        driver_id: driver.id().to_owned(),
        host,
        port,
        database,
        username,
        tls,
        safe_mode: SafeModeLevel::Silent,
        external_access: ExternalAccess::default(),
        ai_policy: AiPolicy::default(),
        query_timeout_secs: None,
        auth_mode,
        ssh,
        last_opened_at: None,
        color: settings.color.map(color),
        group_id: None,
        project_id: None,
        order: 0,
        tags: Vec::new(),
        icon: None,
        options,
        details: Default::default(),
        device: Default::default(),
        unknown: Default::default(),
    };
    if let Some(oracle) = oracle {
        connection.set_oracle_login(oracle);
    }
    let secrets = secrets(&connection, caps, settings, credentials);
    Mapped {
        connection,
        notes,
        secrets,
    }
}

struct EngineFields {
    options: NetworkOptions,
    oracle: Option<OracleLogin>,
    // The fields the connection keeps, so no note says they were dropped.
    kept: Vec<&'static str>,
}

fn engine_fields(settings: &ForeignConnection, caps: &DriverCapabilities, driver_id: &str) -> EngineFields {
    let field = |key: &str| settings.additional_fields.get(key).map(String::as_str);
    let seed_list = field(MONGO_USE_SRV) == Some("true") && caps.offers(NetworkOption::DnsSeedList);
    let auth_database = field(MONGO_AUTH_SOURCE)
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty() && caps.offers(NetworkOption::AuthDatabase));
    let oracle = caps.offers(NetworkOption::OracleLogin).then(|| OracleLogin {
        names_sid: field(ORACLE_CONNECTION_TYPE) == Some("sid"),
        ..OracleLogin::default()
    });
    let libsql_remote = driver_id == "libsql" && !is_local_libsql(settings);
    let keep_database_url = libsql_remote && field(DATABASE_URL).is_some_and(|url| parse_libsql_url(url).is_some());
    let kept = [
        (oracle.is_some(), ORACLE_CONNECTION_TYPE),
        (seed_list, MONGO_USE_SRV),
        (auth_database.is_some(), MONGO_AUTH_SOURCE),
        (
            libsql_remote && settings.additional_fields.contains_key(LIBSQL_MODE),
            LIBSQL_MODE,
        ),
        (keep_database_url, DATABASE_URL),
    ]
    .into_iter()
    .filter_map(|(kept, key)| kept.then_some(key))
    .collect();
    EngineFields {
        options: NetworkOptions {
            dns_seed_list: seed_list,
            auth_database,
            ..NetworkOptions::default()
        },
        oracle,
        kept,
    }
}

struct LibsqlEndpoint {
    host: String,
    port: u16,
    tls_mode: TlsMode,
}

fn libsql_url_override(
    driver_id: &str,
    settings: &ForeignConnection,
    caps: &DriverCapabilities,
    tls_unread: bool,
    tls: &TlsConfig,
) -> Option<(String, u16, TlsConfig)> {
    if driver_id != "libsql" || is_local_libsql(settings) {
        return None;
    }
    let endpoint = settings
        .additional_fields
        .get(DATABASE_URL)
        .and_then(|url| parse_libsql_url(url))?;
    let wanted = caps
        .tls
        .as_ref()
        .and_then(|tls_caps| nearest_mode(endpoint.tls_mode, tls_caps.modes))
        .unwrap_or(endpoint.tls_mode);
    let mut tls = tls.clone();
    if !tls_unread || strength(wanted) > strength(tls.mode) {
        tls.mode = wanted;
    }
    if tls.mode == TlsMode::Disable {
        tls = TlsConfig::disabled();
    }
    Some((endpoint.host, endpoint.port, tls))
}

fn parse_libsql_url(raw: &str) -> Option<LibsqlEndpoint> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (scheme, rest) = match trimmed.split_once("://") {
        Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
        None => (None, trimmed),
    };
    let (mut tls_mode, mut default_port, is_libsql_scheme) = match scheme.as_deref() {
        None => (TlsMode::VerifyFull, 443, false),
        Some("libsql") => (TlsMode::VerifyFull, 443, true),
        Some("https" | "wss") => (TlsMode::VerifyFull, 443, false),
        Some("http" | "ws") => (TlsMode::Disable, 80, false),
        Some(_) => return None,
    };
    let (before_fragment, _) = rest.split_once('#').unwrap_or((rest, ""));
    let (before_query, query) = before_fragment.split_once('?').unwrap_or((before_fragment, ""));
    let authority = before_query.split_once('/').map_or(before_query, |(auth, _)| auth);
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    let (host, explicit_port) = split_host_port(host_port)?;
    if host.is_empty() {
        return None;
    }
    if is_libsql_scheme {
        for pair in query.split('&') {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            if !key.trim().eq_ignore_ascii_case("tls") {
                continue;
            }
            match value.trim().to_ascii_lowercase().as_str() {
                "0" | "false" | "no" => {
                    tls_mode = TlsMode::Disable;
                    default_port = 8080;
                }
                "1" | "true" | "yes" => {
                    tls_mode = TlsMode::VerifyFull;
                    default_port = 443;
                }
                _ => {}
            }
        }
    }
    Some(LibsqlEndpoint {
        host,
        port: explicit_port.unwrap_or(default_port),
        tls_mode,
    })
}

fn split_host_port(host_port: &str) -> Option<(String, Option<u16>)> {
    let trimmed = host_port.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(after_open) = trimmed.strip_prefix('[') {
        let (host, rest) = after_open.split_once(']')?;
        let port = match rest {
            "" => None,
            _ => Some(parse_port(rest.strip_prefix(':')?)?),
        };
        return Some((host.trim().to_owned(), port));
    }
    if trimmed.bytes().filter(|byte| *byte == b':').count() > 1 {
        return Some((trimmed.to_owned(), None));
    }
    match trimmed.rsplit_once(':') {
        Some((host, "")) => Some((host.trim().to_owned(), None)),
        Some((host, raw_port)) => Some((host.trim().to_owned(), Some(parse_port(raw_port)?))),
        None => Some((trimmed.to_owned(), None)),
    }
}

fn parse_port(raw: &str) -> Option<u16> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u16>().ok().filter(|port| *port != 0)
}

// Where the macOS app keeps the engine's file, then the database field another importer fills.
fn file_path(settings: &ForeignConnection) -> &str {
    let field = match engine::local_file_path_field(&settings.engine) {
        Some(LocalFilePathField::AdditionalField(key)) => settings.additional_fields.get(key),
        Some(LocalFilePathField::Database) | None => None,
    };
    field
        .map(String::as_str)
        .filter(|path| !path.trim().is_empty())
        .unwrap_or(&settings.database)
}

// Each has a note of its own.
const NOTED_FIELDS: [&str; 3] = [
    crate::TLS_SETTINGS_UNREAD,
    crate::record::TLS_FROM_DRIVER_DEFAULT,
    crate::record::SSH_CONFIG_FILE,
];

fn ssh_config_file_note(settings: &ForeignConnection) -> Option<RowNote> {
    let path = settings.additional_fields.get(crate::record::SSH_CONFIG_FILE)?.clone();
    Some(RowNote::SshConfigFileNotKept { path })
}

fn dropped_fields(settings: &ForeignConnection, kept: &[&str]) -> Vec<String> {
    let path_field = match engine::local_file_path_field(&settings.engine) {
        Some(LocalFilePathField::AdditionalField(key)) => Some(key),
        _ => None,
    };
    settings
        .additional_fields
        .keys()
        .filter(|key| key.as_str() != PROMPT_FOR_PASSWORD && Some(key.as_str()) != path_field)
        .filter(|key| !kept.contains(&key.as_str()) && !NOTED_FIELDS.contains(&key.as_str()))
        .cloned()
        .collect()
}

// As the library reads a stored name, so an imported one cannot pass for a saved one.
fn connection_name(name: &str, host: &str, database: &str, engine: &str) -> String {
    let shown: String = name
        .chars()
        .filter(|c| !is_default_ignorable(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let shown = shown.trim();
    if !shown.is_empty() {
        return shown.to_owned();
    }
    let file_name = Path::new(database).file_name().and_then(|name| name.to_str());
    [Some(host), file_name]
        .into_iter()
        .flatten()
        .find(|candidate| !candidate.is_empty())
        .unwrap_or(engine)
        .to_owned()
}

fn color(color: ForeignColor) -> ConnectionColor {
    match color {
        ForeignColor::Red => ConnectionColor::Red,
        ForeignColor::Orange => ConnectionColor::Orange,
        ForeignColor::Yellow => ConnectionColor::Yellow,
        ForeignColor::Green => ConnectionColor::Green,
        ForeignColor::Blue => ConnectionColor::Blue,
        ForeignColor::Purple => ConnectionColor::Purple,
        ForeignColor::Pink => ConnectionColor::Pink,
        ForeignColor::Gray => ConnectionColor::Slate,
    }
}

fn natural_mode(mode: ForeignSslMode) -> TlsMode {
    match mode {
        ForeignSslMode::Disabled => TlsMode::Disable,
        ForeignSslMode::Preferred => TlsMode::Prefer,
        ForeignSslMode::Required => TlsMode::Require,
        ForeignSslMode::VerifyCa | ForeignSslMode::VerifyIdentity => TlsMode::VerifyFull,
    }
}

fn strength(mode: TlsMode) -> u8 {
    match mode {
        TlsMode::Disable => 0,
        TlsMode::Prefer => 1,
        TlsMode::Require => 2,
        TlsMode::VerifyCa => 3,
        TlsMode::VerifyFull => 4,
        TlsMode::Strict => 5,
    }
}

// The weakest mode at least as strong as the one wanted, or the strongest below it when none is.
fn nearest_mode(wanted: TlsMode, offered: &[TlsMode]) -> Option<TlsMode> {
    let floor = strength(wanted);
    let stronger = offered
        .iter()
        .copied()
        .filter(|mode| strength(*mode) >= floor)
        .min_by_key(|mode| strength(*mode));
    stronger.or_else(|| offered.iter().copied().max_by_key(|mode| strength(*mode)))
}

fn written(path: Option<&str>) -> Option<&str> {
    path.filter(|path| !path.trim().is_empty())
}

// The path as an absolute one, None for none written, Err for a relative one.
fn absolute_path(raw: Option<&str>, dirs: &ForeignAppDirs) -> Result<Option<PathBuf>, ()> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    let path = dirs.expand_home(raw);
    if path.is_absolute() { Ok(Some(path)) } else { Err(()) }
}

fn map_tls(
    ssl: Option<&ForeignSsl>,
    caps: Option<&TlsCapabilities>,
    tls_unread: bool,
    dirs: &ForeignAppDirs,
    notes: &mut Vec<RowNote>,
) -> TlsConfig {
    let from = ssl.map_or(ForeignSslMode::Disabled, |ssl| ssl.mode);
    // Settings that could not be read may have checked the certificate.
    let wanted = if tls_unread {
        TlsMode::VerifyFull
    } else {
        natural_mode(from)
    };
    let Some((caps, mode)) = caps.and_then(|caps| nearest_mode(wanted, caps.modes).map(|mode| (caps, mode))) else {
        if !tls_unread && from != ForeignSslMode::Disabled {
            notes.push(RowNote::TlsNotKept { from });
        }
        return TlsConfig::disabled();
    };
    if !tls_unread && (mode != wanted || from == ForeignSslMode::VerifyCa) {
        notes.push(RowNote::TlsModeChanged { from, to: mode });
    }
    let mut config = TlsConfig {
        mode,
        ..TlsConfig::disabled()
    };
    let Some(ssl) = ssl else {
        return config;
    };
    config.ca_file = ca_file(ssl, caps, mode, dirs, notes);
    config.client_identity = client_identity(ssl, caps, mode, dirs, notes);
    config
}

fn ca_file(
    ssl: &ForeignSsl,
    caps: &TlsCapabilities,
    mode: TlsMode,
    dirs: &ForeignAppDirs,
    notes: &mut Vec<RowNote>,
) -> Option<PathBuf> {
    let written = written(ssl.ca_certificate_path.as_deref())?;
    let refused = |reason| {
        Some(RowNote::CaFileNotKept {
            path: written.to_owned(),
            reason,
        })
    };
    let (kept, note) = if !caps.ca_file {
        (None, refused(TlsFileReason::EngineLacks))
    } else if mode != TlsMode::VerifyFull {
        (None, refused(TlsFileReason::ModeLacks))
    } else {
        match absolute_path(Some(written), dirs) {
            Ok(path) => (path, None),
            Err(()) => (None, refused(TlsFileReason::RelativePath)),
        }
    };
    notes.extend(note);
    kept
}

fn client_identity(
    ssl: &ForeignSsl,
    caps: &TlsCapabilities,
    mode: TlsMode,
    dirs: &ForeignAppDirs,
    notes: &mut Vec<RowNote>,
) -> Option<ClientIdentity> {
    let certificate = written(ssl.client_certificate_path.as_deref());
    let key = written(ssl.client_key_path.as_deref());
    let mut refused = |reason| {
        notes.push(RowNote::ClientIdentityNotKept { reason });
        None
    };
    let (certificate, key) = match (certificate, key) {
        (None, None) => return None,
        (Some(certificate), Some(key)) => (certificate, key),
        _ => return refused(TlsFileReason::Incomplete),
    };
    if !caps.client_identity {
        return refused(TlsFileReason::EngineLacks);
    }
    if mode == TlsMode::Disable {
        return refused(TlsFileReason::ModeLacks);
    }
    match (absolute_path(Some(certificate), dirs), absolute_path(Some(key), dirs)) {
        (Ok(Some(certificate)), Ok(Some(key))) => Some(ClientIdentity { certificate, key }),
        _ => refused(TlsFileReason::RelativePath),
    }
}

fn map_ssh(
    ssh: &ForeignSsh,
    credentials: Option<&ForeignCredentials>,
    dirs: &ForeignAppDirs,
    notes: &mut Vec<RowNote>,
) -> SavedSshConfig {
    let auth = match ssh.auth {
        ForeignSshAuth::Password => SavedSshAuth::Password,
        ForeignSshAuth::Agent => SavedSshAuth::Agent,
        ForeignSshAuth::PrivateKey => {
            let path = absolute_path(Some(&ssh.private_key_path), dirs).unwrap_or_else(|()| {
                notes.push(RowNote::SshKeyNotKept {
                    path: ssh.private_key_path.clone(),
                });
                None
            });
            SavedSshAuth::PrivateKey {
                path,
                has_passphrase: credentials.is_some_and(|credentials| credentials.key_passphrase.is_some()),
            }
        }
    };
    let jump_hosts = ssh
        .jump_hosts
        .iter()
        .filter_map(|jump| jump_host(jump, notes))
        .collect();
    SavedSshConfig {
        port: ssh.port.filter(|port| *port != 0),
        username: Some(ssh.username.trim().to_owned()).filter(|user| !user.is_empty()),
        jump_hosts,
        ..SavedSshConfig::new(ssh.host.trim(), auth)
    }
}

// One hop of the list ssh -J takes, or None when the hop cannot be written as one.
fn jump_host(jump: &ForeignJumpHost, notes: &mut Vec<RowNote>) -> Option<SshJumpHost> {
    let host = jump.host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    let user = jump.username.trim();
    let breaks_list = |part: &str, extra: &[char]| {
        part.chars()
            .any(|c| c.is_whitespace() || c == ',' || extra.contains(&c))
    };
    if host.is_empty() || breaks_list(host, &['@', '[', ']']) || breaks_list(user, &[]) {
        notes.push(RowNote::JumpHostNotKept {
            host: jump.host.clone(),
        });
        return None;
    }
    match jump.auth {
        ForeignSshAuth::Password => notes.push(RowNote::JumpHostPasswordNotKept { host: host.to_owned() }),
        ForeignSshAuth::PrivateKey if !jump.private_key_path.trim().is_empty() => {
            notes.push(RowNote::JumpHostKeyNotKept {
                host: host.to_owned(),
                path: jump.private_key_path.clone(),
            });
        }
        ForeignSshAuth::PrivateKey | ForeignSshAuth::Agent => {}
    }
    Some(SshJumpHost::new(
        host,
        jump.port.filter(|port| *port != 0),
        Some(user.to_owned()).filter(|user| !user.is_empty()),
    ))
}

fn secrets(
    connection: &SavedConnection,
    caps: &DriverCapabilities,
    settings: &ForeignConnection,
    credentials: Option<&ForeignCredentials>,
) -> Vec<ImportedSecret> {
    let Some(credentials) = credentials else {
        return Vec::new();
    };
    let prompts = settings
        .additional_fields
        .get(PROMPT_FOR_PASSWORD)
        .is_some_and(|value| value == "true");
    let signs_in_with_password =
        !caps.is_file_based() && caps.supports(AuthMode::Password) && connection.auth_mode == AuthMode::Password;
    let ssh_auth = connection.ssh.as_ref().map(|ssh| &ssh.auth);
    let wanted = [
        (
            SecretKind::DatabasePassword,
            &credentials.password,
            signs_in_with_password && !prompts,
        ),
        (
            SecretKind::SshPassword,
            &credentials.ssh_password,
            matches!(ssh_auth, Some(SavedSshAuth::Password)),
        ),
        (
            SecretKind::SshPassphrase,
            &credentials.key_passphrase,
            matches!(ssh_auth, Some(SavedSshAuth::PrivateKey { .. })),
        ),
    ];
    wanted
        .into_iter()
        .filter(|(_, _, kept)| *kept)
        .filter_map(|(kind, secret, _)| secret.clone().map(|secret| ImportedSecret { kind, secret }))
        .collect()
}
