use tablepro_core::meta::{KeyKind, ObjectKind};
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

pub(crate) const DEFAULT_PORT: u16 = 11_211;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::KeyValue,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    // Default Memcached takes no login; a server started with `-Y` reads
    // the username and password from one `set`, so neither is required
    // before a connection is tried.
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // The text protocol has no read-only session, so the driver refuses
    // every command its table does not list as a read before it is sent.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Commands land one at a time and there is no transaction.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // `stats` reports `curr_items` exactly, though a listing read through
    // `cachedump` is a per-slab sample.
    row_count_estimate: EstimateQuality::ExactMetadata,
    object_kinds: &[ObjectKind::Key(KeyKind::String)],
    database_required: false,
    network_options: &[],
    // The text protocol carries no stop: a stopped command drops its
    // request and closes the link, which the next call opens anew.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::KeyValue);
        assert_eq!(CAPABILITIES.default_port(), Some(11_211));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(!CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("Memcached offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Abandon);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert!(CAPABILITIES.object_kinds.iter().all(|kind| kind.is_key()));
        assert!(!CAPABILITIES.database_required);
    }
}
