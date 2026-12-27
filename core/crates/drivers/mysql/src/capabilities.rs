use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    AuthMode, CommitResolutionSupport, DriverCapabilities, EndpointKind, EstimateQuality, ReadOnlyEnforcement,
    ScriptExecution, ServerNameOverride, StatementStop, TlsCapabilities, TlsMode, WriteAtomicity,
};
#[cfg(all(unix, not(target_os = "android")))]
use tablepro_core::{LocalSocket, NetworkOption};

pub(crate) const DEFAULT_PORT: u16 = 3306;

pub(crate) static CAPABILITIES: DriverCapabilities = DriverCapabilities {
    data_model: tablepro_core::DataModel::Relational,
    endpoint: EndpointKind::Network {
        default_port: DEFAULT_PORT,
    },
    auth_modes: &[AuthMode::Password],
    username_required: true,
    tls: Some(TlsCapabilities {
        modes: &[TlsMode::Disable, TlsMode::Prefer, TlsMode::Require, TlsMode::VerifyFull],
        default_mode: TlsMode::Prefer,
        tls_ports: &[],
        ca_file: true,
        client_identity: true,
        // sqlx dials and verifies the same `host`, so a name other than
        // the one dialled can only be given where the dial goes to a
        // socket path instead.
        server_name_override: ServerNameOverride::SshForwardOnly,
    }),
    // A session default the user's own SET TRANSACTION can lift.
    read_only: ReadOnlyEnforcement::SessionDefault,
    // Row changes are transactional on InnoDB; every DDL statement
    // commits on its own.
    dml_writes: WriteAtomicity::Transactional,
    ddl_writes: WriteAtomicity::StatementByStatement,
    script_execution: ScriptExecution::NativeBatch,
    commit_resolution: CommitResolutionSupport::Unavailable,
    row_count_estimate: EstimateQuality::Statistics,
    object_kinds: &[
        ObjectKind::Table,
        ObjectKind::View,
        ObjectKind::Sequence,
        ObjectKind::Function,
        ObjectKind::Procedure,
        ObjectKind::Trigger,
    ],
    database_required: true,
    network_options: &[
        // Where MySQL's and MariaDB's packages put the server's socket: Debian, Ubuntu and Arch, then Fedora and RHEL, then upstream.
        // An Android app can reach no server's socket on the phone.
        #[cfg(all(unix, not(target_os = "android")))]
        NetworkOption::LocalSocket(LocalSocket::File {
            defaults: &[
                "/run/mysqld/mysqld.sock",
                "/var/run/mysqld/mysqld.sock",
                "/var/lib/mysql/mysql.sock",
                "/tmp/mysql.sock",
            ],
        }),
    ],
    statement_stop: StatementStop::Server,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_match_driver_contract() {
        assert_eq!(CAPABILITIES.default_port(), Some(3306));
        assert!(CAPABILITIES.supports(AuthMode::Password));
        assert!(!CAPABILITIES.supports(AuthMode::Kerberos));
        let tls = CAPABILITIES.tls.expect("MySQL offers TLS");
        assert_eq!(
            tls.modes,
            [TlsMode::Disable, TlsMode::Prefer, TlsMode::Require, TlsMode::VerifyFull]
        );
        assert_eq!(tls.default_mode, TlsMode::Prefer);
        assert!(tls.ca_file && tls.client_identity);
        assert_eq!(tls.server_name_override, ServerNameOverride::SshForwardOnly);
        assert_eq!(CAPABILITIES.read_only, ReadOnlyEnforcement::SessionDefault);
        assert_eq!(CAPABILITIES.dml_writes, WriteAtomicity::Transactional);
        assert_eq!(CAPABILITIES.ddl_writes, WriteAtomicity::StatementByStatement);
        assert_eq!(CAPABILITIES.script_execution, ScriptExecution::NativeBatch);
        assert_eq!(CAPABILITIES.commit_resolution, CommitResolutionSupport::Unavailable);
        assert_eq!(CAPABILITIES.row_count_estimate, EstimateQuality::Statistics);
        assert_eq!(CAPABILITIES.object_kinds.len(), 6);
        assert!(CAPABILITIES.database_required);
        assert_eq!(CAPABILITIES.local_socket().is_some(), cfg!(unix));
    }
}
