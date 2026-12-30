use tablepro_core::meta::{KeyKind, ObjectKind};
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

pub(crate) const DEFAULT_PORT: u16 = 2379;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::KeyValue,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    // etcd signs in with a user name and password; a server without auth
    // enabled takes neither, so neither is required.
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // etcd has no read-only session, so the driver refuses every command
    // its table does not list as a read before it is sent.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Each request is its own linearized operation; there is no multi
    // statement transaction a rollback could undo.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // A `Range` with `count_only` returns an exact count from the server.
    row_count_estimate: EstimateQuality::ExactMetadata,
    // Every etcd key holds one opaque value; there is no per-key type.
    object_kinds: &[ObjectKind::Key(KeyKind::String)],
    database_required: false,
    network_options: &[],
    // Dropping the in-flight request closes the HTTP stream, and the
    // server abandons the operation when it does.
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::KeyValue);
        assert_eq!(CAPABILITIES.default_port(), Some(2379));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(!CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("etcd offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.script_execution, ScriptExecution::SingleStatement);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert!(CAPABILITIES.object_kinds.iter().all(|kind| kind.is_key()));
        assert!(!CAPABILITIES.database_required);
    }
}
