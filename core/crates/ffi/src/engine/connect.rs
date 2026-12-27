use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::{
    ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver, DriverError,
    LivenessPolicy, NetworkEndpoint, NetworkOptions, NetworkTarget, TimeoutPhase, Transport, WorkspaceSettings,
};
use tablepro_net::DirectTcpTransport;
use tablepro_session::ConnectError;
use tokio_util::sync::CancellationToken;

use super::session::EngineSession;
use super::tunnel::{AppTunnel, EngineForwarder};
use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::library::{OracleLoginRecord, TlsSettings, tls_config};
use crate::runtime::{on_runtime, tasks};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineOptions {
    pub driver_id: String,
    pub host: String,
    pub port: u16,
    // The port on this machine where the app's own tunnel to `host` listens.
    pub tunnel_port: Option<u16>,
    pub username: String,
    // The service name, or the SID where the login says so.
    pub database: String,
    pub tls: TlsSettings,
    pub oracle: Option<OracleLoginRecord>,
    // For the whole connect. None takes the core's own limits for each step.
    pub connect_timeout_ms: Option<u64>,
    // For each run that names no limit of its own. The catalog has the core's.
    pub statement_timeout_ms: Option<u64>,
    // The app's version, as the server lists its sessions.
    pub client_version: String,
}

// Without a `forwarder`, a server behind `tunnel_port` that names another address is not followed.
#[uniffi::export]
pub async fn connect_engine(
    options: EngineOptions,
    password: SecretString,
    forwarder: Option<Box<dyn EngineForwarder>>,
    cancel: Option<Arc<CancelToken>>,
) -> Result<Arc<EngineSession>, CoreError> {
    let tasks = tasks()?;
    let cancel = token(cancel);
    let running = tasks.clone();
    on_runtime(&tasks, async move {
        let driver = crate::drivers::registry()
            .get(&options.driver_id)
            .ok_or_else(|| ConnectError::UnknownDriver(options.driver_id.clone()))?;
        let budget = options.connect_timeout_ms.map(Duration::from_millis);
        let connect = connect_options(&options, password, forwarder.map(Arc::from), budget)?;
        let connection = within(budget, &cancel, &*driver, connect).await?;
        let statement_timeout = options.statement_timeout_ms.map(Duration::from_millis);
        Ok(Arc::new(EngineSession::new(
            driver,
            connection,
            running,
            statement_timeout,
        )))
    })
    .await
}

fn connect_options(
    options: &EngineOptions,
    password: SecretString,
    forwarder: Option<Arc<dyn EngineForwarder>>,
    budget: Option<Duration>,
) -> Result<ConnectOptions, CoreError> {
    let liveness = match budget {
        Some(budget) => LivenessPolicy::DESKTOP.within_connect_budget(budget),
        None => LivenessPolicy::DESKTOP,
    };
    let service = NetworkEndpoint::new(&options.host, options.port).map_err(DriverError::from)?;
    let transport: Arc<dyn Transport> = match options.tunnel_port {
        Some(port) => Arc::new(AppTunnel::new(service, port, &liveness, forwarder).map_err(DriverError::from)?),
        None => Arc::new(DirectTcpTransport::new(service, &liveness)),
    };
    let database = options.database.trim();
    Ok(ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport,
            credentials: Credentials::Password {
                username: options.username.trim().to_owned(),
                password,
            },
            database: (!database.is_empty()).then(|| database.to_owned()),
            tls: tls_config(&options.tls)?,
            options: NetworkOptions {
                oracle: options.oracle.map(Into::into).unwrap_or_default(),
                ..NetworkOptions::default()
            },
        }),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness,
        environment: ConnectEnvironment::new(options.client_version.clone()),
    })
}

// The budget covers a slow lookup, dial and login together, where the driver's own limits cover each of them.
async fn within(
    budget: Option<Duration>,
    cancel: &CancellationToken,
    driver: &dyn DatabaseDriver,
    options: ConnectOptions,
) -> Result<Arc<dyn Connection>, DriverError> {
    let connecting = driver.connect(options, cancel.clone());
    match budget {
        None => connecting.await,
        Some(budget) => tokio::time::timeout(budget, connecting)
            .await
            .unwrap_or(Err(DriverError::Timeout {
                phase: TimeoutPhase::Connect,
                server_cancelled: false,
            })),
    }
}
