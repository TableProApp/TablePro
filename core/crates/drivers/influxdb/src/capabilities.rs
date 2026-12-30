use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

pub(crate) const DEFAULT_PORT: u16 = 8086;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    // A token signs in with no user name; a 1.x login puts a user name
    // beside its password.
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        // The port is plaintext HTTP unless the server is set up for TLS.
        default_mode: TlsMode::Disable,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // InfluxDB has no read-only session, and the driver offers no grid
    // save or structure change, so every request it sends is a read.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Each InfluxQL statement is its own HTTP request with no transaction.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[ObjectKind::Table],
    database_required: false,
    network_options: &[],
    // The server stops a query when its HTTP request is dropped.
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Relational);
        assert_eq!(CAPABILITIES.default_port(), Some(8086));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(!CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("InfluxDB offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(tls.server_name_override, ServerNameOverride::AnyRoute);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.script_execution, ScriptExecution::SingleStatement);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert!(!CAPABILITIES.database_required);
    }
}
