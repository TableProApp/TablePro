use tablepro_core::meta::{KeyKind, ObjectKind};
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality, NetworkOption,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

pub(crate) const DEFAULT_PORT: u16 = 9092;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    // A topic is an append-only log, listed like a key and read as a
    // window of messages. The core has no streaming model, and the
    // key-value sidebar fits a flat list of topics without inventing a
    // hierarchy Kafka does not have.
    data_model: DataModel::KeyValue,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    // SASL PLAIN and SCRAM carry the login in the password. A PLAINTEXT
    // or SSL listener takes no login at all.
    auth_modes: &[AuthMode::Password],
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // A message is immutable once written and Kafka has no read-only
    // session, so the driver refuses every write before it is sent.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Nothing is produced in this pass; the save paths refuse.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // High and low watermarks give a message count, but retention and
    // compaction make it a snapshot, not a fact.
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[ObjectKind::Key(KeyKind::Stream)],
    database_required: false,
    // The connect form takes a bootstrap broker list.
    network_options: &[NetworkOption::HostList],
    // A fetch has no server-side cancel: the call bounds it and drops it,
    // and the broker runs it to its own max wait.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::KeyValue);
        assert_eq!(CAPABILITIES.default_port(), Some(9092));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(!CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("Kafka offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Abandon);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert!(CAPABILITIES.object_kinds.iter().all(|kind| kind.is_key()));
        assert!(CAPABILITIES.offers(NetworkOption::HostList));
        assert!(!CAPABILITIES.database_required);
    }
}
