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
    /// MySQL wire, but reads comments its own way (see rules_for). Listed
    /// last so the FFI grammar codes, which go by declaration order, stay put.
    StarRocks,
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
            Self::MySql | Self::StarRocks => Some(&MYSQL),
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

    /// The grammar whose rules a site should use when it cares only about
    /// how the text lexes and formats, not how comments read: StarRocks is
    /// MySQL everywhere but rules_for. Fold with this so a match keeps one
    /// arm instead of two.
    pub const fn lexes_like(self) -> SqlGrammar {
        match self {
            Self::StarRocks => Self::MySql,
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SqlGrammar;

    #[test]
    fn starrocks_lexes_like_mysql_and_is_sql() {
        assert_eq!(SqlGrammar::StarRocks.lexes_like(), SqlGrammar::MySql);
        assert_eq!(SqlGrammar::Oracle.lexes_like(), SqlGrammar::Oracle);
        assert!(SqlGrammar::StarRocks.is_sql());
    }
}
