use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DriverCapabilities, EndpointKind, EstimateQuality, ReadOnlyEnforcement,
    ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// The Cloudflare API is `https://api.cloudflare.com` on 443.
pub(crate) const DEFAULT_PORT: u16 = 443;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: tablepro_core::DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    // The account id goes in the user name and the API token in the
    // password, so a login needs both.
    username_required: true,
    tls: Some(TlsCapabilities {
        // The API is HTTPS only; there is no cleartext mode to offer.
        modes: &[TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::VerifyFull,
        tls_ports: &[443],
        ca_file: true,
        // The token is the credential; the API takes no client certificate.
        client_identity: false,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // D1 has no read-only connection and no `PRAGMA query_only` that
    // survives a request, so the driver classifies each statement a user
    // wrote and refuses one that is not a read.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // The REST API runs one request against one implicit transaction and
    // exposes no `BEGIN`/`COMMIT` across requests, so a save is a sequence
    // of statements that each land on their own and nothing takes back.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[ObjectKind::Table, ObjectKind::View, ObjectKind::Trigger],
    database_required: true,
    network_options: &[],
    // The REST API carries no way to stop a running statement, so the
    // driver stops waiting and the server runs it to its own limit.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use tablepro_core::NetworkOptions;

    use super::*;

    #[test]
    fn a_new_connection_checks_the_certificate_on_the_api_port() {
        let options = NetworkOptions::default();

        assert_eq!(CAPABILITIES.new_connection_tls(443, &options), TlsMode::VerifyFull);
        assert_eq!(CAPABILITIES.default_port(), Some(443));
        assert!(CAPABILITIES.database_required);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Abandon);
    }
}
