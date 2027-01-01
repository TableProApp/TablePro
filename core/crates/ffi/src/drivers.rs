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
        #[cfg(feature = "cloudflared1")]
        Arc::new(tablepro_driver_cloudflared1::CloudflareD1Driver),
        #[cfg(feature = "cloudflarer2sql")]
        Arc::new(tablepro_driver_cloudflarer2sql::CloudflareR2SqlDriver),
        #[cfg(feature = "duckdb")]
        Arc::new(tablepro_driver_duckdb::DuckDbDriver),
        #[cfg(feature = "elasticsearch")]
        Arc::new(tablepro_driver_elasticsearch::ElasticsearchDriver),
        #[cfg(feature = "etcd")]
        Arc::new(tablepro_driver_etcd::EtcdDriver),
        #[cfg(feature = "firestore")]
        Arc::new(tablepro_driver_firestore::FirestoreDriver),
        #[cfg(feature = "hana")]
        Arc::new(tablepro_driver_hana::HanaDriver),
        #[cfg(feature = "influxdb")]
        Arc::new(tablepro_driver_influxdb::InfluxDriver),
        #[cfg(feature = "kafka")]
        Arc::new(tablepro_driver_kafka::KafkaDriver),
        #[cfg(feature = "kingbasees")]
        Arc::new(tablepro_driver_postgres::KingbaseDriver),
        #[cfg(feature = "libsql")]
        Arc::new(tablepro_driver_libsql::LibsqlDriver),
        #[cfg(feature = "memcached")]
        Arc::new(tablepro_driver_memcached::MemcachedDriver),
        #[cfg(feature = "mongodb")]
        Arc::new(tablepro_driver_mongodb::MongoDriver),
        #[cfg(feature = "mssql")]
        Arc::new(tablepro_driver_mssql::MssqlDriver),
        #[cfg(feature = "mysql")]
        Arc::new(tablepro_driver_mysql::MysqlDriver),
        #[cfg(feature = "neo4j")]
        Arc::new(tablepro_driver_neo4j::Neo4jDriver),
        #[cfg(feature = "oracle")]
        Arc::new(tablepro_driver_oracle::OracleDriver),
        #[cfg(feature = "postgres")]
        Arc::new(tablepro_driver_postgres::PgDriver),
        #[cfg(feature = "qdrant")]
        Arc::new(tablepro_driver_qdrant::QdrantDriver),
        #[cfg(feature = "redis")]
        Arc::new(tablepro_driver_redis::RedisDriver),
        #[cfg(feature = "snowflake")]
        Arc::new(tablepro_driver_snowflake::SnowflakeDriver),
        #[cfg(feature = "spanner")]
        Arc::new(tablepro_driver_spanner::SpannerDriver),
        #[cfg(feature = "sqlite")]
        Arc::new(tablepro_driver_sqlite::SqliteDriver),
        #[cfg(feature = "starrocks")]
        Arc::new(tablepro_driver_mysql::StarRocksDriver),
        #[cfg(feature = "surrealdb")]
        Arc::new(tablepro_driver_surrealdb::SurrealDriver),
        #[cfg(feature = "trino")]
        Arc::new(tablepro_driver_trino::TrinoDriver),
        #[cfg(feature = "typesense")]
        Arc::new(tablepro_driver_typesense::TypesenseDriver),
        #[cfg(feature = "weaviate")]
        Arc::new(tablepro_driver_weaviate::WeaviateDriver),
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
        /// Whether the engine copies a database to a file and restores from one.
        backs_up_to_file: bool,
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
                    backs_up_to_file: format.backs_up_to_file,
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
            ("cloudflared1", cfg!(feature = "cloudflared1")),
            ("cloudflarer2sql", cfg!(feature = "cloudflarer2sql")),
            ("duckdb", cfg!(feature = "duckdb")),
            ("elasticsearch", cfg!(feature = "elasticsearch")),
            ("etcd", cfg!(feature = "etcd")),
            ("firestore", cfg!(feature = "firestore")),
            ("hana", cfg!(feature = "hana")),
            ("influxdb", cfg!(feature = "influxdb")),
            ("kafka", cfg!(feature = "kafka")),
            ("kingbasees", cfg!(feature = "kingbasees")),
            ("libsql", cfg!(feature = "libsql")),
            ("memcached", cfg!(feature = "memcached")),
            ("mongodb", cfg!(feature = "mongodb")),
            ("mssql", cfg!(feature = "mssql")),
            ("mysql", cfg!(feature = "mysql")),
            ("neo4j", cfg!(feature = "neo4j")),
            ("oracle", cfg!(feature = "oracle")),
            ("postgres", cfg!(feature = "postgres")),
            ("qdrant", cfg!(feature = "qdrant")),
            ("redis", cfg!(feature = "redis")),
            ("snowflake", cfg!(feature = "snowflake")),
            ("spanner", cfg!(feature = "spanner")),
            ("sqlite", cfg!(feature = "sqlite")),
            ("starrocks", cfg!(feature = "starrocks")),
            ("surrealdb", cfg!(feature = "surrealdb")),
            ("trino", cfg!(feature = "trino")),
            ("typesense", cfg!(feature = "typesense")),
            ("weaviate", cfg!(feature = "weaviate")),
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

    // Linked only when `engines-unvalidated` turns them on (core ADR 0165).
    const STILL_GATED: [&str; 8] = [
        "bigquery",
        "bigtable",
        "elasticsearch",
        "firestore",
        "hana",
        "neo4j",
        "snowflake",
        "spanner",
    ];
    // A Mac has no TLS mode to choose for an HTTPS cloud engine, so these skip the Mac-TLS check. Neo4j is a scaffold
    // that can't connect yet.
    const NO_MAC_TLS: [&str; 8] = [
        "bigquery",
        "bigtable",
        "cloudflared1",
        "cloudflarer2sql",
        "firestore",
        "neo4j",
        "snowflake",
        "spanner",
    ];

    #[test]
    fn every_engine_is_linked_in() {
        let registry = registry();
        let mut ids: Vec<&str> = registry.iter().map(|driver| driver.id()).collect();
        ids.sort_unstable();

        let mut expected = vec![
            "cassandra",
            "clickhouse",
            "cloudflared1",
            "cloudflarer2sql",
            "duckdb",
            "etcd",
            "influxdb",
            "kafka",
            "kingbasees",
            "libsql",
            "memcached",
            "mongodb",
            "mssql",
            "mysql",
            "oracle",
            "postgres",
            "qdrant",
            "redis",
            "sqlite",
            "starrocks",
            "surrealdb",
            "trino",
            "typesense",
            "weaviate",
        ];
        if cfg!(feature = "engines-unvalidated") {
            expected.extend(STILL_GATED);
        }
        expected.sort_unstable();

        assert_eq!(ids, expected);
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
            "cloudflared1",
            "cloudflarer2sql",
            "kingbasees",
            "libsql",
            "mssql",
            "mysql",
            "oracle",
            "postgres",
            "sqlite",
        ] {
            assert_eq!(category(id), Some(EngineCategoryTag::Relational), "{id}");
        }
        for id in ["mongodb", "qdrant", "surrealdb", "typesense", "weaviate"] {
            assert_eq!(category(id), Some(EngineCategoryTag::Document), "{id}");
        }
        for id in ["etcd", "kafka", "memcached", "redis"] {
            assert_eq!(category(id), Some(EngineCategoryTag::KeyValue), "{id}");
        }
        for id in ["clickhouse", "duckdb", "influxdb", "starrocks", "trino"] {
            assert_eq!(category(id), Some(EngineCategoryTag::Analytical), "{id}");
        }
        assert_eq!(category("cassandra"), Some(EngineCategoryTag::WideColumn));
        if cfg!(feature = "engines-unvalidated") {
            for id in ["hana", "spanner"] {
                assert_eq!(category(id), Some(EngineCategoryTag::Relational), "{id}");
            }
            // Neo4j has no graph model yet, so it lists as a document store (docs/drivers/neo4j.md).
            for id in ["elasticsearch", "firestore", "neo4j"] {
                assert_eq!(category(id), Some(EngineCategoryTag::Document), "{id}");
            }
            for id in ["bigquery", "snowflake"] {
                assert_eq!(category(id), Some(EngineCategoryTag::Analytical), "{id}");
            }
            assert_eq!(category("bigtable"), Some(EngineCategoryTag::WideColumn));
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
    fn the_engines_that_need_a_database_named_before_they_connect() {
        let mut needing: Vec<String> = registry()
            .iter()
            .map(|driver| DriverInfo::of(driver.as_ref()))
            .filter(|info| info.database_required)
            .map(|info| info.id)
            .collect();

        // Cloudflare D1 carries the database and R2 SQL the bucket in the URL.
        let mut expected = vec!["cloudflared1", "cloudflarer2sql", "mysql", "oracle"];
        // Spanner carries the database in the URL.
        if cfg!(feature = "engines-unvalidated") {
            expected.extend(["spanner"]);
        }
        needing.sort();
        expected.sort_unstable();
        assert_eq!(needing, expected);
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

    // A connection made on a Mac with nothing changed has to open here too, on every engine an app links.
    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "JSON in a test is written with json!; its key order means nothing to the reader"
    )]
    fn the_mac_s_default_and_preferred_open_in_a_mode_the_driver_has() {
        use tablepro_core::TlsMode;
        use tablepro_sync::adapters::library::{DriverNames, team_connection};

        for driver in registry().iter() {
            let info = DriverInfo::of(driver.as_ref());
            if info.supported_tls_modes.is_empty() || NO_MAC_TLS.contains(&driver.id()) {
                continue;
            }
            let mac = tablepro_storage::MAC_TLS
                .iter()
                .find(|mac| mac.driver_id == driver.id())
                .unwrap_or_else(|| panic!("{} has no row in MAC_TLS", driver.id()));
            let opens = |mode: TlsMode| {
                let name = match mode {
                    TlsMode::Disable => "Disabled",
                    TlsMode::Prefer => "Preferred",
                    TlsMode::VerifyFull => "Verify Identity",
                    other => panic!("no Mac engine starts on {other:?}"),
                };
                let made_on_a_mac = serde_json::json!({"name": "Shop", "host": "db.example.com", "port": 4000,
                    "database": "", "username": "app", "type": tablepro_storage::wire_type(driver.id()),
                    "sslConfig": {"mode": name}});
                let saved = team_connection(uuid::Uuid::nil(), &made_on_a_mac, DriverNames::Core);
                assert_eq!(saved.driver_id, driver.id());
                saved.tls.mode
            };

            assert_eq!(opens(TlsMode::Prefer), mac.preferred, "{}", info.id);
            for asked in [mac.default, TlsMode::Prefer] {
                assert!(
                    info.supported_tls_modes.contains(&opens(asked).into()),
                    "{} opens the Mac's {asked:?} in a mode it lacks",
                    info.id
                );
            }
        }
    }

    #[test]
    fn a_new_connection_starts_on_the_mode_the_engines_own_client_starts_on() {
        let expected = [
            ("bigquery", TlsModeTag::VerifyFull),
            ("bigtable", TlsModeTag::VerifyFull),
            ("cassandra", TlsModeTag::Disable),
            ("clickhouse", TlsModeTag::Disable),
            ("cloudflared1", TlsModeTag::VerifyFull),
            ("cloudflarer2sql", TlsModeTag::VerifyFull),
            ("duckdb", TlsModeTag::Disable),
            ("elasticsearch", TlsModeTag::Disable),
            ("etcd", TlsModeTag::Disable),
            ("firestore", TlsModeTag::VerifyFull),
            ("hana", TlsModeTag::VerifyFull),
            ("influxdb", TlsModeTag::Disable),
            ("kafka", TlsModeTag::Disable),
            ("kingbasees", TlsModeTag::Prefer),
            ("libsql", TlsModeTag::VerifyFull),
            ("memcached", TlsModeTag::Disable),
            ("mongodb", TlsModeTag::Disable),
            ("mssql", TlsModeTag::VerifyFull),
            ("mysql", TlsModeTag::Prefer),
            ("neo4j", TlsModeTag::Disable),
            ("oracle", TlsModeTag::Disable),
            ("postgres", TlsModeTag::Prefer),
            ("qdrant", TlsModeTag::Disable),
            ("redis", TlsModeTag::Disable),
            ("snowflake", TlsModeTag::VerifyFull),
            ("spanner", TlsModeTag::VerifyFull),
            ("sqlite", TlsModeTag::Disable),
            ("starrocks", TlsModeTag::Prefer),
            ("surrealdb", TlsModeTag::Disable),
            ("trino", TlsModeTag::Disable),
            ("typesense", TlsModeTag::Disable),
            // 443 is a TLS port, so a new Weaviate connection starts on VerifyFull.
            ("weaviate", TlsModeTag::VerifyFull),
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
                matches!(
                    info.id.as_str(),
                    "hana" | "kingbasees" | "mysql" | "postgres" | "starrocks"
                ),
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
        let duckdb = DriverInfo::of(&tablepro_driver_duckdb::DuckDbDriver);

        assert_eq!(sqlite.display_name, "SQLite");
        assert!(matches!(
            &sqlite.endpoint,
            EndpointInfo::File {
                suffixes,
                backs_up_to_file: true,
                ..
            } if suffixes.iter().any(|s| s == "sqlite")
        ));
        assert!(matches!(
            &duckdb.endpoint,
            EndpointInfo::File {
                backs_up_to_file: false,
                ..
            }
        ));
    }
}
