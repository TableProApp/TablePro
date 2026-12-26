use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DriverCapabilities, EndpointKind, EstimateQuality, ReadOnlyEnforcement,
    ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// Turso's port, and that of a libSQL server behind a proxy. A server
/// started on its own listens on 8080, in the clear.
pub(crate) const DEFAULT_PORT: u16 = 443;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: tablepro_core::DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    // The password is the token, and a token names no user.
    username_required: false,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Disable,
        tls_ports: &[443],
        ca_file: true,
        client_identity: true,
        server_name_override: ServerNameOverride::AnyRoute,
    }),
    // The server takes `BEGIN READONLY` and then writes anyway, and it
    // refuses `PRAGMA query_only`. So each statement a user wrote is put
    // to the server first, which says whether it only reads.
    read_only: ReadOnlyEnforcement::ClientGuard,
    dml_writes: WriteAtomicity::Transactional,
    ddl_writes: WriteAtomicity::Transactional,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[ObjectKind::Table, ObjectKind::View, ObjectKind::Trigger],
    database_required: false,
    network_options: &[],
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use tablepro_core::NetworkOptions;

    use super::*;

    #[test]
    fn a_new_connection_checks_the_certificate_on_the_https_port_alone() {
        let options = NetworkOptions::default();

        assert_eq!(CAPABILITIES.new_connection_tls(443, &options), TlsMode::VerifyFull);
        assert_eq!(CAPABILITIES.new_connection_tls(8080, &options), TlsMode::Disable);
    }
}
