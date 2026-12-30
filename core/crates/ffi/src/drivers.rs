use std::sync::Arc;

use tablepro_core::{
    AuthMode, DataModel, DatabaseDriver, DriverRegistry, EndpointKind, EngineCategory, NetworkOption, NetworkOptions,
    ServerNameOverride,
};
use tablepro_storage::offers_file_access;

use crate::library::TlsModeTag;

// Compiled in until the driver ABI lands (core/docs/decisions/0004-driver-plugin-abi.md).
pub(crate) fn registry() -> DriverRegistry {
    let drivers: [Arc<dyn DatabaseDriver>; _] = [
        #[cfg(feature = "bigquery")]
        Arc::new(tablepro_driver_bigquery::BigQueryDriver),
        #[cfg(feature = "bigtable")]
        Arc::new(tablepro_driver_bigtable::BigtableDriver),
        #[cfg(feature = "cassandra")]
        Arc::new(tablepro_driver_cassandra::CassandraDriver),
        #[cfg(feature = "clickhouse")]
        Arc::new(tablepro_driver_clickhouse::ClickhouseDriver),
        #[cfg(feature = "cloudflarer2sql")]
        Arc::new(tablepro_driver_cloudflarer2sql::CloudflareR2SqlDriver),
        #[cfg(feature = "duckdb")]
        Arc::new(tablepro_driver_duckdb::DuckDbDriver),
        #[cfg(feature = "firestore")]
        Arc::new(tablepro_driver_firestore::FirestoreDriver),
        #[cfg(feature = "hana")]
        Arc::new(tablepro_driver_hana::HanaDriver),
        #[cfg(feature = "libsql")]
        Arc::new(tablepro_driver_libsql::LibsqlDriver),
        #[cfg(feature = "mongodb")]
        Arc::new(tablepro_driver_mongodb::MongoDriver),
        #[cfg(feature = "mssql")]
        Arc::new(tablepro_driver_mssql::MssqlDriver),
        #[cfg(feature = "mysql")]
        Arc::new(tablepro_driver_mysql::MysqlDriver),
        #[cfg(feature = "oracle")]
        Arc::new(tablepro_driver_oracle::OracleDriver),
        #[cfg(feature = "postgres")]
        Arc::new(tablepro_driver_postgres::PgDriver),
        #[cfg(feature = "redis")]
        Arc::new(tablepro_driver_redis::RedisDriver),
        #[cfg(feature = "snowflake")]
        Arc::new(tablepro_driver_snowflake::SnowflakeDriver),
        #[cfg(feature = "spanner")]
        Arc::new(tablepro_driver_spanner::SpannerDriver),
        #[cfg(feature = "sqlite")]
        Arc::new(tablepro_driver_sqlite::SqliteDriver),
        #[cfg(feature = "trino")]
        Arc::new(tablepro_driver_trino::TrinoDriver),
    ];
    let mut registry = DriverRegistry::new();
    for driver in drivers {
        registry.register(driver);
    }
    registry
}

/// An engine, as the connect dialog lists it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DriverInfo {
    pub id: String,
    pub display_name: String,
    pub data_model: DataModelTag,
    pub category: EngineCategoryTag,
    pub endpoint: EndpointInfo,
    pub supported_tls_modes: Vec<TlsModeTag>,
    // What a new connection starts on (core/docs/decisions/0014-tls-mode-of-a-new-connection.md).
    pub default_tls_mode: TlsModeTag,
    // Ports where a new connection starts on VerifyFull instead.
    pub tls_ports: Vec<u16>,
    pub server_name_override: ServerNameOverrideTag,
    pub auth_modes: Vec<AuthModeTag>,
    pub supports_client_identity: bool,
    // Whether a connection carries the choice to let its SQL reach files outside the database.
    pub offers_file_access: bool,
    // Whether a connect is refused until a database is named.
    pub database_required: bool,
    // Whether a connection names a service or a SID and may log in as SYSDBA or SYSOPER.
    pub offers_oracle_login: bool,
}

// How a connection signs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AuthModeTag {
    Password,
    // The Kerberos ticket the person holds, or on Windows the account they signed in with.
    Integrated,
    // A Microsoft Entra ID access token, given and stored as the database password. SQL Server alone.
    EntraToken,
}

impl From<AuthMode> for AuthModeTag {
    fn from(mode: AuthMode) -> Self {
        match mode {
            AuthMode::Password => Self::Password,
            AuthMode::Kerberos => Self::Integrated,
            AuthMode::EntraToken => Self::EntraToken,
        }
    }
}

impl From<AuthModeTag> for AuthMode {
    fn from(mode: AuthModeTag) -> Self {
        match mode {
            AuthModeTag::Password => Self::Password,
            AuthModeTag::Integrated => Self::Kerberos,
            AuthModeTag::EntraToken => Self::EntraToken,
        }
    }
}

/// Where the certificate can be checked against a name other than the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServerNameOverrideTag {
    AnyRoute,
    SshForwardOnly,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DataModelTag {
    Relational,
    KeyValue,
    Document,
}

/// The family the connect dialog lists the engine under, in the order it
/// lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineCategoryTag {
    Relational,
    Document,
    KeyValue,
    Analytical,
    WideColumn,
}

impl From<EngineCategory> for EngineCategoryTag {
    fn from(category: EngineCategory) -> Self {
        match category {
            EngineCategory::Relational => Self::Relational,
            EngineCategory::Document => Self::Document,
            EngineCategory::KeyValue => Self::KeyValue,
            EngineCategory::Analytical => Self::Analytical,
            EngineCategory::WideColumn => Self::WideColumn,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EndpointInfo {
    Network {
        default_port: u16,
    },
    /// Opens a file, and claims these name suffixes, the one a new file
    /// gets first.
    File {
        suffixes: Vec<String>,
        /// Whether a connection's password is the key of an encrypted file.
        opens_encrypted_files: bool,
    },
}

impl DriverInfo {
    pub(crate) fn of(driver: &dyn DatabaseDriver) -> Self {
        let capabilities = driver.capabilities();
        Self {
            id: driver.id().to_owned(),
            display_name: driver.display_name().to_owned(),
            data_model: match capabilities.data_model {
                DataModel::Relational => DataModelTag::Relational,
                DataModel::KeyValue => DataModelTag::KeyValue,
                DataModel::Document => DataModelTag::Document,
            },
            category: driver.category().into(),
            supported_tls_modes: capabilities
                .tls
                .map_or_else(Vec::new, |tls| tls.modes.iter().map(|mode| (*mode).into()).collect()),
            default_tls_mode: capabilities
                .new_connection_tls(capabilities.default_port().unwrap_or(0), &NetworkOptions::default())
                .into(),
            tls_ports: capabilities.tls.map_or_else(Vec::new, |tls| tls.tls_ports.to_vec()),
            server_name_override: match capabilities.tls.map(|tls| tls.server_name_override) {
                Some(ServerNameOverride::AnyRoute) => ServerNameOverrideTag::AnyRoute,
                Some(ServerNameOverride::SshForwardOnly) => ServerNameOverrideTag::SshForwardOnly,
                Some(ServerNameOverride::Unsupported) | None => ServerNameOverrideTag::Unsupported,
            },
            auth_modes: capabilities.auth_modes.iter().map(|mode| (*mode).into()).collect(),
            supports_client_identity: capabilities.tls.is_some_and(|tls| tls.client_identity),
            offers_file_access: offers_file_access(driver.id()),
            database_required: capabilities.database_required,
            offers_oracle_login: capabilities.offers(NetworkOption::OracleLogin),
            endpoint: match &capabilities.endpoint {
                EndpointKind::Network { default_port } => EndpointInfo::Network {
                    default_port: *default_port,
                },
                EndpointKind::File(format) => EndpointInfo::File {
                    suffixes: format.suffixes.iter().map(|suffix| (*suffix).to_owned()).collect(),
                    opens_encrypted_files: format.opens_encrypted_files,
                },
            },
        }
    }
}

#[cfg(test)]
mod linked_engines {
    use super::*;

    #[test]
    fn a_build_links_the_engines_its_features_name_and_no_other() {
        let named = [
            ("bigquery", cfg!(feature = "bigquery")),
            ("bigtable", cfg!(feature = "bigtable")),
            ("cassandra", cfg!(feature = "cassandra")),
            ("clickhouse", cfg!(feature = "clickhouse")),
            ("cloudflarer2sql", cfg!(feature = "cloudflarer2sql")),
            ("duckdb", cfg!(feature = "duckdb")),
            ("firestore", cfg!(feature = "firestore")),
            ("hana", cfg!(feature = "hana")),
            ("libsql", cfg!(feature = "libsql")),
            ("mongodb", cfg!(feature = "mongodb")),
            ("mssql", cfg!(feature = "mssql")),
            ("mysql", cfg!(feature = "mysql")),
            ("oracle", cfg!(feature = "oracle")),
            ("postgres", cfg!(feature = "postgres")),
            ("redis", cfg!(feature = "redis")),
            ("snowflake", cfg!(feature = "snowflake")),
            ("spanner", cfg!(feature = "spanner")),
            ("sqlite", cfg!(feature = "sqlite")),
            ("trino", cfg!(feature = "trino")),
        ];
        let named: Vec<&str> = named.into_iter().filter(|(_, on)| *on).map(|(id, _)| id).collect();
        let registry = registry();
        let mut linked: Vec<&str> = registry.iter().map(|driver| driver.id()).collect();
        linked.sort_unstable();

        assert_eq!(linked, named);
    }
}

#[cfg(all(test, feature = "engines"))]
mod tests {
    use super::*;

    #[test]
    fn every_engine_is_linked_in() {
        let registry = registry();
        let mut ids: Vec<&str> = registry.iter().map(|driver| driver.id()).collect();
        ids.sort_unstable();

        assert_eq!(
            ids,
            [
                "bigquery",
                "bigtable",
                "cassandra",
                "clickhouse",
                "cloudflarer2sql",
                "duckdb",
                "firestore",
                "hana",
                "libsql",
                "mongodb",
                "mssql",
                "mysql",
                "oracle",
                "postgres",
                "redis",
                "snowflake",
                "spanner",
                "sqlite",
                "trino"
            ]
        );
    }

    #[test]
    fn each_engine_is_listed_under_the_family_the_macos_app_gives_it() {
        let registry = registry();
        let category = |id: &str| {
            registry
                .iter()
                .find(|driver| driver.id() == id)
                .map(|driver| DriverInfo::of(driver.as_ref()).category)
        };

        for id in [
            "cloudflarer2sql",
            "hana",
            "libsql",
            "mssql",
            "mysql",
            "oracle",
            "postgres",
            "spanner",
            "sqlite",
        ] {
            assert_eq!(category(id), Some(EngineCategoryTag::Relational), "{id}");
        }
        for id in ["firestore", "mongodb"] {
            assert_eq!(category(id), Some(EngineCategoryTag::Document), "{id}");
        }
        assert_eq!(category("redis"), Some(EngineCategoryTag::KeyValue));
        for id in ["bigquery", "clickhouse", "duckdb", "snowflake", "trino"] {
            assert_eq!(category(id), Some(EngineCategoryTag::Analytical), "{id}");
        }
        for id in ["bigtable", "cassandra"] {
            assert_eq!(category(id), Some(EngineCategoryTag::WideColumn), "{id}");
        }
    }

    #[test]
    fn only_duckdb_offers_the_choice_to_reach_other_files() {
        let offering: Vec<String> = registry()
            .iter()
            .map(|driver| DriverInfo::of(driver.as_ref()))
            .filter(|info| info.offers_file_access)
            .map(|info| info.id)
            .collect();

        assert_eq!(offering, ["duckdb"]);
    }

    #[test]
    fn an_engine_that_names_a_database_in_its_url_needs_one_before_it_connects() {
        let mut needing: Vec<String> = registry()
            .iter()
            .map(|driver| DriverInfo::of(driver.as_ref()))
            .filter(|info| info.database_required)
            .map(|info| info.id)
            .collect();

        // Cloudflare R2 SQL carries the bucket and Spanner the database in the URL.
        needing.sort();
        assert_eq!(needing, ["cloudflarer2sql", "mysql", "oracle", "spanner"]);
    }

    #[test]
    fn only_oracle_offers_a_sid_and_a_role() {
        let offering: Vec<String> = registry()
            .iter()
            .map(|driver| DriverInfo::of(driver.as_ref()))
            .filter(|info| info.offers_oracle_login)
            .map(|info| info.id)
            .collect();

        assert_eq!(offering, ["oracle"]);
    }

    #[test]
    fn the_form_gets_each_drivers_tls_and_login_capabilities() {
        for driver in registry().iter() {
            let info = DriverInfo::of(driver.as_ref());
            assert_eq!(
                info.supported_tls_modes.contains(&TlsModeTag::Strict),
                driver.id() == "mssql"
            );
            assert_eq!(
                info.auth_modes.contains(&AuthModeTag::Integrated),
                driver.capabilities().supports(AuthMode::Kerberos)
            );
            assert_eq!(
                info.auth_modes.contains(&AuthModeTag::EntraToken),
                driver.id() == "mssql"
            );
        }
        assert!(
            DriverInfo::of(&tablepro_driver_sqlite::SqliteDriver)
                .supported_tls_modes
                .is_empty()
        );
    }

    // A pull reads the record's type, and a save the driver, to tell when a password would become a file's key.
    #[test]
    fn the_wire_and_the_drivers_agree_on_which_engines_open_a_file() {
        for driver in registry().iter() {
            let wire = tablepro_records::schema::wire_type(driver.id());
            assert_eq!(
                tablepro_records::schema::opens_a_file(wire),
                driver.capabilities().is_file_based(),
                "{wire}"
            );
        }
    }

    #[test]
    fn a_new_connection_starts_on_the_mode_the_engines_own_client_starts_on() {
        let expected = [
            ("bigquery", TlsModeTag::VerifyFull),
            ("bigtable", TlsModeTag::VerifyFull),
            ("cassandra", TlsModeTag::Disable),
            ("clickhouse", TlsModeTag::Disable),
            ("cloudflarer2sql", TlsModeTag::VerifyFull),
            ("duckdb", TlsModeTag::Disable),
            ("firestore", TlsModeTag::VerifyFull),
            ("hana", TlsModeTag::VerifyFull),
            ("libsql", TlsModeTag::VerifyFull),
            ("mongodb", TlsModeTag::Disable),
            ("mssql", TlsModeTag::VerifyFull),
            ("mysql", TlsModeTag::Prefer),
            ("oracle", TlsModeTag::Disable),
            ("postgres", TlsModeTag::Prefer),
            ("redis", TlsModeTag::Disable),
            ("snowflake", TlsModeTag::VerifyFull),
            ("spanner", TlsModeTag::VerifyFull),
            ("sqlite", TlsModeTag::Disable),
            ("trino", TlsModeTag::Disable),
        ];
        for driver in registry().iter() {
            let info = DriverInfo::of(driver.as_ref());
            let wanted = expected.iter().find(|(id, _)| *id == info.id).map(|(_, mode)| *mode);
            assert_eq!(Some(info.default_tls_mode), wanted, "{}", info.id);
            assert!(
                info.supported_tls_modes.is_empty() || info.supported_tls_modes.contains(&info.default_tls_mode),
                "{}",
                info.id
            );
            assert_eq!(
                info.supported_tls_modes.contains(&TlsModeTag::Prefer),
                matches!(info.id.as_str(), "hana" | "mysql" | "postgres"),
                "{}",
                info.id
            );
            assert!(
                info.tls_ports.is_empty() || info.supported_tls_modes.contains(&TlsModeTag::VerifyFull),
                "{}",
                info.id
            );
        }
    }

    #[test]
    fn the_form_learns_where_a_server_name_can_be_checked() {
        fn tag(driver: &dyn DatabaseDriver) -> ServerNameOverrideTag {
            DriverInfo::of(driver).server_name_override
        }

        assert_eq!(
            tag(&tablepro_driver_postgres::PgDriver),
            ServerNameOverrideTag::AnyRoute
        );
        assert_eq!(
            tag(&tablepro_driver_mysql::MysqlDriver),
            ServerNameOverrideTag::SshForwardOnly
        );
        assert_eq!(
            tag(&tablepro_driver_sqlite::SqliteDriver),
            ServerNameOverrideTag::Unsupported
        );
    }

    #[test]
    fn a_file_engine_lists_its_suffixes() {
        let sqlite = DriverInfo::of(&tablepro_driver_sqlite::SqliteDriver);

        assert_eq!(sqlite.display_name, "SQLite");
        assert!(
            matches!(&sqlite.endpoint, EndpointInfo::File { suffixes, .. } if suffixes.iter().any(|s| s == "sqlite"))
        );
    }
}
