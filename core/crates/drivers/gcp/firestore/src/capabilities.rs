use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// Firestore's API is HTTPS on 443.
pub(crate) const DEFAULT_PORT: u16 = 443;

/// Firestore (Firebase) holds collections of documents, so it meets the
/// contract as a document engine: databases and collections are schemas
/// and tables.
pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Document,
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
    read_only: ReadOnlyEnforcement::ClientGuard,
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Unavailable,
    object_kinds: &[ObjectKind::Table],
    database_required: false,
    network_options: &[],
    // The REST read is dropped; Firestore runs it to its own deadline.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firestore_is_a_document_https_engine() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Document);
        assert_eq!(CAPABILITIES.default_port(), Some(443));
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
    }
}
