use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DriverCapabilities, EndpointKind, EstimateQuality, ReadOnlyEnforcement,
    ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// Snowflake serves the REST API on 443 behind TLS; there is no cleartext
/// port.
pub(crate) const DEFAULT_PORT: u16 = 443;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: tablepro_core::DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    // The token is the password (an OAuth access token or a programmatic
    // access token). A username beside it names nothing to the REST API.
    auth_modes: &[AuthMode::Password],
    username_required: false,
    tls: Some(TlsCapabilities {
        // The service answers only over TLS, so Disable is left out.
        modes: &[TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::VerifyFull,
        tls_ports: &[443],
        ca_file: true,
        // Snowflake authenticates by token, not by a client certificate.
        client_identity: false,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // Each request runs read-only SQL the driver proves first, since the
    // REST API has no read-only session to set.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // Every statement runs in its own autocommit request, so a save lands
    // one statement at a time.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[
        ObjectKind::Table,
        ObjectKind::View,
        ObjectKind::MaterializedView,
    ],
    database_required: false,
    network_options: &[],
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_the_rest_api() {
        assert_eq!(CAPABILITIES.default_port(), Some(443));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        let tls = CAPABILITIES.tls.expect("Snowflake serves only over TLS");
        assert!(!tls.modes.contains(&TlsMode::Disable));
        assert_eq!(tls.default_mode, TlsMode::VerifyFull);
        assert!(!tls.client_identity);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.dml_writes, WriteAtomicity::StatementByStatement);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert!(!CAPABILITIES.database_required);
    }

    #[test]
    fn a_new_connection_verifies_the_certificate_on_the_https_port() {
        use tablepro_core::NetworkOptions;

        let options = NetworkOptions::default();
        assert_eq!(CAPABILITIES.new_connection_tls(443, &options), TlsMode::VerifyFull);
    }
}
