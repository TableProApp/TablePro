use std::path::PathBuf;

use thiserror::Error;

use crate::{CertificateFileProblem, TransportClass};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConfigError {
    #[error("the host is empty")]
    EmptyHost,

    #[error("the host contains spaces or control characters")]
    InvalidHost,

    #[error("the port must be between 1 and 65535")]
    InvalidPort,

    #[error("the path must be absolute")]
    RelativePath,

    #[error("this TLS mode is not supported")]
    UnsupportedTlsMode,

    #[error("a CA file needs Verify full and a driver that accepts one")]
    CaFileUnsupported,

    #[error("a client certificate needs TLS turned on and a driver that accepts one")]
    ClientIdentityUnsupported,

    #[error("a client certificate needs both a certificate file and a key file")]
    ClientIdentityIncomplete,

    #[error("CA file {}: {problem}", .path.display())]
    CaFile {
        path: PathBuf,
        problem: CertificateFileProblem,
    },

    #[error("client certificate file {}: {problem}", .path.display())]
    ClientIdentityFile {
        path: PathBuf,
        problem: CertificateFileProblem,
    },

    #[error("the TLS server name is not a valid DNS name or IP address")]
    InvalidServerName,

    #[error("a TLS server name override is not supported over {route}")]
    ServerNameOverrideUnsupported { route: TransportClass },

    #[error("this authentication method is not supported")]
    AuthModeUnsupported,

    #[error("a database name is required")]
    DatabaseRequired,

    /// A key-value engine numbers its databases.
    #[error("the database must be a number from 0")]
    DatabaseNumber,

    /// A seed list names every server of a cluster, and an SSH forward
    /// reaches one host.
    #[error("a DNS seed list cannot be reached through an SSH tunnel")]
    SeedListOverSsh,

    #[error("this connection option is not supported by the driver")]
    NetworkOptionUnsupported,

    #[error("a replica set's members cannot be reached through an SSH tunnel")]
    HostListOverSsh,

    #[error("a DNS seed list names the servers, so it takes no other hosts")]
    HostListWithSeedList,

    #[error("the instance name is empty or is not one SQL Server Browser can be asked for")]
    InvalidInstanceName,

    /// SQL Server Browser answers over UDP, which a forward does not carry.
    #[error("a named instance cannot be looked up through an SSH tunnel")]
    NamedInstanceOverSsh,

    #[error("this driver does not connect through a local socket")]
    LocalSocketUnsupported,

    #[error("a local socket is on this computer, so an SSH tunnel cannot reach it")]
    LocalSocketOverSsh,

    #[error("TLS is not used over a local socket")]
    TlsOverLocalSocket,

    // The macOS app opens a database file on the SSH host through an agent it runs there; no other app has one.
    #[error("a database file on the SSH host cannot be opened from this app")]
    RemoteFileOverSsh,

    // Only the macOS app opens DuckDB on a server or in MotherDuck.
    #[error("a DuckDB connection to a server or to MotherDuck cannot be opened from this app")]
    DuckDbNotAFile,

    #[error("this connection requires Oracle network encryption, and the server offers none")]
    OracleNetworkEncryption,

    #[error("an access token is required")]
    AccessTokenMissing,

    #[error("the access token contains spaces or characters no token has")]
    AccessTokenInvalid,

    #[error("an access token is only sent over an encrypted connection")]
    AccessTokenNeedsTls,

    #[error("a password is only sent to this server over an encrypted connection")]
    PasswordNeedsTls,

    // What only the macOS app has, which a synced connection can name.
    #[error("the connection signs in with an IAM token, which this app cannot make, and no password is stored")]
    IamSignInUnsupported,

    #[error("the connection's MongoDB Auth Mechanism is not supported by this app")]
    MongoSignInUnsupported,

    #[error("the connection's SASL Mechanism is SCRAM, and this app signs in to Kafka with PLAIN only")]
    KafkaScramUnsupported,

    #[error("the connection's Connection Mode is Sentinel or Cluster, and this app connects to one Redis server")]
    RedisModeUnsupported,

    #[error("the connection signs in with a JWT access token, which this app cannot send, and no password is stored")]
    TrinoJwtUnsupported,
}

impl ConfigError {
    /// A name for the variant that stays the same across releases, for
    /// a caller outside Rust, such as another platform's UI, that words the error itself. The variant's fields are its parameters.
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyHost => "config.empty_host",
            Self::InvalidHost => "config.invalid_host",
            Self::InvalidPort => "config.invalid_port",
            Self::RelativePath => "config.relative_path",
            Self::UnsupportedTlsMode => "config.unsupported_tls_mode",
            Self::CaFileUnsupported => "config.ca_file_unsupported",
            Self::ClientIdentityUnsupported => "config.client_identity_unsupported",
            Self::ClientIdentityIncomplete => "config.client_identity_incomplete",
            Self::CaFile { .. } => "config.ca_file",
            Self::ClientIdentityFile { .. } => "config.client_identity_file",
            Self::InvalidServerName => "config.invalid_server_name",
            Self::ServerNameOverrideUnsupported { .. } => "config.server_name_override_unsupported",
            Self::AuthModeUnsupported => "config.auth_mode_unsupported",
            Self::DatabaseRequired => "config.database_required",
            Self::DatabaseNumber => "config.database_number",
            Self::SeedListOverSsh => "config.seed_list_over_ssh",
            Self::NetworkOptionUnsupported => "config.network_option_unsupported",
            Self::HostListOverSsh => "config.host_list_over_ssh",
            Self::HostListWithSeedList => "config.host_list_with_seed_list",
            Self::InvalidInstanceName => "config.invalid_instance_name",
            Self::NamedInstanceOverSsh => "config.named_instance_over_ssh",
            Self::LocalSocketUnsupported => "config.local_socket_unsupported",
            Self::LocalSocketOverSsh => "config.local_socket_over_ssh",
            Self::TlsOverLocalSocket => "config.tls_over_local_socket",
            Self::RemoteFileOverSsh => "config.remote_file_over_ssh",
            Self::DuckDbNotAFile => "config.duckdb_not_a_file",
            Self::OracleNetworkEncryption => "config.oracle_network_encryption",
            Self::AccessTokenMissing => "config.access_token_missing",
            Self::AccessTokenInvalid => "config.access_token_invalid",
            Self::AccessTokenNeedsTls => "config.access_token_needs_tls",
            Self::PasswordNeedsTls => "config.password_needs_tls",
            Self::IamSignInUnsupported => "config.iam_sign_in_unsupported",
            Self::MongoSignInUnsupported => "config.mongo_sign_in_unsupported",
            Self::KafkaScramUnsupported => "config.kafka_scram_unsupported",
            Self::RedisModeUnsupported => "config.redis_mode_unsupported",
            Self::TrinoJwtUnsupported => "config.trino_jwt_unsupported",
        }
    }
}
