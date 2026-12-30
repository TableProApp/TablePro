use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

pub(crate) const DEFAULT_PORT: u16 = 8108;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Document,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    // Typesense has no user accounts: one API key authorizes every
    // request, carried where a password would be, so no username is
    // asked and the key is never optional.
    auth_modes: &[AuthMode::Password],
    username_required: false,
    tls: Some(TlsCapabilities {
        // Many servers run plain HTTP on 8108; a hosted cluster is HTTPS.
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[],
        ca_file: true,
        // The key is the only credential; the server takes no client
        // certificate.
        client_identity: false,
        server_name_override: ServerNameOverride::SshForwardOnly,
    }),
    // The REST API has no read-only session, so the driver refuses every
    // console request that is not a read before it is sent.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Each document write is its own request; there are no transactions.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // A collection reports an exact `num_documents` in its metadata.
    row_count_estimate: EstimateQuality::ExactMetadata,
    object_kinds: &[ObjectKind::Table],
    // Typesense has one flat collection namespace and no databases.
    database_required: false,
    network_options: &[],
    // The REST API carries no way to stop a request on the server: a
    // dropped request is abandoned and the server runs it to its own end.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Document);
        assert_eq!(CAPABILITIES.default_port(), Some(8108));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(!CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("Typesense offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file);
        assert!(!tls.client_identity);
        assert_eq!(tls.server_name_override, ServerNameOverride::SshForwardOnly);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Abandon);
        assert_eq!(CAPABILITIES.row_count_estimate, EstimateQuality::ExactMetadata);
        assert!(!CAPABILITIES.database_required);
    }
}
