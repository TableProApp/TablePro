// What to start for a saved connection's own command-line client: argv, environment and credential files, as data.
// The secret goes only into a credential file or the child's environment, never into argv.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Command;

use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::{SafeModeLevel, TlsConfig, TlsMode, WriteGate};
use tablepro_process::Program;
use thiserror::Error;
use zeroize::Zeroizing;

mod clickhouse;
mod clients;
mod mongo;
mod mysql;
mod oracle;
mod postgres;
mod prepare;
mod probe;
mod redis;
mod run_file;
mod sqlserver;

pub use clients::{flavour_named, offered_clients, refused_by_every_client, same_client};
pub use prepare::{CliLaunch, CliOpen, CliPrepareError, CliSource, prepare, prepare_script, target_from_request};
pub use probe::{classify_flavour, detect_flavour, version_argument};
pub use run_file::{CliScript, plan_cli_script};

// Where the app's own relays listen on this machine.
const RELAY_ADDRESS: &str = "127.0.0.1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliEngine {
    Postgres,
    MySql,
    MariaDb,
    Sqlite,
    Redis,
    MongoDb,
    ClickHouse,
    SqlServer,
    // No core driver serves Oracle, so only an app with its own builds this target.
    Oracle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliTarget {
    pub engine: CliEngine,
    pub host: String,
    pub port: u16,
    // The database's name, or for SQLite the file's absolute path.
    pub database: String,
    pub user: String,
    pub tls: CliTls,
    pub redis_database: Option<u32>,
    // A port of the app's own relay on 127.0.0.1, such as an SSH tunnel's forward, which the client dials in place of
    // host and port. host still names the server, for TLS and the client's password lookup.
    pub relay_port: Option<u16>,
    pub mongo: CliMongo,
    pub oracle: CliOracle,
}

// What a MongoDB connection names beyond its host, as the core's driver reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliMongo {
    pub auth_database: Option<String>,
    // The host names a DNS seed list, which the client resolves to the servers.
    pub seed_list: bool,
    pub replica_set: Option<String>,
    // Members after the host, each a seed the client finds the set from.
    pub more_hosts: Vec<CliHost>,
    // URI options the connection adds, such as readPreference. The plan takes the ones its client needs and knows.
    pub options: Vec<CliMongoOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliMongoOption {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliHost {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CliOracle {
    // The database names a SID, not a service.
    pub sid: bool,
    pub role: CliOracleRole,
    pub encryption: CliOracleEncryption,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CliOracleRole {
    #[default]
    Normal,
    SysDba,
    SysOper,
}

// Oracle's native network encryption and checksum level, as SQLNET.ENCRYPTION_CLIENT spells it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CliOracleEncryption {
    Rejected,
    #[default]
    Accepted,
    Requested,
    Required,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliTls {
    pub mode: TlsMode,
    pub ca_file: Option<PathBuf>,
    pub client_cert: Option<PathBuf>,
    pub client_key: Option<PathBuf>,
    pub server_name: Option<String>,
    // Refuse a login the server does not bind to the TLS session, as the connection's driver does.
    pub channel_binding: bool,
    // The client certificate is the login, so the server is sent no password, as the core's ClickHouse driver sends none.
    pub certificate_login: bool,
}

impl CliTarget {
    // The address and port the client connects to.
    fn dialled(&self) -> (&str, u16) {
        match self.relay_port {
            Some(port) => (RELAY_ADDRESS, port),
            None => (self.host.as_str(), self.port),
        }
    }

    // A name to check that differs from the host; with TLS off there is no certificate to check it against.
    fn server_name_override(&self) -> Option<&str> {
        let tls = &self.tls;
        tls.server_name
            .as_deref()
            .filter(|name| tls.mode.encrypts() && !name.is_empty() && !name.eq_ignore_ascii_case(&self.host))
    }

    // The name the connection's driver checks the server's certificate against.
    fn checked_name(&self) -> &str {
        self.server_name_override().unwrap_or(&self.host)
    }
}

impl CliTls {
    pub fn disabled() -> Self {
        Self {
            mode: TlsMode::Disable,
            ca_file: None,
            client_cert: None,
            client_key: None,
            server_name: None,
            channel_binding: false,
            certificate_login: false,
        }
    }
}

impl From<&TlsConfig> for CliTls {
    fn from(config: &TlsConfig) -> Self {
        Self {
            mode: config.mode,
            ca_file: config.ca_file.clone(),
            client_cert: config
                .client_identity
                .as_ref()
                .map(|identity| identity.certificate.clone()),
            client_key: config.client_identity.as_ref().map(|identity| identity.key.clone()),
            server_name: config.server_name.clone(),
            channel_binding: false,
            certificate_login: false,
        }
    }
}

// MySQL's and MariaDB's clients take different TLS options and either can sit at `mysql`. Two sqlcmd builds check
// another server name differently, and one took strict TLS only from its version 18, and all sit at `sqlcmd`. Every
// other engine has one client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliFlavour {
    MySql,
    MariaDb,
    // The sqlcmd built on Go from version 1.9 on, the first that checks exactly the name -F gives.
    GoSqlcmd,
    // The ODBC sqlcmd from version 18 on, the first with strict TLS.
    OdbcSqlcmd,
    Unidentified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliTool {
    pub program: Program,
    pub flavour: CliFlavour,
}

#[derive(Clone, PartialEq, Eq)]
pub enum CliEnvValue {
    Plain(OsString),
    Secret(Zeroizing<String>),
}

impl fmt::Debug for CliEnvValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(value) => formatter.debug_tuple("Plain").field(value).finish(),
            Self::Secret(_) => formatter.write_str("Secret(..)"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliEnvVar {
    pub name: &'static str,
    pub value: CliEnvValue,
}

// Written into the plan's credential folder under `name`, which the argv or environment already names.
#[derive(Clone, PartialEq, Eq)]
pub struct CredentialFile {
    pub name: &'static str,
    pub contents: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for CredentialFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CredentialFile")
            .field("name", &self.name)
            .field("bytes", &self.contents.len())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliPlan {
    pub program: Program,
    pub args: Vec<OsString>,
    // Inherited variables that would send another password or move the target the plan names.
    pub env_remove: Vec<&'static str>,
    pub env: Vec<CliEnvVar>,
    pub files: Vec<CredentialFile>,
}

impl CliPlan {
    pub fn apply(&self, command: &mut Command) {
        command.args(&self.args);
        for name in &self.env_remove {
            command.env_remove(name);
        }
        for variable in &self.env {
            match &variable.value {
                CliEnvValue::Plain(value) => command.env(variable.name, value),
                CliEnvValue::Secret(value) => command.env(variable.name, value.as_str()),
            };
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliClient {
    Psql,
    MySql,
    MariaDb,
    // A mysql-family client whose `--version` named neither family.
    MySqlUnidentified,
    RedisCli,
    Sqlite3,
    Mongosh,
    ClickHouseClient,
    Sqlcmd,
    // An ODBC sqlcmd before 18, a Go one before 1.9, or one that named no version.
    SqlcmdUnidentified,
    Sqlplus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliField {
    Host,
    User,
    Database,
    Password,
    ServerName,
    CaFile,
    ClientCert,
    ClientKey,
    RootsFile,
    CredentialDir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliRoute {
    Direct,
    SshTunnel,
    Socks,
    CloudSql,
    Cloudflare,
    TunnelCommand,
    RemoteFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CliRefusal {
    #[error("the client cannot reach the server through {route:?}")]
    RouteUnsupported { route: CliRoute },

    #[error("{field:?} holds a character the client cannot take")]
    ControlCharacter { field: CliField },

    #[error("{field:?} is empty")]
    MissingField { field: CliField },

    #[error("{field:?} is not an absolute path")]
    NotAbsolute { field: CliField },

    #[error("{} is not a file", .path.display())]
    MissingFile { path: PathBuf },

    #[error("{client:?} cannot keep TLS mode {mode:?}")]
    TlsModeUnsupported { client: CliClient, mode: TlsMode },

    #[error("{client:?} cannot check a server name other than the host it dials")]
    ServerNameUnsupported { client: CliClient },

    #[error("TLS mode {mode:?} checks the certificate and no trusted roots were given")]
    TrustRootsMissing { mode: TlsMode },

    #[error("{client:?} would read the comma in the host as a list of hosts")]
    HostListUnsupported { client: CliClient },

    #[error("the client speaks ClickHouse's native protocol, and HTTP port {port} names no native port it knows")]
    NoNativePort { port: u16 },

    #[error("{client:?} cannot present a client certificate")]
    ClientIdentityUnsupported { client: CliClient },

    #[error("{client:?} checks certificates against the system's store, not the connection's CA file")]
    CaFileUnsupported { client: CliClient },

    #[error("{client:?} reaches one server through a relay, and the connection names several")]
    HostsNotRelayed { client: CliClient },

    #[error("{client:?} cannot take the host as the connection writes it")]
    HostUnsupported { client: CliClient },

    #[error("{client:?} runs no file")]
    FileModeUnsupported { client: CliClient },
}

impl CliRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::RouteUnsupported { .. } => "cli.route_unsupported",
            Self::ControlCharacter { .. } => "cli.control_character",
            Self::MissingField { .. } => "cli.missing_field",
            Self::NotAbsolute { .. } => "cli.not_absolute",
            Self::MissingFile { .. } => "cli.missing_file",
            Self::TlsModeUnsupported { .. } => "cli.tls_mode_unsupported",
            Self::ServerNameUnsupported { .. } => "cli.server_name_unsupported",
            Self::TrustRootsMissing { .. } => "cli.trust_roots_missing",
            Self::HostListUnsupported { .. } => "cli.host_list_unsupported",
            Self::NoNativePort { .. } => "cli.no_native_port",
            Self::ClientIdentityUnsupported { .. } => "cli.client_identity_unsupported",
            Self::CaFileUnsupported { .. } => "cli.ca_file_unsupported",
            Self::HostsNotRelayed { .. } => "cli.hosts_not_relayed",
            Self::HostUnsupported { .. } => "cli.host_unsupported",
            Self::FileModeUnsupported { .. } => "cli.file_mode_unsupported",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliGate {
    Run,
    Confirm { asks_for_proof: bool },
    Refuse,
}

// A client can write anything, so it passes Safe Mode as one write would.
pub fn cli_gate(level: SafeModeLevel) -> CliGate {
    match level.gate(StatementAccess::Write) {
        WriteGate::Run => CliGate::Run,
        WriteGate::Confirm => CliGate::Confirm {
            asks_for_proof: level.asks_for_proof(),
        },
        WriteGate::Refuse => CliGate::Refuse,
    }
}

// A direct client dials the host itself. One behind a tunnel or proxy reaches the same server only through the relay
// the app holds for the session on 127.0.0.1, so it needs that relay's port. A remote file has no server to dial.
pub fn cli_route(route: CliRoute, relayed: bool) -> Result<(), CliRefusal> {
    match (route, relayed) {
        (CliRoute::Direct, false)
        | (
            CliRoute::SshTunnel | CliRoute::Socks | CliRoute::CloudSql | CliRoute::Cloudflare | CliRoute::TunnelCommand,
            true,
        ) => Ok(()),
        (route, _) => Err(CliRefusal::RouteUnsupported { route }),
    }
}

// sqlite3 opens a path on this machine, so a SQLite database behind a relay is a remote file to it.
pub(super) fn file_through_relay(target: &CliTarget) -> Result<(), CliRefusal> {
    match (target.engine, target.relay_port) {
        (CliEngine::Sqlite, Some(_)) => Err(CliRefusal::RouteUnsupported {
            route: CliRoute::RemoteFile,
        }),
        _ => Ok(()),
    }
}

// What plan_cli refuses from the target alone, before a secret, a tool or a file: an offer lists only a client this
// accepts, and plan_cli runs it first. It never touches the file system, since the offer runs on the app's UI thread.
pub fn check_cli(target: &CliTarget, flavour: CliFlavour) -> Result<(), CliRefusal> {
    file_through_relay(target)?;
    let tls = &target.tls;
    // The Redis driver trims the name before it logs in, and so does the plan, so only what is left must be one line.
    let user = match target.engine {
        CliEngine::Redis => target.user.trim(),
        _ => target.user.as_str(),
    };
    for (field, text) in [
        (CliField::Host, target.host.as_str()),
        (CliField::User, user),
        (CliField::Database, target.database.as_str()),
        (CliField::ServerName, tls.server_name.as_deref().unwrap_or_default()),
    ] {
        refuse_line_breaks(field, text.as_bytes())?;
    }
    for (field, path) in [
        (CliField::CaFile, tls.ca_file.as_deref()),
        (CliField::ClientCert, tls.client_cert.as_deref()),
        (CliField::ClientKey, tls.client_key.as_deref()),
    ] {
        if let Some(path) = path {
            check_path(field, path)?;
        }
    }
    if target.engine != CliEngine::Sqlite && target.host.is_empty() {
        return Err(CliRefusal::MissingField { field: CliField::Host });
    }
    match target.engine {
        CliEngine::Postgres => postgres::check(target),
        CliEngine::MySql | CliEngine::MariaDb => mysql::check(target, flavour),
        CliEngine::Redis => redis::check(target),
        CliEngine::Sqlite => sqlite_database(target).map(drop),
        CliEngine::MongoDb => mongo::check(target),
        CliEngine::ClickHouse => clickhouse::check(target),
        CliEngine::SqlServer => sqlserver::check(target, flavour),
        CliEngine::Oracle => oracle::check(target),
    }
}

pub fn plan_cli(
    target: &CliTarget,
    secret: Option<&str>,
    tool: &CliTool,
    roots_file: Option<&Path>,
    credential_dir: &Path,
) -> Result<CliPlan, CliRefusal> {
    check_cli(target, tool.flavour)?;
    let inputs = Inputs {
        target,
        secret: secret.filter(|secret| !secret.is_empty()),
        tool,
        roots_file,
        credential_dir,
    };
    inputs.check()?;
    match target.engine {
        CliEngine::Postgres => postgres::plan(&inputs),
        CliEngine::MySql | CliEngine::MariaDb => mysql::plan(&inputs),
        CliEngine::Redis => redis::plan(&inputs),
        CliEngine::Sqlite => sqlite(&inputs),
        CliEngine::MongoDb => mongo::plan(&inputs),
        CliEngine::ClickHouse => clickhouse::plan(&inputs),
        CliEngine::SqlServer => sqlserver::plan(&inputs),
        CliEngine::Oracle => oracle::plan(&inputs),
    }
}

struct Inputs<'a> {
    target: &'a CliTarget,
    secret: Option<&'a str>,
    tool: &'a CliTool,
    roots_file: Option<&'a Path>,
    credential_dir: &'a Path,
}

impl Inputs<'_> {
    fn check(&self) -> Result<(), CliRefusal> {
        if self.secret.is_some_and(|secret| secret.contains('\0')) {
            return Err(CliRefusal::ControlCharacter {
                field: CliField::Password,
            });
        }
        if let Some(roots) = self.roots_file {
            check_path(CliField::RootsFile, roots)?;
        }
        check_path(CliField::CredentialDir, self.credential_dir)
    }

    // The certificate the client checks the server's against: the connection's own CA file, else the platform's roots
    // the app wrote out, since the core checks against those when no file is named.
    fn trust_roots(&self) -> Result<Option<&Path>, CliRefusal> {
        let tls = &self.target.tls;
        if !tls.mode.verifies_certificate() {
            return Ok(None);
        }
        tls.ca_file
            .as_deref()
            .or(self.roots_file)
            .map(Some)
            .ok_or(CliRefusal::TrustRootsMissing { mode: tls.mode })
    }

    // A certificate and key sent over a connection with TLS off are never read, so neither is passed.
    fn client_identity(&self) -> Identity<'_> {
        let tls = &self.target.tls;
        let encrypts = tls.mode.encrypts();
        Identity {
            certificate: tls.client_cert.as_deref().filter(|_| encrypts),
            key: tls.client_key.as_deref().filter(|_| encrypts),
        }
    }

    fn credential_path(&self, name: &str) -> OsString {
        self.credential_dir.join(name).into_os_string()
    }
}

struct Identity<'a> {
    certificate: Option<&'a Path>,
    key: Option<&'a Path>,
}

fn sqlite(inputs: &Inputs<'_>) -> Result<CliPlan, CliRefusal> {
    let path = sqlite_database(inputs.target)?;
    // sqlite3 creates a missing file, which would open an empty database in its place.
    if !path.is_file() {
        return Err(CliRefusal::MissingFile { path: path.to_owned() });
    }
    Ok(CliPlan {
        program: inputs.tool.program.clone(),
        args: vec![path.as_os_str().to_owned()],
        env_remove: Vec::new(),
        env: Vec::new(),
        files: Vec::new(),
    })
}

fn sqlite_database(target: &CliTarget) -> Result<&Path, CliRefusal> {
    let database = &target.database;
    if database.is_empty() {
        return Err(CliRefusal::MissingField {
            field: CliField::Database,
        });
    }
    let path = Path::new(database);
    // An absolute path never starts with `-`, so sqlite3 cannot read it as an option.
    if !path.is_absolute() {
        return Err(CliRefusal::NotAbsolute {
            field: CliField::Database,
        });
    }
    Ok(path)
}

fn refuse_line_breaks(field: CliField, bytes: &[u8]) -> Result<(), CliRefusal> {
    match bytes.iter().any(|byte| matches!(byte, b'\0' | b'\r' | b'\n')) {
        true => Err(CliRefusal::ControlCharacter { field }),
        false => Ok(()),
    }
}

fn check_path(field: CliField, path: &Path) -> Result<(), CliRefusal> {
    refuse_line_breaks(field, path.as_os_str().as_encoded_bytes())?;
    match path.is_absolute() {
        true => Ok(()),
        false => Err(CliRefusal::NotAbsolute { field }),
    }
}

fn is_ip_address(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
}

fn is_loopback_address(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok_and(|address| address.is_loopback())
}

fn joined(flag: &str, value: impl AsRef<OsStr>) -> OsString {
    let mut joined = OsString::from(flag);
    joined.push(value);
    joined
}

fn plain(name: &'static str, value: impl Into<OsString>) -> CliEnvVar {
    CliEnvVar {
        name,
        value: CliEnvValue::Plain(value.into()),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_engines;
#[cfg(test)]
mod tests_run_file;
