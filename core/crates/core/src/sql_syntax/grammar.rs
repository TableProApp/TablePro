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
    // Each of these borrows the grammar `lexes_like` names and reads comments or quotes its own way. A new one goes last,
    // so the FFI's grammar codes stay put.
    StarRocks,
    CockroachDb,
    KingbaseEs,
    Trino,
    Snowflake,
    BigQuery,
    Hana,
    /// Cloudflare's R2 SQL, now Basin SQL.
    CloudflareR2Sql,
}

impl SqlGrammar {
    /// The grammars that are SQL.
    pub const SQL: [SqlGrammar; 16] = [
        SqlGrammar::PostgreSql,
        SqlGrammar::MySql,
        SqlGrammar::Sqlite,
        SqlGrammar::MsSql,
        SqlGrammar::ClickHouse,
        SqlGrammar::DuckDb,
        SqlGrammar::Cql,
        SqlGrammar::Oracle,
        SqlGrammar::StarRocks,
        SqlGrammar::CockroachDb,
        SqlGrammar::KingbaseEs,
        SqlGrammar::Trino,
        SqlGrammar::Snowflake,
        SqlGrammar::BigQuery,
        SqlGrammar::Hana,
        SqlGrammar::CloudflareR2Sql,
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
            Self::PostgreSql
            | Self::CockroachDb
            | Self::KingbaseEs
            | Self::Trino
            | Self::Snowflake
            | Self::CloudflareR2Sql => Some(&POSTGRES),
            Self::MySql | Self::StarRocks | Self::BigQuery => Some(&MYSQL),
            Self::Sqlite => Some(&SQLITE),
            Self::MsSql | Self::Hana => Some(&MSSQL),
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

    /// The grammar whose words, names and statements this one shares. A
    /// site that compares grammars folds with this; only `rules_for` tells
    /// the two apart, by how they read comments and quotes.
    pub const fn lexes_like(self) -> SqlGrammar {
        match self {
            Self::CockroachDb | Self::KingbaseEs | Self::Trino | Self::Snowflake | Self::CloudflareR2Sql => {
                Self::PostgreSql
            }
            Self::StarRocks | Self::BigQuery => Self::MySql,
            Self::Hana => Self::MsSql,
            other => other,
        }
    }

    // What the engine makes of a name written without quotes, from its reference for Snowflake and SAP HANA.
    pub(crate) const fn folds_to_upper_case(self) -> bool {
        matches!(self, Self::Oracle | Self::Snowflake | Self::Hana)
    }
}

#[cfg(test)]
mod tests {
    use super::SqlGrammar;

    #[test]
    fn a_borrowed_grammar_names_its_family_and_is_sql() {
        assert_eq!(SqlGrammar::StarRocks.lexes_like(), SqlGrammar::MySql);
        assert_eq!(SqlGrammar::BigQuery.lexes_like(), SqlGrammar::MySql);
        assert_eq!(SqlGrammar::CockroachDb.lexes_like(), SqlGrammar::PostgreSql);
        assert_eq!(SqlGrammar::CloudflareR2Sql.lexes_like(), SqlGrammar::PostgreSql);
        assert_eq!(SqlGrammar::Hana.lexes_like(), SqlGrammar::MsSql);
        assert_eq!(SqlGrammar::Oracle.lexes_like(), SqlGrammar::Oracle);
        assert!(SqlGrammar::StarRocks.is_sql());
    }
}
