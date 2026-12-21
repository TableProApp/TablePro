mod connection;
mod dialect;
mod editor;
mod protocol;

use std::sync::Arc;

use async_trait::async_trait;
use secrecy::ExposeSecret;
use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, ConfigError, ConnectOptions, ConnectTarget, Connection, Credentials, DataModel,
    DatabaseDriver, DriverCapabilities, DriverError, EndpointKind, EstimateQuality, ReadOnlyEnforcement,
    ScriptExecution, ServerInfo, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, TransportRoute,
    UnsupportedFeature, WriteAtomicity,
};
use tokio_util::sync::CancellationToken;

pub use dialect::HanaDialect;

use connection::HanaConnection;
use protocol::{ConnectConfig, HanaClient};

const TLS_MODES: &[TlsMode] = &[TlsMode::Disable, TlsMode::Prefer, TlsMode::Require, TlsMode::VerifyFull];
const OBJECT_KINDS: &[ObjectKind] = &[
    ObjectKind::Table,
    ObjectKind::View,
    ObjectKind::Procedure,
    ObjectKind::Function,
    ObjectKind::Trigger,
];

static TLS_CAPABILITIES: TlsCapabilities = TlsCapabilities {
    modes: TLS_MODES,
    default_mode: TlsMode::VerifyFull,
    tls_ports: &[],
    ca_file: true,
    client_identity: true,
    server_name_override: ServerNameOverride::AnyRoute,
};

static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Relational,
    endpoint: EndpointKind::Network { default_port: 30015 },
    auth_modes: &[AuthMode::Password],
    username_required: true,
    tls: Some(TLS_CAPABILITIES),
    read_only: ReadOnlyEnforcement::ClientGuard,
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Unavailable,
    object_kinds: OBJECT_KINDS,
    database_required: false,
    network_options: &[],
    statement_stop: StatementStop::Server,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct HanaDriver;

#[async_trait]
impl DatabaseDriver for HanaDriver {
    fn id(&self) -> &'static str {
        "hana"
    }
    fn display_name(&self) -> &'static str {
        "SAP HANA"
    }
    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    async fn connect(
        &self,
        options: ConnectOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn Connection>, DriverError> {
        let ConnectTarget::Network(target) = options.target else {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::DatabaseFile,
            });
        };
        target
            .tls
            .validate(&TLS_CAPABILITIES, target.transport.kind().class())?;
        let TransportRoute::Tcp(endpoint) = target.transport.route() else {
            return Err(DriverError::Config(ConfigError::NetworkOptionUnsupported));
        };
        let Credentials::Password {
            ref username,
            ref password,
        } = target.credentials
        else {
            return Err(DriverError::Config(ConfigError::AuthModeUnsupported));
        };
        let identity = target.tls.client_identity.as_ref();
        let config = ConnectConfig {
            host: endpoint.host().to_owned(),
            port: endpoint.port(),
            username: username.clone(),
            password: password.expose_secret().to_owned(),
            schema: target.database.clone().unwrap_or_default(),
            // VerifyCa is not in TLS_MODES, so `validate` rejects it before
            // we reach here; fold it in with the strictest mode.
            tls_mode: match target.tls.mode {
                TlsMode::Disable => "disabled",
                TlsMode::Prefer => "preferred",
                TlsMode::Require => "required",
                TlsMode::VerifyCa | TlsMode::VerifyFull | TlsMode::Strict => "verifyIdentity",
            }
            .to_owned(),
            tls_server_name: target.tls_server_name().to_owned(),
            ca_certificate_path: target
                .tls
                .ca_file
                .as_ref()
                .map_or_else(String::new, |p| p.to_string_lossy().into_owned()),
            client_certificate_path: identity
                .map_or_else(String::new, |i| i.certificate.to_string_lossy().into_owned()),
            client_key_path: identity.map_or_else(String::new, |i| i.key.to_string_lossy().into_owned()),
            connect_timeout_seconds: options.liveness.login_timeout.as_secs_f64(),
        };
        let client = tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            result = HanaClient::connect(config.clone()) => result?,
        };
        let server = version_info(&client.server_version);
        Ok(Arc::new(HanaConnection::new(
            client,
            config,
            server,
            options.workspace_settings.read_only,
        )))
    }
}

fn version_info(version: &str) -> ServerInfo {
    let mut numbers = version.split('.').filter_map(|p| p.parse::<u32>().ok());
    ServerInfo::new(
        "SAP HANA",
        version,
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_metadata_matches_hana() {
        assert_eq!(HanaDriver.id(), "hana");
        assert_eq!(HanaDriver.display_name(), "SAP HANA");
        assert_eq!(HanaDriver.capabilities().default_port(), Some(30015));
        assert!(HanaDriver.capabilities().object_kinds.contains(&ObjectKind::Procedure));
    }

    #[test]
    fn version_info_splits_the_server_version() {
        let server = version_info("2.00.059.00");
        assert_eq!(server.major, 2);
        assert_eq!(server.minor, 0);
    }
}
