use crate::sql_syntax::SqlGrammar;

// Kept apart from `keywords`: highlighting and alias detection read that list, and a type is not a clause word.
const POSTGRESQL: &[&str] = &[
    "BIGINT",
    "BIGSERIAL",
    "BIT",
    "BOOL",
    "BOOLEAN",
    "BYTEA",
    "CHAR",
    "CIDR",
    "DATE",
    "DECIMAL",
    "FLOAT",
    "INET",
    "INT",
    "INTEGER",
    "INTERVAL",
    "JSON",
    "JSONB",
    "MACADDR",
    "MONEY",
    "NUMERIC",
    "REAL",
    "SERIAL",
    "SMALLINT",
    "SMALLSERIAL",
    "TEXT",
    "TIME",
    "TIMESTAMP",
    "TIMESTAMPTZ",
    "UUID",
    "VARCHAR",
    "XML",
];

const MYSQL: &[&str] = &[
    "BIGINT",
    "BINARY",
    "BIT",
    "BLOB",
    "BOOL",
    "BOOLEAN",
    "CHAR",
    "DATE",
    "DATETIME",
    "DECIMAL",
    "DOUBLE",
    "ENUM",
    "FLOAT",
    "INT",
    "INTEGER",
    "JSON",
    "LONGBLOB",
    "LONGTEXT",
    "MEDIUMBLOB",
    "MEDIUMINT",
    "MEDIUMTEXT",
    "NUMERIC",
    "REAL",
    "SET",
    "SMALLINT",
    "TEXT",
    "TIME",
    "TIMESTAMP",
    "TINYBLOB",
    "TINYINT",
    "TINYTEXT",
    "VARBINARY",
    "VARCHAR",
    "YEAR",
];

const SQLITE: &[&str] = &[
    "BLOB", "BOOLEAN", "DATE", "DATETIME", "DECIMAL", "DOUBLE", "FLOAT", "INT", "INTEGER", "NUMERIC", "REAL", "TEXT",
    "VARCHAR",
];

const MSSQL: &[&str] = &[
    "BIGINT",
    "BINARY",
    "BIT",
    "CHAR",
    "DATE",
    "DATETIME",
    "DATETIME2",
    "DATETIMEOFFSET",
    "DECIMAL",
    "FLOAT",
    "IMAGE",
    "INT",
    "MONEY",
    "NCHAR",
    "NTEXT",
    "NUMERIC",
    "NVARCHAR",
    "REAL",
    "SMALLDATETIME",
    "SMALLINT",
    "SMALLMONEY",
    "TEXT",
    "TIME",
    "TINYINT",
    "UNIQUEIDENTIFIER",
    "VARBINARY",
    "VARCHAR",
    "XML",
];

// ClickHouse native type families are case-sensitive (`String`, `UInt64`, `IPv4`), so this list keeps the engine's
// canonical spelling instead of upper case.
const CLICKHOUSE: &[&str] = &[
    "Array",
    "Bool",
    "Boolean",
    "Date",
    "Date32",
    "DateTime",
    "DateTime64",
    "Decimal",
    "FixedString",
    "Float32",
    "Float64",
    "Int8",
    "Int16",
    "Int32",
    "Int64",
    "Int128",
    "Int256",
    "IPv4",
    "IPv6",
    "JSON",
    "Map",
    "String",
    "UInt8",
    "UInt16",
    "UInt32",
    "UInt64",
    "UInt128",
    "UInt256",
    "UUID",
];

const DUCKDB: &[&str] = &[
    "BIGINT",
    "BLOB",
    "BOOL",
    "BOOLEAN",
    "DATE",
    "DECIMAL",
    "DOUBLE",
    "FLOAT",
    "HUGEINT",
    "INT",
    "INTEGER",
    "INTERVAL",
    "JSON",
    "REAL",
    "SMALLINT",
    "TEXT",
    "TIME",
    "TIMESTAMP",
    "TIMESTAMPTZ",
    "TINYINT",
    "UBIGINT",
    "UINTEGER",
    "USMALLINT",
    "UTINYINT",
    "UUID",
    "VARCHAR",
];

const CQL: &[&str] = &[
    "ASCII",
    "BIGINT",
    "BLOB",
    "BOOLEAN",
    "COUNTER",
    "DATE",
    "DECIMAL",
    "DOUBLE",
    "DURATION",
    "FLOAT",
    "INET",
    "INT",
    "LIST",
    "MAP",
    "SET",
    "SMALLINT",
    "TEXT",
    "TIME",
    "TIMESTAMP",
    "TIMEUUID",
    "TINYINT",
    "TUPLE",
    "UUID",
    "VARCHAR",
    "VARINT",
];

impl SqlGrammar {
    /// The data types a column definition completes. Upper case except where the engine requires exact casing
    /// (see `data_types_keep_case`). One token each: a length or precision stays for the writer to fill in. Redis and
    /// MongoDB have none.
    pub fn data_types(self) -> impl Iterator<Item = &'static str> {
        let types: &[&str] = match self {
            Self::PostgreSql => POSTGRESQL,
            Self::MySql => MYSQL,
            Self::Sqlite => SQLITE,
            Self::MsSql => MSSQL,
            Self::ClickHouse => CLICKHOUSE,
            Self::DuckDb => DUCKDB,
            Self::Cql => CQL,
            Self::Redis | Self::Mongo => &[],
        };
        types.iter().copied()
    }

    /// Whether completion must keep the exact case returned by `data_types` instead of lowercasing for lowercase input.
    pub fn data_types_keep_case(self) -> bool {
        matches!(self, Self::ClickHouse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_grammar_lists_its_types_once_with_expected_casing() {
        for grammar in SqlGrammar::SQL {
            let mut seen = std::collections::HashSet::new();
            let mut count = 0;
            for data_type in grammar.data_types() {
                if !grammar.data_types_keep_case() {
                    assert_eq!(data_type, data_type.to_ascii_uppercase(), "{grammar:?} {data_type}");
                }
                assert!(
                    seen.insert(data_type.to_ascii_uppercase()),
                    "{data_type} twice for {grammar:?}"
                );
                count += 1;
            }
            assert!(count > 0, "{grammar:?} has no types");
        }
        assert_eq!(SqlGrammar::Redis.data_types().count(), 0);
        assert_eq!(SqlGrammar::Mongo.data_types().count(), 0);
    }

    #[test]
    fn clickhouse_keeps_case_sensitive_native_spellings() {
        let types: Vec<&str> = SqlGrammar::ClickHouse.data_types().collect();
        assert!(SqlGrammar::ClickHouse.data_types_keep_case());
        for expected in [
            "String",
            "UInt64",
            "Int32",
            "Float64",
            "DateTime64",
            "FixedString",
            "IPv4",
        ] {
            assert!(types.contains(&expected), "missing {expected}");
        }
    }

    #[test]
    fn postgresql_offers_text_and_varchar_without_calling_them_keywords() {
        assert!(SqlGrammar::PostgreSql.data_types().any(|data_type| data_type == "TEXT"));
        assert!(
            SqlGrammar::PostgreSql
                .data_types()
                .any(|data_type| data_type == "VARCHAR")
        );
        assert!(!SqlGrammar::PostgreSql.keywords().any(|keyword| keyword == "TEXT"));
        assert!(!SqlGrammar::PostgreSql.keywords().any(|keyword| keyword == "VARCHAR"));
    }
}
