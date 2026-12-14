use std::fmt;
use std::path::Path;

use tablepro_core::keyspace::database_number;
use tablepro_core::{Credentials, FileEndpoint, NetworkEndpoint, TlsConfig, is_local_socket_host};
use tablepro_process::{Program, ProgramError};
use thiserror::Error;

use super::probe::detect_flavour;
use super::{CliEngine, CliFlavour, CliPlan, CliRefusal, CliRoute, CliTarget, CliTls, CliTool, cli_route, plan_cli};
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
        tls: &'a TlsConfig,
        channel_binding: bool,
    },
    File(&'a FileEndpoint),
}

// A request carries no SOCKS, Cloud SQL, Cloudflare or tunnel command relay; the saved connection's owner refuses those.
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
                tls,
                channel_binding,
            },
        ) => {
            let user = match credentials {
                Credentials::Password { username, .. } => username.clone(),
                Credentials::Integrated => String::new(),
            };
            let (database, redis_database) = match engine {
                // A number the driver refuses must not open database 0 in its place.
                CliEngine::Redis => (
                    String::new(),
                    Some(database_number(database).ok()?).filter(|number| *number != 0),
                ),
                _ => (database.unwrap_or_default().to_owned(), None),
            };
            let mut tls = CliTls {
                channel_binding,
                ..CliTls::from(tls)
            };
            // The MySQL driver checks a socket's server as `localhost` when no name is given, so that name is none.
            let socket =
                matches!(engine, CliEngine::MySql | CliEngine::MariaDb) && is_local_socket_host(endpoint.host());
            if socket
                && tls
                    .server_name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case("localhost"))
            {
                tls.server_name = None;
            }
            let target = CliTarget {
                engine,
                host: endpoint.host().to_owned(),
                port: endpoint.port(),
                database,
                user,
                tls,
                redis_database,
            };
            let route = match ssh_tunnel {
                true => CliRoute::SshTunnel,
                false => CliRoute::Direct,
            };
            Some((target, route))
        }
    }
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

// Runs the client's `--version` for a MySQL-family engine, so call it off the UI thread.
pub fn prepare(open: &CliOpen<'_>) -> Result<CliLaunch, CliPrepareError> {
    cli_route(open.route)?;
    let program = Program::absolute(open.tool)?;
    let flavour = match open.target.engine {
        CliEngine::MySql | CliEngine::MariaDb => detect_flavour(&program),
        CliEngine::Postgres | CliEngine::Sqlite | CliEngine::Redis => CliFlavour::Unidentified,
    };
    let credentials = CredentialRoot::acquire(open.credential_root)?.session_dir()?;
    let plan = plan_cli(
        open.target,
        open.secret,
        &CliTool { program, flavour },
        open.roots_file,
        credentials.path(),
    )?;
    Ok(CliLaunch { plan, credentials })
}
