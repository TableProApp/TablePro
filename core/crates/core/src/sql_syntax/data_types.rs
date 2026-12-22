use crate::ColumnInfo;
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

// ClickHouse reads its type names by case, so these keep the engine's spelling.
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

// PostgreSQL's serial types make a sequence, so they name a new column's type and never a changed one's.
const POSTGRESQL_NEW_COLUMN_ONLY: &[&str] = &["BIGSERIAL", "SERIAL", "SMALLSERIAL"];

const SQLITE_STRICT: &[&str] = &["ANY", "BLOB", "INT", "INTEGER", "REAL", "TEXT"];

// Where a column's type goes, and what the statement around it lets the type be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnSlot {
    pub new_column: bool,
    // A SQLite STRICT table's column.
    pub strict: bool,
    // A SAP HANA row table's column, which can hold no spatial type.
    pub row_store: bool,
}

impl ColumnSlot {
    pub const NEW: Self = Self {
        new_column: true,
        strict: false,
        row_store: false,
    };

    pub const CHANGED: Self = Self {
        new_column: false,
        ..Self::NEW
    };

    // A column added to a table the catalog describes: a SQLite STRICT table's columns keep their declared class, ANY
    // aside, so one of them marks the table STRICT.
    pub fn in_table<'a>(self, grammar: SqlGrammar, columns: impl IntoIterator<Item = &'a ColumnInfo>) -> Self {
        let strict =
            grammar.types_follow_table() && columns.into_iter().any(|column| !column.column_type.dynamic_storage);
        Self {
            strict: self.strict || strict,
            ..self
        }
    }

    // Of `types`, the grammar's or the dialect's own, those this column can take.
    pub fn types(self, grammar: SqlGrammar, types: &'static [&'static str]) -> impl Iterator<Item = &'static str> {
        let types = if self.strict { SQLITE_STRICT } else { types };
        types.iter().copied().filter(move |data_type| {
            (self.new_column || !grammar.names_only_a_new_column(data_type))
                && !(self.row_store && data_type.starts_with("ST_"))
        })
    }
}

impl SqlGrammar {
    // One token each; an engine with types of its own, as SAP HANA, gives them through `SqlDialect::data_types`.
    pub fn data_types(self) -> &'static [&'static str] {
        match self {
            Self::PostgreSql => POSTGRESQL,
            Self::MySql => MYSQL,
            Self::Sqlite => SQLITE,
            Self::MsSql => MSSQL,
            Self::ClickHouse => CLICKHOUSE,
            Self::DuckDb => DUCKDB,
            Self::Cql => CQL,
            Self::Redis | Self::Mongo => &[],
        }
    }

    // Whether the columns an existing table already has narrow the types a new one takes, as SQLite's STRICT does.
    pub fn types_follow_table(self) -> bool {
        self == Self::Sqlite
    }

    pub fn data_types_keep_case(self) -> bool {
        matches!(self, Self::ClickHouse)
    }

    pub fn names_only_a_new_column(self, data_type: &str) -> bool {
        self == Self::PostgreSql
            && POSTGRESQL_NEW_COLUMN_ONLY
                .iter()
                .any(|serial| serial.eq_ignore_ascii_case(data_type))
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
            for &data_type in grammar.data_types() {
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
        assert!(SqlGrammar::Redis.data_types().is_empty());
        assert!(SqlGrammar::Mongo.data_types().is_empty());
    }

    #[test]
    fn clickhouse_keeps_case_sensitive_native_spellings() {
        let types = SqlGrammar::ClickHouse.data_types();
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
        assert!(SqlGrammar::PostgreSql.data_types().contains(&"TEXT"));
        assert!(SqlGrammar::PostgreSql.data_types().contains(&"VARCHAR"));
        assert!(!SqlGrammar::PostgreSql.keywords().any(|keyword| keyword == "TEXT"));
        assert!(!SqlGrammar::PostgreSql.keywords().any(|keyword| keyword == "VARCHAR"));
    }

    #[test]
    fn a_strict_sqlite_column_takes_only_strict_types() {
        let strict = ColumnSlot {
            strict: true,
            ..ColumnSlot::NEW
        };

        let types: Vec<&str> = strict
            .types(SqlGrammar::Sqlite, SqlGrammar::Sqlite.data_types())
            .collect();

        assert_eq!(types, ["ANY", "BLOB", "INT", "INTEGER", "REAL", "TEXT"]);
    }

    fn sqlite_column(declared: &str, dynamic_storage: bool) -> ColumnInfo {
        use crate::column::{ColumnDefault, ColumnType};
        ColumnInfo {
            name: declared.to_ascii_lowercase(),
            column_type: ColumnType {
                dynamic_storage,
                ..ColumnType::untyped_text(declared)
            },
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    #[test]
    fn a_column_added_to_a_strict_sqlite_table_takes_only_strict_types() {
        let strict = [sqlite_column("ANY", true), sqlite_column("INTEGER", false)];
        let plain = [sqlite_column("INTEGER", true)];

        assert!(ColumnSlot::NEW.in_table(SqlGrammar::Sqlite, &strict).strict);
        assert!(!ColumnSlot::NEW.in_table(SqlGrammar::Sqlite, &plain).strict);
        assert!(!ColumnSlot::NEW.in_table(SqlGrammar::Sqlite, &[]).strict);
        assert!(
            !ColumnSlot::NEW.in_table(SqlGrammar::PostgreSql, &strict).strict,
            "only SQLite has STRICT tables"
        );
    }

    #[test]
    fn a_row_table_column_takes_no_spatial_type() {
        const HANA_LIKE: &[&str] = &["NVARCHAR", "ST_GEOMETRY", "ST_POINT"];
        let row = ColumnSlot {
            row_store: true,
            ..ColumnSlot::NEW
        };

        assert_eq!(
            row.types(SqlGrammar::MsSql, HANA_LIKE).collect::<Vec<_>>(),
            ["NVARCHAR"]
        );
        assert_eq!(ColumnSlot::NEW.types(SqlGrammar::MsSql, HANA_LIKE).count(), 3);
    }

    #[test]
    fn a_changed_postgresql_column_is_offered_no_serial_type() {
        let types: Vec<&str> = ColumnSlot::CHANGED
            .types(SqlGrammar::PostgreSql, SqlGrammar::PostgreSql.data_types())
            .collect();

        assert!(types.contains(&"INTEGER"));
        assert!(!types.contains(&"SERIAL"));
    }

    #[test]
    fn only_a_new_postgresql_column_takes_a_serial_type() {
        for serial in ["SERIAL", "bigserial", "SmallSerial"] {
            assert!(SqlGrammar::PostgreSql.names_only_a_new_column(serial), "{serial}");
            assert!(!SqlGrammar::MySql.names_only_a_new_column(serial), "{serial}");
        }
        assert!(!SqlGrammar::PostgreSql.names_only_a_new_column("INTEGER"));
    }
}
