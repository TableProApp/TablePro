use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, StatementStop, WriteAtomicity,
};

// DynamoDB Local's port. A real account is reached by region, not by
// host and port, which the endpoint model does not carry yet.
pub(crate) const DEFAULT_PORT: u16 = 8000;

pub static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Document,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    username_required: true,
    // The SDK holds its own HTTPS with rustls, so the core TLS layer is
    // not used. A custom endpoint on this machine may be plain HTTP.
    tls: None,
    // DynamoDB has no read-only session, so the driver refuses every
    // operation that is not a read before it is sent.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Each item write is its own request; there is no editor transaction.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // DescribeTable keeps an item count the service refreshes about every
    // six hours, so it is an estimate, not an exact count.
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[ObjectKind::Table],
    database_required: false,
    network_options: &[],
    // HTTP request and response: dropping the request is the only stop.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Document);
        assert_eq!(CAPABILITIES.default_port(), Some(DEFAULT_PORT));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(CAPABILITIES.tls.is_none());
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.script_execution, ScriptExecution::SingleStatement);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Abandon);
        assert!(
            CAPABILITIES
                .object_kinds
                .iter()
                .all(|kind| matches!(kind, ObjectKind::Table))
        );
        assert!(!CAPABILITIES.database_required);
    }
}
