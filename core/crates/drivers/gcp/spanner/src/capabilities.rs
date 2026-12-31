use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// Spanner's API is HTTPS/gRPC on 443.
pub(crate) const DEFAULT_PORT: u16 = 443;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::VerifyFull],
        default_mode: TlsMode::VerifyFull,
        tls_ports: &[443],
        ca_file: false,
        client_identity: false,
        server_name_override: ServerNameOverride::Unsupported,
    }),
    // Spanner has read-only transactions the session sets.
    read_only: ReadOnlyEnforcement::SessionDefault,
    dml_writes: WriteAtomicity::Transactional,
    // DDL runs as a long-running operation, one statement at a time.
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[ObjectKind::Table, ObjectKind::View],
    // Spanner addresses an instance and a database, both named here.
    database_required: true,
    network_options: &[],
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spanner_is_a_relational_https_engine_that_needs_a_database() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Relational);
        assert_eq!(CAPABILITIES.default_port(), Some(443));
        assert!(CAPABILITIES.database_required);
    }
}
