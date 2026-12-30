use std::fmt;
use std::path::Path;

use tablepro_core::keyspace::database_number;
use tablepro_core::{
    Credentials, FileEndpoint, NetworkEndpoint, NetworkOptions, OracleEncryption, OracleRole, TlsConfig,
};
use tablepro_process::{Program, ProgramError};
use thiserror::Error;

use super::probe::detect_flavour;
use super::{
    CliEngine, CliFlavour, CliHost, CliMongo, CliOracle, CliOracleEncryption, CliOracleRole, CliPlan, CliRefusal,
    CliRoute, CliScript, CliTarget, CliTls, CliTool, cli_route, file_through_relay, plan_cli, plan_cli_script,
};
use crate::credentials::{CredentialError, CredentialRoot, SessionDir};

impl CliEngine {
    // The core's driver ids; MySQL's driver serves MariaDB servers too, and the client's flavour tells them apart.
    pub fn from_driver_id(driver_id: &str) -> Option<Self> {
        Some(match driver_id {
            "postgres" => Self::Postgres,
            "mysql" => Self::MySql,
            "mariadb" => Self::MariaDb,
            "sqlite" => Self::Sqlite,
            "redis" => Self::Redis,
            "mongodb" => Self::MongoDb,
            "clickhouse" => Self::ClickHouse,
            "mssql" => Self::SqlServer,
            "oracle" => Self::Oracle,
            _ => return None,
        })
    }
}

// tablepro-session's RequestTarget in tablepro-core's types, its SSH config cut to whether a tunnel is in front.
#[derive(Debug, Clone, Copy)]
pub enum CliSource<'a> {
    Network {
        endpoint: &'a NetworkEndpoint,
        ssh_tunnel: bool,
        credentials: &'a Credentials,
        database: Option<&'a str>,
        // The session's `default_database`: what its driver opened when `database` names none.
        default_database: Option<&'a str>,
        tls: &'a TlsConfig,
        options: &'a NetworkOptions,
    },
    File(&'a FileEndpoint),
}

// A request carries no SOCKS, Cloud SQL, Cloudflare or tunnel command relay, and the core's own SSH tunnel holds no port
// a client can dial, so a target from a request never names a relay.
pub fn target_from_request(driver_id: &str, source: CliSource<'_>) -> Option<(CliTarget, CliRoute)> {
    let engine = CliEngine::from_driver_id(driver_id)?;
    match (engine, source) {
        (CliEngine::Sqlite, CliSource::File(file)) => {
            // A path the client could not take whole would open another file.
            let database = file.path().to_str()?.to_owned();
            let target = CliTarget {
                engine,
                host: String::new(),
                port: 0,
                database,
                user: String::new(),
                tls: CliTls::disabled(),
                redis_database: None,
                relay_port: None,
                mongo: CliMongo::default(),
                oracle: CliOracle::default(),
            };
            Some((target, CliRoute::Direct))
        }
        (CliEngine::Sqlite, CliSource::Network { .. }) | (_, CliSource::File(_)) => None,
        (
            engine,
            CliSource::Network {
                endpoint,
                ssh_tunnel,
                credentials,
                database,
                default_database,
                tls,
                options,
            },
        ) => {
            let user = match credentials {
                Credentials::Password { username, .. } => username.clone(),
                Credentials::Integrated => String::new(),
                // sqlcmd takes no ready-made token, and any other login would be someone else's.
                Credentials::AccessToken(_) => return None,
            };
            let named = database.filter(|name| !name.trim().is_empty());
            let (database, redis_database) = match engine {
                // A number the driver refuses must not open database 0 in its place.
                CliEngine::Redis => (
                    String::new(),
                    Some(database_number(database).ok()?).filter(|number| *number != 0),
                ),
                // MongoDB's driver opens a database of the login's when none is named, where mongosh would open test. It
                // trims a name the connection gives, reads a blank one as none, and keeps one it picked as listed.
                CliEngine::MongoDb => {
                    let opened = named.map(str::trim).or(default_database);
                    (opened.unwrap_or_default().to_owned(), None)
                }
                _ => {
                    let opened = named.or(default_database).or(database);
                    (opened.unwrap_or_default().to_owned(), None)
                }
            };
            let tls = CliTls {
                channel_binding: options.channel_binding,
                certificate_login: engine == CliEngine::ClickHouse && tls.client_identity.is_some(),
                ..CliTls::from(tls)
            };
            let mut mongo = match engine {
                CliEngine::MongoDb => mongo_options(options)?,
                _ => CliMongo::default(),
            };
            // The driver logged in with no database named, so in admin, and opened its default once in.
            let defaulted = named.is_none() && default_database.is_some();
            if engine == CliEngine::MongoDb && defaulted && !mongo.seed_list && mongo.auth_database.is_none() {
                mongo.auth_database = Some("admin".to_owned());
            }
            let target = CliTarget {
                engine,
                host: endpoint.named_host().into_owned(),
                port: endpoint.port(),
                database,
                user,
                tls,
                redis_database,
                relay_port: None,
                mongo,
                oracle: oracle_login(options),
            };
            let route = match ssh_tunnel {
                true => CliRoute::SshTunnel,
                false => CliRoute::Direct,
            };
            Some((target, route))
        }
    }
}

fn oracle_login(options: &NetworkOptions) -> CliOracle {
    CliOracle {
        sid: options.oracle.names_sid,
        role: match options.oracle.role {
            OracleRole::Normal => CliOracleRole::Normal,
            OracleRole::SysDba => CliOracleRole::SysDba,
            OracleRole::SysOper => CliOracleRole::SysOper,
        },
        encryption: match options.oracle.encryption {
            OracleEncryption::Accepted => CliOracleEncryption::Accepted,
            OracleEncryption::Requested => CliOracleEncryption::Requested,
            OracleEncryption::Required => CliOracleEncryption::Required,
            OracleEncryption::Rejected => CliOracleEncryption::Rejected,
        },
    }
}

// MongoDB's default port, which a member written without one takes, as the driver reads it.
const MONGO_DEFAULT_PORT: u16 = 27017;

// A member the driver would refuse must not leave the client the others alone.
fn mongo_options(options: &NetworkOptions) -> Option<CliMongo> {
    let more_hosts = options
        .more_hosts(MONGO_DEFAULT_PORT)
        .ok()?
        .into_iter()
        .map(|endpoint| CliHost {
            host: endpoint.host().to_owned(),
            port: endpoint.port(),
        })
        .collect();
    Some(CliMongo {
        auth_database: options.auth_database().map(str::to_owned),
        seed_list: options.dns_seed_list,
        replica_set: options.replica_set().map(str::to_owned),
        more_hosts,
        options: Vec::new(),
    })
}

// `tool` is the client's absolute path.
#[derive(Clone, Copy)]
pub struct CliOpen<'a> {
    pub target: &'a CliTarget,
    pub route: CliRoute,
    pub secret: Option<&'a str>,
    pub tool: &'a Path,
    pub roots_file: Option<&'a Path>,
    pub credential_root: &'a Path,
}

impl fmt::Debug for CliOpen<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CliOpen")
            .field("target", self.target)
            .field("route", &self.route)
            .field("secret", &self.secret.map(|_| ".."))
            .field("tool", &self.tool)
            .field("roots_file", &self.roots_file)
            .field("credential_root", &self.credential_root)
            .finish()
    }
}

// For `SessionConfig::apply_cli`, which writes the plan's files into the folder.
#[derive(Debug)]
pub struct CliLaunch {
    pub plan: CliPlan,
    pub credentials: SessionDir,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CliPrepareError {
    #[error(transparent)]
    Refused(#[from] CliRefusal),

    #[error(transparent)]
    Program(#[from] ProgramError),

    #[error(transparent)]
    Credentials(#[from] CredentialError),
}

impl CliPrepareError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Refused(refusal) => refusal.code(),
            Self::Program(error) => error.code(),
            Self::Credentials(error) => error.code(),
        }
    }
}

// Runs the client's `--version` for an engine whose clients share a name, so call it off the UI thread.
pub fn prepare(open: &CliOpen<'_>) -> Result<CliLaunch, CliPrepareError> {
    prepare_with(open, None)
}

// The client runs the script from the launch's folder, then exits.
pub fn prepare_script(open: &CliOpen<'_>, script: &CliScript) -> Result<CliLaunch, CliPrepareError> {
    prepare_with(open, Some(script))
}

fn prepare_with(open: &CliOpen<'_>, script: Option<&CliScript>) -> Result<CliLaunch, CliPrepareError> {
    cli_route(open.route, open.target.relay_port.is_some())?;
    file_through_relay(open.target)?;
    let program = Program::absolute(open.tool)?;
    let flavour = match open.target.engine.probes_version() {
        true => detect_flavour(&program),
        false => CliFlavour::Unidentified,
    };
    let credentials = CredentialRoot::acquire(open.credential_root)?.session_dir()?;
    let tool = CliTool { program, flavour };
    let folder = credentials.path();
    let plan = match script {
        Some(script) => plan_cli_script(open.target, open.secret, &tool, open.roots_file, folder, script),
        None => plan_cli(open.target, open.secret, &tool, open.roots_file, folder),
    }?;
    Ok(CliLaunch { plan, credentials })
}
