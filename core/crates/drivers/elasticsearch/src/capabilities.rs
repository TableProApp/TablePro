use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality, NetworkOption,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// The REST API's port. A node listens on 9200 for HTTP; 9300 is the
/// transport protocol between nodes and is not spoken here.
pub(crate) const DEFAULT_PORT: u16 = 9200;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Document,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    // A security-enabled cluster takes HTTP basic auth or an API key, both
    // carried in the Authorization header. A cluster with security off
    // takes no login, so the username is optional.
    auth_modes: &[AuthMode::Password],
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        // A self-managed cluster commonly serves HTTP in the clear on 9200,
        // so no port forces TLS by itself.
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // Elasticsearch has no read-only session, so the driver refuses every
    // request that is not a read before it is sent. A write is any request
    // whose method and path change data; an unknown one is treated as a
    // write.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // A document write is one `_doc`, `_update`, `_delete` or `_bulk` call;
    // there are no transactions.
    dml_writes: WriteAtomicity::StatementByStatement,
    // The driver does not edit an index's mapping, so this is never
    // reached. Set to what the engine does: a mapping change stands on its
    // own.
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    // Indices open as tables. Elasticsearch has no views.
    object_kinds: &[ObjectKind::Table],
    // One logical database holds every index.
    database_required: false,
    // A cluster is reached through any of its nodes.
    network_options: &[NetworkOption::HostList],
    // A search is cancelled on the server when its HTTP channel closes, so
    // dropping the request reaches the server.
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Document);
        assert_eq!(CAPABILITIES.default_port(), Some(9200));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(!CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("Elasticsearch offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(tls.server_name_override, ServerNameOverride::AnyRoute);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.script_execution, ScriptExecution::SingleStatement);
        assert!(CAPABILITIES.offers(NetworkOption::HostList));
        assert!(!CAPABILITIES.database_required);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Server);
    }
}
