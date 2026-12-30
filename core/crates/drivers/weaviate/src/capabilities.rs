use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// Weaviate Cloud and a server behind a proxy answer HTTPS on 443. A
/// server started on its own listens on 8080, in the clear.
pub(crate) const DEFAULT_PORT: u16 = 443;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    // Weaviate stores vectors, but a class reads and writes like a
    // document collection, so the sidebar and the table tab treat it as
    // one. The vector of each object is a last read-only column.
    data_model: DataModel::Document,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    // The API key is the password, and a key names no user. A server with
    // anonymous access open takes no key at all.
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[443],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // Weaviate has no read-only session, so the driver refuses every
    // request that is not a read before it is sent.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Each object create, update or delete is its own REST call.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // `Aggregate { meta { count } }` counts a class exactly.
    row_count_estimate: EstimateQuality::ExactMetadata,
    object_kinds: &[ObjectKind::Table],
    database_required: false,
    network_options: &[],
    // The REST and GraphQL API has no way to stop a running request, so a
    // stop drops the HTTP request and the server runs it to its own
    // timeout.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use tablepro_core::NetworkOptions;

    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Document);
        assert_eq!(CAPABILITIES.default_port(), Some(443));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        assert!(!CAPABILITIES.username_required);
        let tls = CAPABILITIES.tls.expect("Weaviate offers TLS");
        assert_eq!(tls.modes.len(), 3);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Abandon);
        assert!(!CAPABILITIES.database_required);
    }

    #[test]
    fn a_new_connection_checks_the_certificate_on_the_https_port_alone() {
        let options = NetworkOptions::default();

        assert_eq!(CAPABILITIES.new_connection_tls(443, &options), TlsMode::VerifyFull);
        assert_eq!(CAPABILITIES.new_connection_tls(8080, &options), TlsMode::Disable);
    }
}
