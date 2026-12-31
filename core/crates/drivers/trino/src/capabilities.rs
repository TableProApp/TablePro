use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DriverCapabilities, EndpointKind, EstimateQuality, ReadOnlyEnforcement,
    ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// The coordinator's HTTP port in the clear. TLS listens on 8443 in most
/// deployments, and behind a proxy on 443.
pub(crate) const DEFAULT_PORT: u16 = 8080;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: tablepro_core::DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    // The user travels in `X-Trino-User` and names who the query runs as,
    // so it is required even when no password backs it.
    username_required: true,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[8443, 443],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // Trino has no session-wide read-only switch that holds across
    // connectors, so each statement a user wrote is classified first and
    // a write is refused before it is sent.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // A statement autocommits on the coordinator, and a connector reports
    // no uniform affected-row count, so a save lands one statement at a
    // time.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    // The coordinator keeps a query's history only for a bounded window,
    // which a lost commit cannot be resolved against.
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Unavailable,
    object_kinds: &[ObjectKind::Table, ObjectKind::View, ObjectKind::MaterializedView],
    // A catalog names where unqualified names resolve, and the sidebar
    // needs one, but the connection can open without it and list catalogs.
    database_required: false,
    network_options: &[],
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.default_port(), Some(8080));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        let tls = CAPABILITIES.tls.expect("Trino offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.dml_writes, WriteAtomicity::StatementByStatement);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert!(!CAPABILITIES.database_required);
    }
}
