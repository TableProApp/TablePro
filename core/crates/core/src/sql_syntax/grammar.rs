/// The language an engine's editor takes. The SQL variants are listed in
/// `SQL`; the rest each have their own rules, which live in a module of
/// `sql_syntax` named for the engine (`redis`, `mongo`, `surreal`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SqlGrammar {
    PostgreSql,
    MySql,
    Sqlite,
    MsSql,
    ClickHouse,
    DuckDb,
    /// Cassandra and ScyllaDB.
    Cql,
    Oracle,
    Redis,
    Mongo,
    /// SurrealDB's SurrealQL.
    Surreal,
    /// Neo4j's Cypher.
    Cypher,
    /// etcd's key-value commands.
    Etcd,
    /// Elasticsearch's Kibana-console requests.
    Elasticsearch,
    /// InfluxDB's InfluxQL.
    Influx,
    /// Typesense's REST-console requests.
    Typesense,
}

impl SqlGrammar {
    /// The grammars that are SQL.
    pub const SQL: [SqlGrammar; 8] = [
        SqlGrammar::PostgreSql,
        SqlGrammar::MySql,
        SqlGrammar::Sqlite,
        SqlGrammar::MsSql,
        SqlGrammar::ClickHouse,
        SqlGrammar::DuckDb,
        SqlGrammar::Cql,
        SqlGrammar::Oracle,
    ];
}

impl SqlGrammar {
    /// The sqlparser dialect this grammar parses with. Kept crate
    /// private: no public signature names a sqlparser type, so the
    /// parser stays replaceable.
    /// `None` for a language that is not SQL.
    pub(crate) fn parser_dialect(self) -> Option<&'static dyn sqlparser::dialect::Dialect> {
        use sqlparser::dialect::{
            ClickHouseDialect, DuckDbDialect, GenericDialect, MsSqlDialect, MySqlDialect, OracleDialect,
            PostgreSqlDialect, SQLiteDialect,
        };

        static POSTGRES: PostgreSqlDialect = PostgreSqlDialect {};
        static MYSQL: MySqlDialect = MySqlDialect {};
        static SQLITE: SQLiteDialect = SQLiteDialect {};
        static MSSQL: MsSqlDialect = MsSqlDialect {};
        static CLICKHOUSE: ClickHouseDialect = ClickHouseDialect {};
        static DUCKDB: DuckDbDialect = DuckDbDialect {};
        static ORACLE: OracleDialect = OracleDialect {};
        // sqlparser has no CQL dialect. CQL's expressions are a subset of
        // what the generic one reads, and its types are parsed by the
        // driver's own dialect.
        static GENERIC: GenericDialect = GenericDialect {};

        match self {
            Self::PostgreSql => Some(&POSTGRES),
            Self::MySql => Some(&MYSQL),
            Self::Sqlite => Some(&SQLITE),
            Self::MsSql => Some(&MSSQL),
            Self::ClickHouse => Some(&CLICKHOUSE),
            Self::DuckDb => Some(&DUCKDB),
            Self::Cql => Some(&GENERIC),
            Self::Oracle => Some(&ORACLE),
            Self::Redis
            | Self::Mongo
            | Self::Surreal
            | Self::Cypher
            | Self::Etcd
            | Self::Elasticsearch
            | Self::Influx
            | Self::Typesense => None,
        }
    }

    pub fn is_sql(self) -> bool {
        self.parser_dialect().is_some()
    }
}
