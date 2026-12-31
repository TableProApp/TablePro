use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DriverCapabilities, EndpointKind, EstimateQuality, ReadOnlyEnforcement,
    ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// The R2 SQL API is HTTPS to Cloudflare, so a connection always runs on
/// 443. `api.sql.cloudflarestorage.com` is the only host its token is
/// for.
pub(crate) const DEFAULT_PORT: u16 = 443;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: tablepro_core::DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    // The API token is the password; the Cloudflare account id rides in
    // the username, since the target has no field of its own for it.
    auth_modes: &[AuthMode::Password],
    username_required: true,
    tls: Some(TlsCapabilities {
        // The endpoint is a public HTTPS service with a CA-issued
        // certificate, so only a verified connection makes sense.
        modes: &[TlsMode::VerifyFull],
        default_mode: TlsMode::VerifyFull,
        tls_ports: &[443],
        ca_file: true,
        // Auth is the bearer token, never a client certificate.
        client_identity: false,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // The API answers only queries: it has no statement that writes, so
    // every connection is read-only and the server refuses anything else.
    read_only: ReadOnlyEnforcement::EngineEnforced,
    // No writes and no transactions; the save path refuses before it
    // sends anything.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    // One query per HTTP request.
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // A row count costs a full scan, and the API keeps no cheap estimate.
    row_count_estimate: EstimateQuality::Unavailable,
    object_kinds: &[ObjectKind::Table],
    // The bucket rides in the target's database field, and a query needs
    // it to build its URL.
    database_required: true,
    network_options: &[],
    // The API has no cancel; a stopped statement drops its request.
    statement_stop: StatementStop::Abandon,
};

#[cfg(test)]
mod tests {
    use tablepro_core::NetworkOptions;

    use super::*;

    #[test]
    fn a_connection_starts_on_verify_full_against_the_https_port() {
        let options = NetworkOptions::default();

        assert_eq!(CAPABILITIES.default_port(), Some(443));
        assert_eq!(CAPABILITIES.new_connection_tls(443, &options), TlsMode::VerifyFull);
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::EngineEnforced);
        assert_eq!(CAPABILITIES.statement_stop, StatementStop::Abandon);
        assert!(CAPABILITIES.database_required);
    }
}
