use crate::auth_mode::AuthMode;
use crate::config_error::ConfigError;
use crate::file_format::FileFormat;
use crate::local_socket::{LocalSocket, is_local_socket_host};
use crate::meta::ObjectKind;
use crate::network_endpoint::NetworkEndpoint;
use crate::network_options::{NetworkOption, NetworkOptions};
use crate::tls_capabilities::TlsCapabilities;
use crate::tls_mode::TlsMode;
use crate::write_ledger::WriteAtomicity;

/// Where a driver connects to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EndpointKind {
    Network { default_port: u16 },
    File(FileFormat),
}

/// How a read-only connection is held to it.
///
/// They differ in what the user can do about a refused write: a setting
/// on this connection, a session default the server can override, a
/// login that simply cannot write, or nothing but the app's own check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReadOnlyEnforcement {
    EngineEnforced,
    SessionDefault,
    LoginPrivileges,
    /// The engine has no read-only session, so only the app's own check
    /// of each command stands between the user and a write.
    ClientGuard,
}

/// What an engine holds, which decides what the sidebar lists, what an
/// object opens in and the language the editor takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataModel {
    /// Schemas of tables, read and written in SQL.
    Relational,
    /// Numbered databases of keys, each holding a typed value, read and
    /// written with commands.
    KeyValue,
    /// Databases of collections, whose documents each hold fields of
    /// their own, read and written with the engine's shell language.
    /// A collection opens in a table tab, its fields as columns.
    Document,
}

/// Whether the engine runs a script as one unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScriptExecution {
    NativeBatch,
    /// One statement per round trip, which is what the editor splits
    /// for.
    SingleStatement,
}

/// How a commit whose answer never arrived can be resolved afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommitResolutionSupport {
    /// The server can be asked about the transaction directly.
    ServerTransactionStatus,
    /// The queries that ran are recorded and can be looked up.
    QueryLog,
    Unavailable,
}

/// How good a row-count estimate the engine can give without counting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EstimateQuality {
    /// From the planner's statistics, so "about N".
    Statistics,
    /// The engine keeps an exact count in its metadata.
    ExactMetadata,
    Unavailable,
}

/// What stopping a statement does on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatementStop {
    /// The engine has a stop of its own: a cancel request, a KILL, an
    /// attention, an interrupt.
    Server,
    /// The protocol carries no stop, as CQL's does not. The driver stops
    /// waiting and drops the request, and the server runs the statement
    /// to its own timeout.
    Abandon,
}

/// What a driver can do, before any connection exists.
///
/// The UI reads this to decide what to offer: whether to show a
/// Kerberos row, whether a save is one transaction or a sequence of
/// statements, whether a row count can be shown as exact.
#[derive(Debug, Clone, PartialEq)]
pub struct DriverCapabilities {
    pub data_model: DataModel,
    pub endpoint: EndpointKind,
    pub auth_modes: &'static [AuthMode],
    /// Whether a password login needs a username. Redis takes a password
    /// alone, for its default user.
    pub username_required: bool,
    pub tls: Option<TlsCapabilities>,
    pub read_only: ReadOnlyEnforcement,
    pub dml_writes: WriteAtomicity,
    pub ddl_writes: WriteAtomicity,
    pub script_execution: ScriptExecution,
    pub commit_resolution: CommitResolutionSupport,
    pub row_count_estimate: EstimateQuality,
    pub object_kinds: &'static [ObjectKind],
    /// Whether a connection needs a database name before it can open.
    pub database_required: bool,
    /// The `NetworkOptions` the connect dialog offers for this engine.
    pub network_options: &'static [NetworkOption],
    pub statement_stop: StatementStop,
}

impl DriverCapabilities {
    pub fn default_port(&self) -> Option<u16> {
        match self.endpoint {
            EndpointKind::Network { default_port } => Some(default_port),
            EndpointKind::File(_) => None,
        }
    }

    pub fn is_file_based(&self) -> bool {
        self.file_format().is_some()
    }

    /// Whether the password of a connection to a file is the file's key.
    pub fn opens_encrypted_files(&self) -> bool {
        self.file_format().is_some_and(|format| format.opens_encrypted_files)
    }

    /// The engine's database files, for an engine that opens one.
    pub fn file_format(&self) -> Option<&FileFormat> {
        match &self.endpoint {
            EndpointKind::File(format) => Some(format),
            EndpointKind::Network { .. } => None,
        }
    }

    pub fn supports(&self, mode: AuthMode) -> bool {
        self.auth_modes.contains(&mode)
    }

    pub fn is_key_value(&self) -> bool {
        self.data_model == DataModel::KeyValue
    }

    pub fn is_document(&self) -> bool {
        self.data_model == DataModel::Document
    }

    pub fn offers(&self, option: NetworkOption) -> bool {
        self.network_options.contains(&option)
    }

    /// The TLS mode a new connection to `port` with these options starts
    /// on, as the engine's own client starts on it (core ADR 0014).
    pub fn new_connection_tls(&self, port: u16, options: &NetworkOptions) -> TlsMode {
        let Some(tls) = &self.tls else {
            return TlsMode::Disable;
        };
        // A DNS seed list is MongoDB's mongodb+srv://, which turns TLS on
        // unless told otherwise.
        let seed_list = options.dns_seed_list && self.offers(NetworkOption::DnsSeedList);
        let tls_only = seed_list || tls.tls_ports.contains(&port);
        match tls_only && tls.modes.contains(&TlsMode::VerifyFull) {
            true => TlsMode::VerifyFull,
            false => tls.default_mode,
        }
    }

    pub fn local_socket(&self) -> Option<LocalSocket> {
        self.network_options.iter().find_map(|option| match option {
            NetworkOption::LocalSocket(socket) => Some(*socket),
            _ => None,
        })
    }

    /// The server a host and port name to this engine.
    pub fn network_endpoint(&self, host: &str, port: u16) -> Result<NetworkEndpoint, ConfigError> {
        match self.default_port() {
            Some(default_port) if self.offers(NetworkOption::NamedInstance) => {
                NetworkEndpoint::with_instance(host, port, default_port)
            }
            // A TLS-only engine (an HTTPS API) has one fixed secure port, so a synced or imported record that
            // never carried a port opens on the default instead of being refused. The stored record keeps its 0,
            // and `NetworkEndpoint::new` still refuses a 0 on an engine whose port the user chooses.
            Some(default_port) if port == 0 && self.tls_is_mandatory() => NetworkEndpoint::new(host, default_port),
            _ => NetworkEndpoint::new(host, port),
        }
    }

    /// Whether the engine takes no cleartext connection, so TLS is not a mode the user can turn off.
    pub fn tls_is_mandatory(&self) -> bool {
        self.tls
            .as_ref()
            .is_some_and(|tls| !tls.modes.contains(&TlsMode::Disable))
    }

    // The socket is this machine's, so a tunnel never reaches it, and TLS there is the engine's to take.
    pub fn check_socket_host(&self, host: &str, tunnelled: bool, tls: TlsMode) -> Result<(), ConfigError> {
        if !is_local_socket_host(host.trim()) {
            return Ok(());
        }
        let Some(socket) = self.local_socket() else {
            return Err(ConfigError::LocalSocketUnsupported);
        };
        if tunnelled {
            return Err(ConfigError::LocalSocketOverSsh);
        }
        // Prefer goes on in the clear where TLS cannot be had, as libpq does on a socket.
        if tls.requires_tls() && !socket.takes_tls() {
            return Err(ConfigError::TlsOverLocalSocket);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_format::FileSignature;

    const NETWORK: DriverCapabilities = DriverCapabilities {
        data_model: DataModel::Relational,
        endpoint: EndpointKind::Network { default_port: 5432 },
        auth_modes: &[AuthMode::Password],
        username_required: true,
        tls: None,
        read_only: ReadOnlyEnforcement::SessionDefault,
        dml_writes: WriteAtomicity::Transactional,
        ddl_writes: WriteAtomicity::Transactional,
        script_execution: ScriptExecution::NativeBatch,
        commit_resolution: CommitResolutionSupport::ServerTransactionStatus,
        row_count_estimate: EstimateQuality::Statistics,
        object_kinds: &[ObjectKind::Table, ObjectKind::View],
        database_required: false,
        network_options: &[],
        statement_stop: StatementStop::Server,
    };

    #[test]
    fn a_file_engine_has_no_port_to_offer() {
        let format = FileFormat {
            signature: FileSignature {
                offset: 0,
                bytes: b"SQLite format 3\0",
            },
            suffixes: &["sqlite3"],
            mime_types: &[],
            empty_file_is_database: true,
            opens_encrypted_files: false,
            backs_up_to_file: false,
        };
        let file = DriverCapabilities {
            endpoint: EndpointKind::File(format),
            auth_modes: &[],
            ..NETWORK
        };

        assert_eq!(file.default_port(), None);
        assert!(file.is_file_based());
        assert_eq!(file.file_format(), Some(&format));
        assert!(!file.supports(AuthMode::Password), "a file has no login");
    }

    #[test]
    fn a_new_connection_starts_on_the_engines_default_and_a_seed_list_or_tls_port_on_verify_full() {
        let tls = TlsCapabilities {
            modes: &[TlsMode::Disable, TlsMode::Require, TlsMode::VerifyFull],
            default_mode: TlsMode::Disable,
            tls_ports: &[8443],
            ca_file: true,
            client_identity: true,
            server_name_override: crate::ServerNameOverride::AnyRoute,
        };
        let document = DriverCapabilities {
            tls: Some(tls),
            network_options: &[NetworkOption::DnsSeedList],
            ..NETWORK
        };
        let seed_list = NetworkOptions {
            dns_seed_list: true,
            ..NetworkOptions::default()
        };

        let plain = NetworkOptions::default();

        assert_eq!(
            NETWORK.new_connection_tls(8443, &seed_list),
            TlsMode::Disable,
            "no TLS at all"
        );
        assert_eq!(document.new_connection_tls(27017, &plain), TlsMode::Disable);
        assert_eq!(document.new_connection_tls(27017, &seed_list), TlsMode::VerifyFull);
        assert_eq!(
            document.new_connection_tls(8443, &plain),
            TlsMode::VerifyFull,
            "a TLS port"
        );
        let no_seed_list = DriverCapabilities {
            network_options: &[],
            ..document
        };
        assert_eq!(
            no_seed_list.new_connection_tls(27017, &seed_list),
            TlsMode::Disable,
            "an option the engine does not read changes nothing"
        );
    }

    #[test]
    fn a_network_engine_offers_its_port_and_its_logins() {
        assert_eq!(NETWORK.default_port(), Some(5432));
        assert!(!NETWORK.is_file_based());
        assert_eq!(NETWORK.file_format(), None);
        assert!(NETWORK.supports(AuthMode::Password));
        assert!(!NETWORK.supports(AuthMode::Kerberos));
    }

    #[test]
    fn a_tls_only_engine_opens_a_record_with_no_port_on_its_default() {
        let tls_only = DriverCapabilities {
            endpoint: EndpointKind::Network { default_port: 443 },
            tls: Some(TlsCapabilities {
                modes: &[TlsMode::Require, TlsMode::VerifyFull],
                default_mode: TlsMode::VerifyFull,
                tls_ports: &[443],
                ca_file: true,
                client_identity: false,
                server_name_override: crate::ServerNameOverride::AnyRoute,
            }),
            ..NETWORK
        };
        assert!(tls_only.tls_is_mandatory());

        // A record that never carried a port opens on the secure default.
        assert_eq!(
            tls_only.network_endpoint("api.example.com", 0).unwrap().to_string(),
            "api.example.com:443"
        );
        // A port the user set is still honoured.
        assert_eq!(
            tls_only.network_endpoint("api.example.com", 8443).unwrap().to_string(),
            "api.example.com:8443"
        );
        // An engine whose port the user chooses still refuses a 0.
        assert!(!NETWORK.tls_is_mandatory());
        assert_eq!(
            NETWORK.network_endpoint("db.example.com", 0).unwrap_err(),
            ConfigError::InvalidPort
        );
    }

    #[test]
    fn a_socket_host_needs_an_engine_that_reads_one_and_no_tunnel() {
        const SOCKET: LocalSocket = LocalSocket::Folder {
            file_prefix: ".s.PGSQL.",
            defaults: &["/run/postgresql"],
        };
        let with_socket = DriverCapabilities {
            network_options: &[NetworkOption::LocalSocket(SOCKET)],
            ..NETWORK
        };

        const FILE: LocalSocket = LocalSocket::File {
            defaults: &["/run/mysqld/mysqld.sock"],
        };
        let with_file = DriverCapabilities {
            network_options: &[NetworkOption::LocalSocket(FILE)],
            ..NETWORK
        };
        let plain = TlsMode::Disable;

        assert_eq!(with_socket.local_socket(), Some(SOCKET));
        assert_eq!(NETWORK.local_socket(), None);
        assert_eq!(with_socket.check_socket_host("/run/postgresql", false, plain), Ok(()));
        assert_eq!(
            with_socket.check_socket_host("db.example.com", true, TlsMode::VerifyFull),
            Ok(())
        );
        assert_eq!(
            with_socket.check_socket_host("/run/postgresql", true, plain),
            Err(ConfigError::LocalSocketOverSsh)
        );
        assert_eq!(
            NETWORK.check_socket_host(" /run/postgresql", false, plain),
            Err(ConfigError::LocalSocketUnsupported)
        );
        assert_eq!(
            with_socket.check_socket_host("/run/postgresql", false, TlsMode::Require),
            Err(ConfigError::TlsOverLocalSocket)
        );
        assert_eq!(
            with_socket.check_socket_host("/run/postgresql", false, TlsMode::Prefer),
            Ok(()),
            "a new PostgreSQL connection's default refused its own socket"
        );
        assert_eq!(
            with_file.check_socket_host("/run/mysqld/mysqld.sock", false, TlsMode::VerifyFull),
            Ok(())
        );
    }
}
