use testcontainers::GenericImage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixtureImage {
    pub name: &'static str,
    pub tag: &'static str,
}

impl FixtureImage {
    pub const POSTGRES: Self = Self {
        name: "postgres",
        tag: "17-alpine",
    };
    pub const POSTGRES_10: Self = Self {
        name: "postgres",
        tag: "10-alpine",
    };
    pub const POSTGRES_11: Self = Self {
        name: "postgres",
        tag: "11-alpine",
    };
    pub const POSTGRES_12: Self = Self {
        name: "postgres",
        tag: "12-alpine",
    };
    pub const POSTGRES_13: Self = Self {
        name: "postgres",
        tag: "13-alpine",
    };
    pub const POSTGRES_14: Self = Self {
        name: "postgres",
        tag: "14-alpine",
    };
    pub const POSTGRES_15: Self = Self {
        name: "postgres",
        tag: "15-alpine",
    };
    pub const POSTGRES_18: Self = Self {
        name: "postgres",
        tag: "18-alpine",
    };
    pub const COCKROACH: Self = Self {
        name: "cockroachdb/cockroach",
        tag: "latest-v26.4",
    };
    pub const COCKROACH_25_4: Self = Self {
        name: "cockroachdb/cockroach",
        tag: "latest-v25.4",
    };
    pub const MYSQL: Self = Self {
        name: "mysql",
        tag: "8.4",
    };
    pub const MYSQL_8_0: Self = Self {
        name: "mysql",
        tag: "8.0",
    };
    pub const MYSQL_9_7: Self = Self {
        name: "mysql",
        tag: "9.7",
    };
    pub const MARIADB: Self = Self {
        name: "mariadb",
        tag: "11.4",
    };
    pub const MARIADB_10_11: Self = Self {
        name: "mariadb",
        tag: "10.11",
    };
    pub const MARIADB_12_3: Self = Self {
        name: "mariadb",
        tag: "12.3",
    };
    pub const MSSQL: Self = Self {
        name: "mcr.microsoft.com/mssql/server",
        tag: "2022-CU14-ubuntu-22.04",
    };
    pub const MSSQL_2017: Self = Self {
        name: "mcr.microsoft.com/mssql/server",
        tag: "2017-CU31-GDR19-ubuntu-18.04",
    };
    pub const MSSQL_2019: Self = Self {
        name: "mcr.microsoft.com/mssql/server",
        tag: "2019-CU32-GDR12-ubuntu-20.04",
    };
    pub const MSSQL_2025: Self = Self {
        name: "mcr.microsoft.com/mssql/server",
        tag: "2025-CU9-GDR1-ubuntu-22.04",
    };
    pub const ORACLE: Self = Self {
        name: "gvenzl/oracle-free",
        tag: "23-slim-faststart",
    };
    pub const ORACLE_21: Self = Self {
        name: "gvenzl/oracle-xe",
        tag: "21-slim-faststart",
    };
    pub const ORACLE_18: Self = Self {
        name: "gvenzl/oracle-xe",
        tag: "18-slim-faststart",
    };
    pub const ORACLE_11: Self = Self {
        name: "gvenzl/oracle-xe",
        tag: "11-slim-faststart",
    };
    pub const CLICKHOUSE: Self = Self {
        name: "clickhouse/clickhouse-server",
        tag: "26.8",
    };
    pub const CLICKHOUSE_26_3: Self = Self {
        name: "clickhouse/clickhouse-server",
        tag: "26.3",
    };
    pub const CASSANDRA: Self = Self {
        name: "cassandra",
        tag: "5.0",
    };
    pub const CASSANDRA_4_0: Self = Self {
        name: "cassandra",
        tag: "4.0",
    };
    pub const SCYLLA: Self = Self {
        name: "scylladb/scylla",
        tag: "2026.1",
    };
    pub const SCYLLA_2025_1: Self = Self {
        name: "scylladb/scylla",
        tag: "2025.1",
    };
    pub const REDIS: Self = Self {
        name: "redis",
        tag: "8.10-alpine",
    };
    pub const REDIS_7_4: Self = Self {
        name: "redis",
        tag: "7.4-alpine",
    };
    pub const MONGO: Self = Self {
        name: "mongo",
        tag: "8.0",
    };
    pub const MONGO_7_0: Self = Self {
        name: "mongo",
        tag: "7.0",
    };
    pub const LIBSQL: Self = Self {
        name: "ghcr.io/tursodatabase/libsql-server",
        tag: "v0.24.33",
    };
    pub const PGBOUNCER: Self = Self {
        name: "edoburu/pgbouncer",
        tag: "v1.25.2-p0",
    };
    pub const OPENSSH: Self = Self {
        name: "linuxserver/openssh-server",
        tag: "version-10.3_p1-r1",
    };
    pub const OPENSSH_9_9: Self = Self {
        name: "linuxserver/openssh-server",
        tag: "version-9.9_p2-r0",
    };

    pub const ETCD: Self = Self {
        name: "quay.io/coreos/etcd",
        tag: "v3.6.18",
    };
    pub const ETCD_3_5: Self = Self {
        name: "quay.io/coreos/etcd",
        tag: "v3.5.37",
    };
    pub const KAFKA: Self = Self {
        name: "apache/kafka",
        tag: "4.0.0",
    };
    pub const KAFKA_3_9: Self = Self {
        name: "apache/kafka",
        tag: "3.9.0",
    };
    pub const INFLUXDB: Self = Self {
        name: "influxdb",
        tag: "2.7",
    };
    pub const INFLUXDB_2_6: Self = Self {
        name: "influxdb",
        tag: "2.6",
    };
    pub const TRINO: Self = Self {
        name: "trinodb/trino",
        tag: "476",
    };
    pub const SURREALDB: Self = Self {
        name: "surrealdb/surrealdb",
        tag: "v2.7.0",
    };
    pub const SURREALDB_2_0: Self = Self {
        name: "surrealdb/surrealdb",
        tag: "v2.0.5",
    };
    pub const QDRANT: Self = Self {
        name: "qdrant/qdrant",
        tag: "v1.12.4",
    };
    pub const QDRANT_1_11: Self = Self {
        name: "qdrant/qdrant",
        tag: "v1.11.5",
    };
    pub const MEMCACHED: Self = Self {
        name: "memcached",
        tag: "1.6.38-alpine",
    };

    pub fn generic(self) -> GenericImage {
        GenericImage::new(self.name, self.tag)
    }
}
