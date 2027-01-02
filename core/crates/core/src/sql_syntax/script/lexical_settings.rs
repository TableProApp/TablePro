use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::script::script_rules::{BackslashPolicy, rules_for};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LexicalSettings {
    pub backslash_escapes: bool,
}

impl LexicalSettings {
    pub fn default_for(grammar: SqlGrammar) -> Self {
        let backslash_escapes = match grammar {
            SqlGrammar::MySql | SqlGrammar::StarRocks | SqlGrammar::BigQuery | SqlGrammar::ClickHouse => true,
            SqlGrammar::PostgreSql
            | SqlGrammar::CockroachDb
            | SqlGrammar::KingbaseEs
            | SqlGrammar::Trino
            | SqlGrammar::Snowflake
            | SqlGrammar::CloudflareR2Sql
            | SqlGrammar::Sqlite
            | SqlGrammar::MsSql
            | SqlGrammar::Hana
            | SqlGrammar::DuckDb
            | SqlGrammar::Cql
            | SqlGrammar::Oracle
            | SqlGrammar::Redis
            | SqlGrammar::Mongo
            | SqlGrammar::Surreal
            | SqlGrammar::Cypher
            | SqlGrammar::Etcd
            | SqlGrammar::Elasticsearch
            | SqlGrammar::Influx
            | SqlGrammar::Typesense => false,
        };
        Self { backslash_escapes }
    }

    /// Whether a setting of the session decides what a backslash in a
    /// `'...'` is.
    pub(crate) fn decide_backslashes(grammar: SqlGrammar) -> bool {
        rules_for(grammar).is_some_and(|rules| rules.syntax.single_quote.backslash == BackslashPolicy::WhenEnabled)
    }
}
