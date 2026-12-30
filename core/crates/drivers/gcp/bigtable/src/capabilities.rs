use tablepro_core::meta::{KeyKind, ObjectKind};
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// Bigtable's data API is HTTPS/gRPC on 443.
pub(crate) const DEFAULT_PORT: u16 = 443;

/// First pass: Bigtable is modelled as key-value (a row key per row). Its
/// real shape is wide-column (column families and qualifiers), which may
/// want a data model of its own.
pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::KeyValue,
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
    object_kinds: &[
        ObjectKind::Key(KeyKind::String),
        ObjectKind::Key(KeyKind::Other),
    ],
    database_required: false,
    network_options: &[],
    // The gRPC call is dropped; the server runs the request to its own
    // deadline.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bigtable_is_a_key_value_https_engine() {
        assert_eq!(CAPABILITIES.data_model, DataModel::KeyValue);
        assert_eq!(CAPABILITIES.default_port(), Some(443));
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
    }
}
