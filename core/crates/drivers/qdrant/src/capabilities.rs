use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality, NetworkOption,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// Qdrant's REST port. The gRPC port, 6334, is not this driver's.
pub(crate) const DEFAULT_PORT: u16 = 6333;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    // A collection is a table of points, each a document of payload
    // fields keyed by its id.
    data_model: DataModel::Document,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    // The API key is carried as the connection's password and sent in the
    // `api-key` header. A server started without an API key takes none.
    auth_modes: &[AuthMode::Password],
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        // The certificate is checked against the name the target carries,
        // which only holds on a direct route; behind an SSH forward the
        // socket's address is not the server's name.
        server_name_override: ServerNameOverride::SshForwardOnly,
    }),
    // Qdrant has no read-only session, so the driver refuses every request
    // that is not a read before it is sent.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Each grid change is one point upsert or delete; the REST API has no
    // transaction to roll back.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // A collection keeps an exact `points_count` in its metadata.
    row_count_estimate: EstimateQuality::ExactMetadata,
    object_kinds: &[ObjectKind::Table],
    database_required: false,
    network_options: &[],
    // The REST API has no way to cancel a request already running; a
    // stop drops the connection and the server runs it to its own end.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Document);
        assert_eq!(CAPABILITIES.default_port(), Some(6333));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(!CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("Qdrant offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(tls.server_name_override, ServerNameOverride::SshForwardOnly);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Abandon);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert!(!CAPABILITIES.database_required);
    }
}
