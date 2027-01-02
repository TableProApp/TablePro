use super::SqlGrammar;

// A statement the editor offers to write, with stops to fill in. `text` is in the snippet syntax every app reads
// (`keyword_snippet`): `${N:text}` a stop, `${N}` the text of stop N again, `${0}` where the caret ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinSnippet {
    pub trigger: &'static str,
    // The statement's shape, which is SQL and reads the same in every language.
    pub name: &'static str,
    pub text: &'static str,
}

impl BuiltinSnippet {
    const fn new(trigger: &'static str, name: &'static str, text: &'static str) -> Self {
        Self { trigger, name, text }
    }
}

const SELECT: BuiltinSnippet = BuiltinSnippet::new(
    "sel",
    "SELECT … FROM … WHERE",
    "SELECT ${1:*}\nFROM ${2:table_name}\nWHERE ${3:condition};${0}",
);
const INSERT: BuiltinSnippet = BuiltinSnippet::new(
    "ins",
    "INSERT INTO … VALUES",
    "INSERT INTO ${1:table_name} (${2:columns})\nVALUES (${3:values});${0}",
);
const UPDATE: BuiltinSnippet = BuiltinSnippet::new(
    "upd",
    "UPDATE … SET … WHERE",
    "UPDATE ${1:table_name}\nSET ${2:column} = ${3:value}\nWHERE ${4:condition};${0}",
);
const DELETE: BuiltinSnippet = BuiltinSnippet::new(
    "del",
    "DELETE FROM … WHERE",
    "DELETE FROM ${1:table_name}\nWHERE ${2:condition};${0}",
);
const JOIN: BuiltinSnippet = BuiltinSnippet::new(
    "selj",
    "SELECT … JOIN … ON",
    "SELECT ${1:*}\nFROM ${2:table_name} AS ${3:a}\nJOIN ${4:other_table} AS ${5:b} ON ${5}.${6:id} = ${3}.${7:id};${0}",
);
const CREATE_INDEX: BuiltinSnippet = BuiltinSnippet::new(
    "cidx",
    "CREATE INDEX",
    "CREATE INDEX ${1:index_name}\nON ${2:table_name} (${3:column});${0}",
);

const POSTGRESQL: [BuiltinSnippet; 7] = [
    SELECT,
    INSERT,
    UPDATE,
    DELETE,
    JOIN,
    BuiltinSnippet::new(
        "ctab",
        "CREATE TABLE",
        "CREATE TABLE ${1:table_name} (\n    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n    ${2:name} ${3:TEXT} NOT NULL${0}\n);",
    ),
    CREATE_INDEX,
];

const MYSQL: [BuiltinSnippet; 7] = [
    SELECT,
    INSERT,
    UPDATE,
    DELETE,
    JOIN,
    BuiltinSnippet::new(
        "ctab",
        "CREATE TABLE",
        "CREATE TABLE ${1:table_name} (\n    id BIGINT AUTO_INCREMENT PRIMARY KEY,\n    ${2:name} ${3:VARCHAR(255)} NOT NULL${0}\n);",
    ),
    CREATE_INDEX,
];

const SQLITE: [BuiltinSnippet; 7] = [
    SELECT,
    INSERT,
    UPDATE,
    DELETE,
    JOIN,
    // An INTEGER PRIMARY KEY is the rowid, which numbers itself.
    BuiltinSnippet::new(
        "ctab",
        "CREATE TABLE",
        "CREATE TABLE ${1:table_name} (\n    id INTEGER PRIMARY KEY,\n    ${2:name} ${3:TEXT} NOT NULL${0}\n);",
    ),
    CREATE_INDEX,
];

const MSSQL: [BuiltinSnippet; 7] = [
    SELECT,
    INSERT,
    UPDATE,
    DELETE,
    JOIN,
    BuiltinSnippet::new(
        "ctab",
        "CREATE TABLE",
        "CREATE TABLE ${1:table_name} (\n    id BIGINT IDENTITY(1, 1) PRIMARY KEY,\n    ${2:name} ${3:NVARCHAR(255)} NOT NULL${0}\n);",
    ),
    CREATE_INDEX,
];

// ClickHouse changes rows through a mutation, and a table needs an
// engine and a sort key; a skipping index needs its type.
const CLICKHOUSE: [BuiltinSnippet; 7] = [
    SELECT,
    INSERT,
    BuiltinSnippet::new(
        "upd",
        "ALTER TABLE … UPDATE … WHERE",
        "ALTER TABLE ${1:table_name}\nUPDATE ${2:column} = ${3:value}\nWHERE ${4:condition};${0}",
    ),
    DELETE,
    JOIN,
    BuiltinSnippet::new(
        "ctab",
        "CREATE TABLE",
        "CREATE TABLE ${1:table_name} (\n    id UInt64,\n    ${2:name} ${3:String}${0}\n)\nENGINE = MergeTree\nORDER BY id;",
    ),
    BuiltinSnippet::new(
        "cidx",
        "CREATE INDEX",
        "CREATE INDEX ${1:index_name}\nON ${2:table_name} (${3:column}) TYPE ${4:minmax};${0}",
    ),
];

// DuckDB numbers a key only from a sequence, which is a statement of its
// own, so the key is a UUID it makes.
const DUCKDB: [BuiltinSnippet; 7] = [
    SELECT,
    INSERT,
    UPDATE,
    DELETE,
    JOIN,
    BuiltinSnippet::new(
        "ctab",
        "CREATE TABLE",
        "CREATE TABLE ${1:table_name} (\n    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),\n    ${2:name} ${3:VARCHAR} NOT NULL${0}\n);",
    ),
    CREATE_INDEX,
];

// CQL has no join, and nothing numbers a key, so a row's key is its own
// uuid.
const CQL: [BuiltinSnippet; 6] = [
    SELECT,
    INSERT,
    UPDATE,
    DELETE,
    BuiltinSnippet::new(
        "ctab",
        "CREATE TABLE",
        "CREATE TABLE ${1:table_name} (\n    id uuid PRIMARY KEY,\n    ${2:name} ${3:text}${0}\n);",
    ),
    CREATE_INDEX,
];

// Oracle takes no AS before a table's alias.
const ORACLE: [BuiltinSnippet; 7] = [
    SELECT,
    INSERT,
    UPDATE,
    DELETE,
    BuiltinSnippet::new(
        "selj",
        "SELECT … JOIN … ON",
        "SELECT ${1:*}\nFROM ${2:table_name} ${3:a}\nJOIN ${4:other_table} ${5:b} ON ${5}.${6:id} = ${3}.${7:id};${0}",
    ),
    BuiltinSnippet::new(
        "ctab",
        "CREATE TABLE",
        "CREATE TABLE ${1:table_name} (\n    id NUMBER GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n    ${2:name} ${3:VARCHAR2(255)} NOT NULL${0}\n);",
    ),
    CREATE_INDEX,
];

// The statements the editor offers on an engine of `grammar`. Redis and MongoDB are not SQL and have none.
pub fn builtin_snippets(grammar: SqlGrammar) -> &'static [BuiltinSnippet] {
    match grammar {
        SqlGrammar::PostgreSql
        | SqlGrammar::CockroachDb
        | SqlGrammar::KingbaseEs
        | SqlGrammar::Trino
        | SqlGrammar::Snowflake
        | SqlGrammar::CloudflareR2Sql => &POSTGRESQL,
        SqlGrammar::MySql | SqlGrammar::StarRocks | SqlGrammar::BigQuery => &MYSQL,
        SqlGrammar::Sqlite => &SQLITE,
        SqlGrammar::MsSql | SqlGrammar::Hana => &MSSQL,
        SqlGrammar::ClickHouse => &CLICKHOUSE,
        SqlGrammar::DuckDb => &DUCKDB,
        SqlGrammar::Cql => &CQL,
        SqlGrammar::Oracle => &ORACLE,
        SqlGrammar::Redis
        | SqlGrammar::Mongo
        | SqlGrammar::Surreal
        | SqlGrammar::Cypher
        | SqlGrammar::Etcd
        | SqlGrammar::Elasticsearch
        | SqlGrammar::Influx
        | SqlGrammar::Typesense => &[],
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::sql_syntax::keyword_snippet;

    #[test]
    fn every_sql_engine_offers_the_same_triggers_once_and_cql_no_join() {
        for grammar in SqlGrammar::SQL {
            let triggers: Vec<&str> = builtin_snippets(grammar)
                .iter()
                .map(|snippet| snippet.trigger)
                .collect();
            let unique: HashSet<&str> = triggers.iter().copied().collect();
            let expected: &[&str] = match grammar {
                SqlGrammar::Cql => &["sel", "ins", "upd", "del", "ctab", "cidx"],
                _ => &["sel", "ins", "upd", "del", "selj", "ctab", "cidx"],
            };

            assert_eq!(triggers, expected, "{grammar:?}");
            assert_eq!(unique.len(), triggers.len(), "{grammar:?} repeats a trigger");
        }
    }

    #[test]
    fn redis_has_no_sql_snippets() {
        assert!(builtin_snippets(SqlGrammar::Redis).is_empty());
        assert!(builtin_snippets(SqlGrammar::Mongo).is_empty());
    }

    #[test]
    fn insert_stops_on_the_table_the_columns_and_the_values() {
        for grammar in SqlGrammar::SQL {
            let insert = builtin_snippets(grammar)
                .iter()
                .find(|snippet| snippet.trigger == "ins")
                .expect("an INSERT");

            assert_eq!(
                insert.text, "INSERT INTO ${1:table_name} (${2:columns})\nVALUES (${3:values});${0}",
                "{grammar:?}"
            );
        }
    }

    #[test]
    fn every_built_in_reads_as_stops_numbered_from_one_without_a_gap_and_ends_at_its_final_stop() {
        for grammar in SqlGrammar::SQL {
            for snippet in builtin_snippets(grammar) {
                let parsed = keyword_snippet::parse(snippet.text)
                    .unwrap_or_else(|| panic!("{grammar:?} {} has no stops", snippet.trigger));
                let numbers: Vec<u32> = parsed.fields.iter().map(|field| field.number).collect();
                let expected: Vec<u32> = (1..=u32::try_from(numbers.len()).expect("a few stops")).collect();

                assert_eq!(numbers, expected, "{grammar:?} {}", snippet.trigger);
                assert!(parsed.final_range.is_some(), "{grammar:?} {}", snippet.trigger);
                assert!(!parsed.text.contains("${"), "{grammar:?} {}", snippet.text);
            }
        }
    }

    #[test]
    fn the_join_repeats_its_aliases_after_on() {
        let join = builtin_snippets(SqlGrammar::PostgreSql)
            .iter()
            .find(|snippet| snippet.trigger == "selj")
            .expect("a JOIN");
        let parsed = keyword_snippet::parse(join.text).expect("stops");

        assert_eq!(
            parsed.text,
            "SELECT *\nFROM table_name AS a\nJOIN other_table AS b ON b.id = a.id;"
        );
        let copies: Vec<usize> = parsed.fields.iter().map(|field| field.ranges.len()).collect();
        assert_eq!(copies, [1, 1, 2, 1, 2, 1, 1]);
    }
}
