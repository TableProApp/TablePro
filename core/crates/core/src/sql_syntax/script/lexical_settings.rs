use crate::sql_syntax::SqlGrammar;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LexicalSettings {
    pub backslash_escapes: bool,
}

impl LexicalSettings {
    pub fn default_for(grammar: SqlGrammar) -> Self {
        let backslash_escapes = match grammar {
            SqlGrammar::MySql | SqlGrammar::StarRocks | SqlGrammar::ClickHouse => true,
            SqlGrammar::PostgreSql
            | SqlGrammar::Sqlite
            | SqlGrammar::MsSql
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
}
