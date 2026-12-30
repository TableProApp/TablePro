use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DataModel, DriverCapabilities, EndpointKind, EstimateQuality,
    ReadOnlyEnforcement, ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};

/// BigQuery's REST API is always HTTPS on 443.
pub(crate) const DEFAULT_PORT: u16 = 443;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    // The real credential is a service-account JSON file or Application
    // Default Credentials, not a password. First pass carries it in the
    // password field; a dedicated auth mode is a core change.
    auth_modes: &[AuthMode::Password],
    username_required: false,
    tls: Some(TlsCapabilities {
        // Google's endpoint only answers over TLS, so there is nothing to
        // turn off.
        modes: &[TlsMode::VerifyFull],
        default_mode: TlsMode::VerifyFull,
        tls_ports: &[443],
        ca_file: false,
        client_identity: false,
        server_name_override: ServerNameOverride::Unsupported,
    }),
    // BigQuery has no read-only session, so the driver refuses a write
    // before it sends one.
    read_only: ReadOnlyEnforcement::ClientGuard,
    // jobs.query runs one statement; a multi-statement transaction needs
    // a script, which the first pass does not drive.
    dml_writes: WriteAtomicity::StatementByStatement,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::SingleStatement,
    commit_resolution: CommitResolutionSupport::Unavailable,
    // tables.get reports an exact row count.
    row_count_estimate: EstimateQuality::ExactMetadata,
    object_kinds: &[ObjectKind::Table, ObjectKind::View, ObjectKind::MaterializedView],
    // A dataset (schema) is always named; the project is the catalog.
    database_required: false,
    network_options: &[],
    // A running job is stopped with jobs.cancel.
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use super::*;
    use tablepro_core::NetworkOptions;

    #[test]
    fn bigquery_is_an_https_relational_engine() {
        assert_eq!(CAPABILITIES.data_model, DataModel::Relational);
        assert_eq!(CAPABILITIES.default_port(), Some(443));
        assert_eq!(
            CAPABILITIES.new_connection_tls(443, &NetworkOptions::default()),
            TlsMode::VerifyFull
        );
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::ClientGuard);
        assert_eq!(CAPABILITIES.row_count_estimate, EstimateQuality::ExactMetadata);
    }
}
