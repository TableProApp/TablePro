//! StarRocks: an OLAP engine that speaks the MySQL wire, reached by the
//! same sqlx connection and pool as MySQL. Its driver forces the
//! StarRocks flavour, which sets only the session statements StarRocks
//! accepts and keeps the structure tab read-only.

use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, ConnectOptions, ConnectTarget, Connection, DatabaseDriver, DriverCapabilities,
    DriverError, EndpointKind, EngineCategory, EstimateQuality, ReadOnlyEnforcement, ScriptExecution,
    ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, UnsupportedFeature, WriteAtomicity,
};
use tokio_util::sync::CancellationToken;

use crate::connection::MysqlConnection;
use crate::errors::map_pool_error;
use crate::flavour::MySqlFlavour;
use crate::mysql_manager::build_pool;
use crate::physical::MysqlEndpoint;
use crate::session_statements::SessionLimits;

/// The MySQL-protocol query port a StarRocks frontend listens on.
pub(crate) const DEFAULT_PORT: u16 = 9030;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: tablepro_core::DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    username_required: true,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Prefer, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Prefer,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::SshForwardOnly,
    }),
    // A read-only workspace refuses saves in the write path. StarRocks
    // sends no session statement to prove the session read-only.
    read_only: ReadOnlyEnforcement::SessionDefault,
    // StarRocks has no multi-statement transaction before 3.5, so a save
    // is reported one statement at a time.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::NativeBatch,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[ObjectKind::Table, ObjectKind::View],
    database_required: false,
    network_options: &[],
    statement_stop: StatementStop::Server,
};

/// StarRocks over sqlx, reached through whatever route the target's
/// transport leads to.
#[derive(Debug, Default, Clone, Copy)]
pub struct StarRocksDriver;

#[async_trait]
impl DatabaseDriver for StarRocksDriver {
    fn id(&self) -> &'static str {
        "starrocks"
    }

    fn display_name(&self) -> &'static str {
        "StarRocks"
    }

    fn capabilities(&self) -> &'static DriverCapabilities {
        &CAPABILITIES
    }

    fn category(&self) -> EngineCategory {
        EngineCategory::Analytical
    }

    async fn connect(
        &self,
        options: ConnectOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn Connection>, DriverError> {
        let ConnectTarget::Network(target) = &options.target else {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::DatabaseFile,
            });
        };
        if let Some(tls) = CAPABILITIES.tls.as_ref() {
            target.tls.validate(tls, target.transport.kind().class())?;
        }
        let (setup_target, liveness) = (target.clone(), options.liveness);
        let endpoint = Arc::new(
            tablepro_net::tls::set_up_off_runtime(move || {
                MysqlEndpoint::new(&setup_target, liveness)
                    .map(|endpoint| endpoint.with_expected_flavour(MySqlFlavour::StarRocks))
            })
            .await?,
        );
        let pool = build_pool(endpoint.clone(), SessionLimits::workspace(&options.workspace_settings))?;
        // The first pool member is opened here, so a connect fails with
        // the reason the server gave and a cancel abandons the login.
        let opening = async {
            let first = pool.get().await.map_err(|error| map_pool_error(&error))?;
            Ok::<_, DriverError>((first.flavour, first.version.clone()))
        };
        let opened = tokio::select! {
            () = cancel.cancelled() => Err(DriverError::Cancelled),
            opened = opening => opened,
        };
        match opened {
            Ok((flavour, version)) => Ok(Arc::new(MysqlConnection::new(
                endpoint,
                pool,
                options.workspace_settings,
                flavour,
                flavour.server_info(&version),
            ))),
            Err(error) => {
                pool.close();
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_metadata() {
        assert_eq!(StarRocksDriver.id(), "starrocks");
        assert_eq!(StarRocksDriver.display_name(), "StarRocks");
        assert_eq!(StarRocksDriver.category(), EngineCategory::Analytical);
        assert_eq!(StarRocksDriver.capabilities().default_port(), Some(9030));
        assert!(!StarRocksDriver.capabilities().database_required);
    }

    #[test]
    fn capabilities_report_what_starrocks_does() {
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert_eq!(CAPABILITIES.dml_writes, WriteAtomicity::StatementByStatement);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Server);
        assert_eq!(CAPABILITIES.object_kinds, &[ObjectKind::Table, ObjectKind::View]);
        assert!(CAPABILITIES.network_options.is_empty());
    }
}
