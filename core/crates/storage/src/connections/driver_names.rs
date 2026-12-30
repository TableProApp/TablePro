// A connection's `type` is the Mac's `DatabaseType` name; these are the names of the engines the core links, by the
// core's driver id, as the Linux app's usage data names them. Turso keeps an id of its own, so its records keep their
// type.
pub const DRIVER_TYPES: &[(&str, &str)] = &[
    ("bigquery", "BigQuery"),
    ("bigtable", "Bigtable"),
    ("cassandra", "Cassandra"),
    ("clickhouse", "ClickHouse"),
    ("cloudflarer2sql", "Cloudflare R2 SQL"),
    ("duckdb", "DuckDB"),
    ("firestore", "Firestore"),
    ("libsql", "libSQL"),
    ("mongodb", "MongoDB"),
    ("mssql", "SQL Server"),
    ("mysql", "MySQL"),
    ("oracle", "Oracle"),
    ("postgres", "PostgreSQL"),
    ("redis", "Redis"),
    ("snowflake", "Snowflake"),
    ("spanner", "Spanner"),
    ("sqlite", "SQLite"),
    ("trino", "Trino"),
    ("turso", "Turso"),
];

// The Mac's engines that open with another engine's driver here. A connection keeps the name beside its driver id
// (`DeviceOnly::recorded_type`), since passwords are sealed for it.
const SHARED_DRIVERS: &[(&str, &str)] = &[("cassandra", "ScyllaDB"), ("mysql", "MariaDB")];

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
