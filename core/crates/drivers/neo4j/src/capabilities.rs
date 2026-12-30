use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

// Bolt's default port, the one the foreign-import list already knows Neo4j by.
pub(crate) const DEFAULT_PORT: u16 = 7687;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    // Neo4j is a property graph. The core has no graph model, so this
    // names the nearest one that exists today: a node label reads like a
    // collection of documents (the node's properties), a label opens in a
    // table tab. The correct target is `DataModel::Graph` with
    // `EngineCategory::Graph`; see the crate doc and docs/drivers/neo4j.md.
    data_model: DataModel::Document,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    // Bolt's basic scheme carries a username; the default install signs in
    // as `neo4j`.
    username_required: true,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        // neo4rs dials and runs TLS itself, so a direct route checks each
        // server under its own name and only an SSH forward overrides it.
        server_name_override: ServerNameOverride::SshForwardOnly,
    }),
    // Cypher has no read-only session the driver can rely on across
    // versions, so the driver refuses every write before it is sent.
    // Bolt access mode and a reader routing role tighten this on a
    // cluster; neither is a per-statement guarantee.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // A write runs inside an explicit Bolt transaction and commits as a
    // unit.
    dml_writes: WriteAtomicity::Transactional,
    ddl_writes: WriteAtomicity::Transactional,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[ObjectKind::Table, ObjectKind::View],
    database_required: false,
    network_options: &[],
    // A stop terminates the running transaction over Bolt RESET / the
    // server's transaction-termination procedure.
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use tablepro_core::NetworkOption;

    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.default_port(), Some(7687));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("Neo4j offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(tls.server_name_override, ServerNameOverride::SshForwardOnly);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.dml_writes, WriteAtomicity::Transactional);
        assert!(!CAPABILITIES.database_required);
        assert!(!CAPABILITIES.offers(NetworkOption::DnsSeedList));
    }
}
