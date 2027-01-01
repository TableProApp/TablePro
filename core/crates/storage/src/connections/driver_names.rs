// A connection's `type` is the Mac's `DatabaseType` name; these are the names of the engines the core links, by the
// core's driver id, as the Linux app's usage data names them. Turso keeps an id of its own, so its records keep their
// type.
pub const DRIVER_TYPES: &[(&str, &str)] = &[
    ("bigquery", "BigQuery"),
    ("bigtable", "Bigtable"),
    ("cassandra", "Cassandra"),
    ("clickhouse", "ClickHouse"),
    ("cloudflared1", "Cloudflare D1"),
    ("cloudflarer2sql", "Cloudflare R2 SQL"),
    ("duckdb", "DuckDB"),
    ("elasticsearch", "Elasticsearch"),
    ("etcd", "etcd"),
    ("firestore", "Firestore"),
    ("influxdb", "InfluxDB"),
    ("kafka", "Kafka"),
    ("kingbasees", "KingbaseES"),
    ("libsql", "libSQL"),
    ("memcached", "Memcached"),
    ("mongodb", "MongoDB"),
    ("mssql", "SQL Server"),
    ("mysql", "MySQL"),
    ("neo4j", "Neo4j"),
    ("oracle", "Oracle"),
    ("postgres", "PostgreSQL"),
    ("qdrant", "Qdrant"),
    ("redis", "Redis"),
    ("snowflake", "Snowflake"),
    ("spanner", "Spanner"),
    ("sqlite", "SQLite"),
    ("starrocks", "StarRocks"),
    ("surrealdb", "SurrealDB"),
    ("trino", "Trino"),
    ("turso", "Turso"),
    ("typesense", "Typesense"),
    ("weaviate", "Weaviate"),
];

// The Mac's engines that open with another engine's driver here. A connection keeps the name beside its driver id
// (`DeviceOnly::recorded_type`), since passwords are sealed for it.
const SHARED_DRIVERS: &[(&str, &str)] = &[("cassandra", "ScyllaDB"), ("mysql", "MariaDB")];

/// How a store names its connections' engines: by the core's driver ids, or as the Mac names them, in the Apple apps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EngineNames {
    #[default]
    Core,
    Mac,
}

// The wire's name for a core driver id; another id goes as it is.
pub fn wire_type(driver: &str) -> &str {
    DRIVER_TYPES
        .iter()
        .find(|(id, _)| *id == driver)
        .map_or(driver, |(_, name)| name)
}

// The core driver id for a wire name; a name no linked engine has stays as it is.
pub fn core_driver(name: &str) -> &str {
    DRIVER_TYPES
        .iter()
        .chain(SHARED_DRIVERS)
        .find(|(_, known)| *known == name)
        .map_or(name, |(id, _)| id)
}
