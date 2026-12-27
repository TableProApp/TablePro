use chrono::Datelike;
use tablepro_core::admin::ActivityDialect;
use tablepro_core::app_sql::AppScript;
use tablepro_core::column::{
    BoolStorage, ColumnInfo, ColumnKind, ColumnType, FloatWidth, IntegerWidth, ReadForm, SqlExpression, TemporalZone,
    TextLength,
};
use tablepro_core::ddl::DdlDialect;
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, InsertBatchLimits, InsertConflict, KeysetDirection, LikeCase, LikeForm,
    LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::dump::DumpDialect;
use tablepro_core::edit::{CellExpression, MomentKind};
use tablepro_core::filter::{FilterOp, operators_for};
use tablepro_core::meta::{EngineRowId, EngineRowIdPart, TableRef};
use tablepro_core::server_settings::ServerSettingsDialect;
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::statement::{BoundParam, ParamType};
use tablepro_core::value::{IntervalText, SqlInterval, Temporal, Value};

use crate::bfile;
use crate::catalog::column_type;
use crate::dump::OracleDump;
use crate::encode::oracle_year;
use crate::server::Server;
use crate::statement_role::StatementRole;

const MAX_LITERAL_BYTES: usize = 4_000;
// Two digits a byte.
const MAX_RAW_LITERAL_BYTES: usize = MAX_LITERAL_BYTES / 2;
// A comparison pads the shorter of two CHARs, and only when both are one.
const LONGEST_CHAR: &str = "CHAR(2000)";
const LONGEST_NCHAR: &str = "NCHAR(1000)";
const ZONED_FORMAT: &str = "SYYYY-MM-DD HH24:MI:SS.FFTZH:TZM";
const REGION_FORMAT: &str = "SYYYY-MM-DD HH24:MI:SS.FF TZR TZD";
// Characters whose longest form fits the 4,000 bytes DBMS_LOB.SUBSTR may return to SQL.
const SORTED_CHARACTERS: u32 = 1_000;

const FIRST_WITH_ROW_WINDOWS: u32 = 12;
const FIRST_WITH_BOOLEAN: u32 = 23;
const ROW_NUMBER: &str = "\"__tablepro_row\"";

const NULL_TESTS: &[FilterOp] = &[FilterOp::IsNull, FilterOp::IsNotNull];
// Oracle compares none of the large types with `=`.
const LARGE_TEXT: &[FilterOp] = &[
    FilterOp::Contains,
    FilterOp::StartsWith,
    FilterOp::EndsWith,
    FilterOp::Like,
    FilterOp::NotLike,
    FilterOp::Ilike,
    FilterOp::IsNull,
    FilterOp::IsNotNull,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OracleDialect {
    major_version: u32,
    longest_name: usize,
    // The limit is in bytes of the database's own characters, which take at least one each.
    names_are_utf8: bool,
}

// From 12.2 on, and before it.
const LONGEST_NAME: usize = 128;
const LONGEST_NAME_BEFORE: usize = 30;

impl OracleDialect {
    pub const fn new(major_version: u32) -> Self {
        Self {
            major_version,
            longest_name: if major_version >= 12 {
                LONGEST_NAME
            } else {
                LONGEST_NAME_BEFORE
            },
            names_are_utf8: false,
        }
    }

    pub(crate) fn of(server: &Server) -> Self {
        Self {
            longest_name: match server.info.at_least(12, 2, 0) {
                true => LONGEST_NAME,
                false => LONGEST_NAME_BEFORE,
            },
            names_are_utf8: server.is_utf8,
            ..Self::new(server.info.major)
        }
    }

    pub(crate) fn takes_name(&self, name: &str) -> bool {
        let bytes = match self.names_are_utf8 {
            true => name.len(),
            false => name.chars().count(),
        };
        bytes <= self.longest_name
    }

    pub(crate) fn major_version(&self) -> u32 {
        self.major_version
    }
}

// The server refuses a name that holds a double quote (ORA-25716). Doubled, it cannot end the name either.
pub(crate) fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(crate) fn string_literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

impl SqlDialect for OracleDialect {
    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Oracle
    }

    fn quote_identifier(&self, name: &str) -> String {
        quote(name)
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let marker = format!(":{}", ordinal + 1);
        let (sql, param_type, value) = match target {
            BindTarget::Pattern => (marker, ParamType::Text, value),
            BindTarget::EngineRowId(EngineRowIdPart::OracleRowid) => {
                (format!("CHARTOROWID({marker})"), ParamType::Text, value)
            }
            BindTarget::EngineRowId(EngineRowIdPart::OracleRowScn) => (
                marker,
                match value {
                    Value::Decimal(_) => ParamType::Decimal,
                    _ => ParamType::Int64,
                },
                value,
            ),
            BindTarget::EngineRowId(_) => {
                return Err(BindError::Unrepresentable {
                    expected: "an Oracle row address",
                    found: "another engine's row address",
                });
            }
            BindTarget::Column(column) if is_bfile(&column.column_type) => {
                let call = bfile_sql(&value).ok_or(BindError::Unrepresentable {
                    expected: BFILE_SHAPE,
                    found: value.variant_name(),
                })?;
                return Ok(Placeholder::inline(call));
            }
            BindTarget::Column(column) if matches!(&value, Value::Text(text) if needs_national_codes(text, &column.column_type)) =>
            {
                let literal = self
                    .literal(&value, &column.column_type)
                    .map_err(|_| BindError::Unrepresentable {
                        expected: "text",
                        found: value.variant_name(),
                    })?;
                return Ok(Placeholder::inline(literal));
            }
            BindTarget::Column(column) => column_marker(marker, value, column)?,
        };
        Ok(Placeholder::bound(sql, BoundParam::new(value, param_type)?))
    }

    // A bind in a structure change is ORA-01027.
    fn takes_parameters(&self, sql: &str) -> bool {
        !matches!(StatementRole::of(sql), StatementRole::Definition | StatementRole::Other)
    }

    fn has_boolean_type(&self) -> bool {
        self.major_version >= FIRST_WITH_BOOLEAN
    }

    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError> {
        let unrepresentable = || LiteralError::Unrepresentable {
            found: value.variant_name(),
        };
        Ok(match value {
            Value::Null => "NULL".to_owned(),
            value if is_bfile(column) => bfile_sql(value).ok_or_else(unrepresentable)?,
            Value::Bool(flag) => if *flag { "TRUE" } else { "FALSE" }.to_owned(),
            Value::Int32(integer) => integer.to_string(),
            Value::Int(integer) => integer.to_string(),
            Value::UInt(integer) => integer.to_string(),
            Value::WideInt(integer) => integer.to_string(),
            Value::Decimal(decimal) if decimal.is_finite() => decimal.to_string(),
            Value::Float32(real) => binary_float(f64::from(*real), &format!("{real:e}"), 'f', "BINARY_FLOAT"),
            Value::Float64(real) => binary_float(*real, &format!("{real:e}"), 'd', "BINARY_DOUBLE"),
            Value::Text(text) if matches!(column.kind, ColumnKind::Timestamp { .. }) => {
                zoned(&string_literal(text), text)
            }
            Value::Text(_) if is_reference(column) => return Err(unrepresentable()),
            Value::Text(text) => text_literal(text, column),
            Value::Json(json) => text_literal(json.as_str(), column),
            Value::Bytes(bytes) if bytes.len() <= MAX_RAW_LITERAL_BYTES => {
                format!("HEXTORAW('{}')", tablepro_core::hex::encode_lower(bytes))
            }
            Value::Date(Temporal::Finite(date)) => format!("DATE '{}'", day(*date)),
            Value::Timestamp(Temporal::Finite(stamp)) => match column.kind.fractional_digits() {
                Some(0) => format!(
                    "TO_DATE('{} {}', 'SYYYY-MM-DD HH24:MI:SS')",
                    day(*stamp),
                    stamp.format("%H:%M:%S")
                ),
                _ => format!("TIMESTAMP '{} {}'", day(*stamp), stamp.format("%H:%M:%S%.f")),
            },
            Value::TimestampTz(Temporal::Finite(stamp)) => {
                let stamp = stamp.to_datetime();
                format!("TIMESTAMP '{} {}'", day(stamp), stamp.format("%H:%M:%S%.f %:z"))
            }
            Value::Interval(interval) if is_zero_in_months(interval, column) => {
                "INTERVAL '0-0' YEAR TO MONTH".to_owned()
            }
            Value::Interval(interval) => interval_literal(interval).ok_or_else(unrepresentable)?,
            Value::Other(other) if let ColumnKind::Interval(kind) = column.kind => {
                interval_text(kind, &string_literal(&other.text))
            }
            Value::Undecodable(undecodable) => {
                return Err(LiteralError::Undecodable {
                    reason: format!("{:?}", undecodable.reason),
                });
            }
            _ => return Err(unrepresentable()),
        })
    }

    fn escape_like_text(&self, text: &str) -> String {
        let mut escaped = String::with_capacity(text.len());
        for character in text.chars() {
            if matches!(character, '!' | '%' | '_') {
                escaped.push('!');
            }
            escaped.push(character);
        }
        escaped
    }

    fn like_predicate(&self, column_sql: &str, pattern_sql: &str, form: LikeForm) -> String {
        let (left, right) = match form.case {
            LikeCase::Insensitive => (format!("LOWER({column_sql})"), format!("LOWER({pattern_sql})")),
            LikeCase::EngineDefault => (column_sql.to_owned(), pattern_sql.to_owned()),
        };
        let operator = if form.negated { "NOT LIKE" } else { "LIKE" };
        match form.escaped {
            true => format!("{left} {operator} {right} ESCAPE '!'"),
            false => format!("{left} {operator} {right}"),
        }
    }

    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
        let order = order_by
            .map(str::trim)
            .filter(|order| !order.is_empty())
            .map(|order| format!(" ORDER BY {order}"))
            .unwrap_or_default();
        format!("{order} OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY")
    }

    // 11.2 has no row window, and ROWNUM counts the rows before they are sorted.
    fn page_read(&self, read: &str, names: &[String], order_by: Option<&str>, limit: u64, offset: u64) -> String {
        if self.major_version >= FIRST_WITH_ROW_WINDOWS {
            return format!("{read}{}", self.row_window(order_by, limit, offset));
        }
        let sorted = order_by.map_or_else(|| read.to_owned(), |order| format!("{read} ORDER BY {order}"));
        let last = offset.saturating_add(limit);
        if offset == 0 {
            return format!("SELECT * FROM ({sorted}) WHERE ROWNUM <= {last}");
        }
        format!(
            "SELECT {} FROM (SELECT page.*, ROWNUM AS {ROW_NUMBER} FROM ({sorted}) page WHERE ROWNUM <= {last}) \
             WHERE {ROW_NUMBER} > {offset} ORDER BY {ROW_NUMBER}",
            names.join(", ")
        )
    }

    fn later_pages_need_names(&self) -> bool {
        self.major_version < FIRST_WITH_ROW_WINDOWS
    }

    fn page_by_row_address(
        &self,
        table_sql: &str,
        condition: Option<&str>,
        order_by: Option<&str>,
        limit: u64,
        offset: u64,
    ) -> Option<String> {
        let filter = condition
            .map(|condition| format!(" WHERE {condition}"))
            .unwrap_or_default();
        let sort = order_by.map(|order| format!(" ORDER BY {order}")).unwrap_or_default();
        let last = offset.saturating_add(limit);
        Some(format!(
            "SELECT source.* FROM {table_sql} source, (SELECT address, ROWNUM AS {ROW_NUMBER} FROM \
             (SELECT ROWID AS address FROM {table_sql}{filter}{sort}) WHERE ROWNUM <= {last}) page \
             WHERE source.ROWID = page.address AND page.{ROW_NUMBER} > {offset} ORDER BY page.{ROW_NUMBER}"
        ))
    }

    fn regex_predicate(&self, column_sql: &str, pattern_sql: &str, ignores_case: bool) -> Option<String> {
        let flags = if ignores_case { ", 'i'" } else { "" };
        Some(format!("REGEXP_LIKE({column_sql}, {pattern_sql}{flags})"))
    }

    fn one_row_matching(&self, predicate: String) -> String {
        format!("({predicate}) AND ROWNUM = 1")
    }

    fn app_script(&self, script: &AppScript) -> Option<String> {
        Some(match script {
            AppScript::NewView => {
                "CREATE OR REPLACE VIEW view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
                    .to_owned()
            }
            AppScript::ReplaceView(view) => {
                format!(
                    "CREATE OR REPLACE VIEW {} AS\nSELECT * FROM table_name;",
                    self.qualify(view)
                )
            }
            AppScript::NewTrigger(table) => format!(
                "CREATE OR REPLACE TRIGGER \"TRIGGER_NAME\"\nBEFORE INSERT ON {}\nFOR EACH ROW\nBEGIN\n    \
                 -- :NEW.column := ...;\n    NULL;\nEND;",
                self.qualify(table)
            ),
            AppScript::TablesOf { schema } => format!(
                "SELECT owner AS schema_name, table_name AS name, 'TABLE' AS kind, num_rows AS estimated_rows\n\
                 FROM sys.all_tables\nWHERE owner = {}\nORDER BY table_name",
                string_literal(schema)
            ),
        })
    }

    fn empty_text_is_null(&self) -> bool {
        true
    }

    // Oracle has no `(a, b) > (:1, :2)`, so it is written out: `a > :1 OR (a = :1 AND b > :2)`.
    fn row_value_after(&self, key_sql: &[String], markers: &[String], direction: KeysetDirection) -> String {
        let comparison = direction.comparison();
        let pairs: Vec<(&String, &String)> = key_sql.iter().zip(markers).collect();
        pairs
            .iter()
            .enumerate()
            .map(|(last, (key, marker))| {
                let mut terms: Vec<String> = pairs
                    .iter()
                    .take(last)
                    .map(|(earlier, marker)| format!("{earlier} = {marker}"))
                    .collect();
                terms.push(format!("{key} {comparison} {marker}"));
                match terms.len() {
                    1 => terms.concat(),
                    _ => format!("({})", terms.join(" AND ")),
                }
            })
            .collect::<Vec<_>>()
            .join(" OR ")
    }

    fn engine_row_id(&self, id: EngineRowId) -> Option<String> {
        let parts: Option<Vec<String>> = id
            .parts()
            .iter()
            .map(|part| {
                let column = self.engine_row_id_column(*part)?;
                Some(format!("{column} AS {}", quote(part.projection_alias())))
            })
            .collect();
        parts.map(|parts| parts.join(", "))
    }

    fn engine_row_id_column(&self, part: EngineRowIdPart) -> Option<String> {
        match part {
            EngineRowIdPart::OracleRowid => Some("ROWID".to_owned()),
            EngineRowIdPart::OracleRowScn => Some("ORA_ROWSCN".to_owned()),
            _ => None,
        }
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        Ok(column_type(&parse_type(SqlGrammar::Oracle, text, MAX_TYPE_LEN)?.text))
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        let parsed = parse_expression(SqlGrammar::Oracle, text, MAX_EXPRESSION_LEN)?;
        Ok(SqlExpression::from_catalog_text(parsed.text))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        SqlGrammar::Oracle.history_recording(sql)
    }

    fn filter_operators(&self, column: &ColumnInfo) -> &'static [FilterOp] {
        match (&column.column_type.kind, declared_name(column)) {
            (_, "LONG" | "LONG RAW" | "BLOB" | "BFILE") => NULL_TESTS,
            (ColumnKind::Json { .. } | ColumnKind::Xml, _) | (_, "CLOB" | "NCLOB") => LARGE_TEXT,
            (kind, _) => operators_for(kind),
        }
    }

    fn projection(&self, column: &ColumnInfo) -> String {
        let name = quote(&column.name);
        match (column.column_type.read_form, &column.column_type.kind) {
            (ReadForm::ServerText, ColumnKind::Xml) => format!("{} AS {name}", serialized_xml(&name)),
            (ReadForm::ServerText, ColumnKind::Json { .. }) => {
                format!("JSON_SERIALIZE({name} RETURNING CLOB EXTENDED) AS {name}")
            }
            (ReadForm::ServerText, _) => match declared_name(column) {
                "CLOB" => marked_when_empty(&name, &format!("TO_CLOB('{EMPTY_MARK}')")),
                "NCLOB" => marked_when_empty(&name, &format!("TO_NCLOB('{EMPTY_MARK}')")),
                "BLOB" => marked_when_empty(&name, &format!("TO_BLOB(HEXTORAW('{EMPTY_MARK}'))")),
                _ => name,
            },
            _ => name,
        }
    }

    fn sort_expression(&self, table: &TableRef, column: &ColumnInfo) -> String {
        let name = format!("{}.{}", quote(&table.name), quote(&column.name));
        let start = |text: &str| format!("DBMS_LOB.SUBSTR({text}, {SORTED_CHARACTERS}, 1)");
        match (&column.column_type.kind, declared_name(column)) {
            (ColumnKind::Xml, _) => start(&serialized_xml(&name)),
            (_, "CLOB" | "NCLOB") => start(&name),
            _ => name,
        }
    }

    fn text_operand(&self, column: &ColumnInfo) -> Option<String> {
        let name = quote(&column.name);
        match column.column_type.kind {
            ColumnKind::Xml => Some(serialized_xml(&name)),
            ColumnKind::Json { .. } => Some(format!("JSON_SERIALIZE({name} RETURNING CLOB)")),
            _ => None,
        }
    }

    fn compared_marker(&self, column: &ColumnInfo, marker: String) -> String {
        match column.column_type.kind {
            ColumnKind::Text {
                length: TextLength::Fixed(_),
            } => format!(
                "CAST({marker} AS {})",
                if is_national(&column.column_type) {
                    LONGEST_NCHAR
                } else {
                    LONGEST_CHAR
                }
            ),
            _ => marker,
        }
    }

    // Rows go one to a statement, which the write sends many of at once.
    fn insert_batch_limits(&self) -> InsertBatchLimits {
        InsertBatchLimits {
            rows: 1,
            ..InsertBatchLimits::DEFAULT
        }
    }

    fn insert_default_row(&self, _table_sql: &str) -> Option<String> {
        None
    }

    fn insert_defaults_into(&self, table_sql: &str, column_sql: &str) -> Option<String> {
        Some(format!("INSERT INTO {table_sql} ({column_sql}) VALUES (DEFAULT)"))
    }

    fn key_probe(&self, table_sql: &str, predicate_sql: &str) -> String {
        format!("SELECT COUNT(*) FROM (SELECT 1 AS one FROM {table_sql} WHERE ({predicate_sql}) AND ROWNUM <= 2) probe")
    }

    fn cell_expressions(&self) -> &'static [CellExpression] {
        const MOMENT: &[MomentKind] = &[MomentKind::Timestamp];
        const EXPRESSIONS: &[CellExpression] = &[
            CellExpression::new("SYSDATE", MOMENT, &[]),
            CellExpression::new("SYSTIMESTAMP", MOMENT, &[]),
            CellExpression::new("CURRENT_DATE", MOMENT, &[]),
            CellExpression::new("CURRENT_TIMESTAMP", MOMENT, &[]),
        ];
        EXPRESSIONS
    }

    fn update_sets_default(&self) -> bool {
        true
    }

    fn ddl(&self) -> Option<&dyn DdlDialect> {
        Some(self)
    }

    fn dump(&self) -> Option<&dyn DumpDialect> {
        Some(&OracleDump)
    }

    fn activity(&self) -> Option<&dyn ActivityDialect> {
        Some(self)
    }

    fn settings(&self) -> Option<&dyn ServerSettingsDialect> {
        Some(self)
    }
}

const BFILE_SHAPE: &str = "BFILENAME('DIRECTORY', 'file')";

fn is_bfile(column: &ColumnType) -> bool {
    column.name.eq_ignore_ascii_case("BFILE")
}

// Its digits are read, and no SQL turns them back.
pub(crate) fn is_reference(column: &ColumnType) -> bool {
    column.name.starts_with("REF ")
}

// Its two names can't go in one parameter.
fn bfile_sql(value: &Value) -> Option<String> {
    match value {
        Value::Null => Some("NULL".to_owned()),
        Value::Text(text) => bfile::call(text),
        Value::Other(other) => bfile::call(&other.text),
        _ => None,
    }
}

fn declared_name(column: &ColumnInfo) -> &str {
    column.column_type.name.as_str()
}

// What a dump reads in place of an empty LOB, which would come as NULL. A random number, so no value is ever it.
pub(crate) const EMPTY_MARK: &str = "8c723a8bcf2051dbc56ccca46271ef3f0ce15050c53c0a8449a03ec2a548907a";

fn marked_when_empty(name: &str, mark: &str) -> String {
    format!("CASE WHEN sys.DBMS_LOB.GETLENGTH({name}) = 0 THEN {mark} ELSE {name} END AS {name}")
}

fn serialized_xml(column: &str) -> String {
    format!("XMLSERIALIZE(CONTENT {column} AS CLOB NO INDENT)")
}

// What the statement says for the value, and the value as it is sent.
fn column_marker(marker: String, value: Value, column: &ColumnInfo) -> Result<(String, ParamType, Value), BindError> {
    let column_type = &column.column_type;
    // The crate sends a moment without its offset, and a zero as days. Oracle reads both from their text.
    let value = match value {
        Value::TimestampTz(Temporal::Finite(stamp)) if matches!(column_type.kind, ColumnKind::Timestamp { .. }) => {
            let stamp = stamp.to_datetime();
            Value::Text(format!("{} {}", day(stamp), stamp.format("%H:%M:%S%.9f%:z")))
        }
        Value::Interval(interval) if is_zero_in_months(&interval, column_type) => {
            return Ok((
                format!("TO_YMINTERVAL({marker})"),
                ParamType::Text,
                Value::Text("0-0".to_owned()),
            ));
        }
        Value::Other(other) if let ColumnKind::Interval(kind) = column_type.kind => {
            return Ok((interval_text(kind, &marker), ParamType::Text, Value::Text(other.text)));
        }
        value => value,
    };
    let (sql, param_type) = match &column_type.kind {
        ColumnKind::Bool(BoolStorage::Native) => (marker, ParamType::Bool),
        ColumnKind::Bool(BoolStorage::Integer) => (marker, ParamType::Int64),
        ColumnKind::Integer(kind) if kind.width != IntegerWidth::W128 => (marker, ParamType::Int64),
        ColumnKind::Integer(_) | ColumnKind::Decimal { .. } | ColumnKind::Money { .. } => (marker, ParamType::Decimal),
        ColumnKind::Float(FloatWidth::F32) => (marker, ParamType::Float32),
        ColumnKind::Float(FloatWidth::F64) => (marker, ParamType::Float64),
        ColumnKind::Text {
            length: TextLength::Fixed(_),
        } => (marker, ParamType::FixedText),
        ColumnKind::Text { .. } => (marker, ParamType::Text),
        ColumnKind::Bytes { .. } => (marker, ParamType::Bytes),
        ColumnKind::Json { .. } => (marker, ParamType::Json),
        // XMLTYPE takes no NULL.
        ColumnKind::Xml if value.is_null() => (marker, ParamType::Text),
        ColumnKind::Xml => (format!("XMLTYPE({marker})"), ParamType::Text),
        // A key read as text names its row again.
        ColumnKind::Timestamp { .. } if let Value::Text(text) = &value => (zoned(&marker, text), ParamType::Text),
        ColumnKind::Timestamp {
            zone: TemporalZone::Offset,
            ..
        } => (marker, ParamType::TimestampTz),
        // Compared with a TIMESTAMP, a DATE column is converted row by row, which no index serves.
        ColumnKind::Timestamp {
            fractional_digits: Some(0),
            ..
        } if column_type.name.eq_ignore_ascii_case("DATE") => (format!("CAST({marker} AS DATE)"), ParamType::Timestamp),
        ColumnKind::Timestamp { .. } => (marker, ParamType::Timestamp),
        ColumnKind::Date => (marker, ParamType::Date),
        ColumnKind::Interval(_) => (marker, ParamType::Interval),
        _ => {
            return Err(BindError::MissingCatalogType {
                column: column.name.clone(),
            });
        }
    };
    Ok((sql, param_type, value))
}

// `text_sql` names or writes `text`, which ends in an offset or in the name of a region.
fn zoned(text_sql: &str, text: &str) -> String {
    let format = match text.contains(|c: char| c.is_ascii_alphabetic()) {
        true => REGION_FORMAT,
        false => ZONED_FORMAT,
    };
    format!("TO_TIMESTAMP_TZ({text_sql}, '{format}')")
}

// One finer than a microsecond, or of more months than 32 bits count, which no interval of ours is.
fn interval_text(kind: IntervalText, text_sql: &str) -> String {
    let read = match kind {
        IntervalText::YearToMonth => "TO_YMINTERVAL",
        _ => "TO_DSINTERVAL",
    };
    format!("{read}({text_sql})")
}

// An interval of nothing does not say which of the two kinds it is.
fn is_zero_in_months(interval: &SqlInterval, column: &ColumnType) -> bool {
    *interval == SqlInterval::ZERO && column.kind == ColumnKind::Interval(IntervalText::YearToMonth)
}

pub(crate) fn day(day: impl Datelike) -> String {
    let year = oracle_year(&day);
    let sign = if year < 0 { "-" } else { "" };
    format!("{sign}{:04}-{:02}-{:02}", year.abs(), day.month(), day.day())
}

fn binary_float(real: f64, digits: &str, suffix: char, name: &str) -> String {
    match real {
        real if real.is_nan() => format!("{name}_NAN"),
        f64::INFINITY => format!("{name}_INFINITY"),
        f64::NEG_INFINITY => format!("-{name}_INFINITY"),
        _ => format!("{digits}{suffix}"),
    }
}

pub(crate) const MARKERS: &str = "|~^`#$%@!?*+=<>:_";

// Line breaks go in as characters the piece does not have, since SQL*Plus runs a line of a string as a command (see
// `dump::client_text`), which TRANSLATE turns back. One CHR(10) for each would take
// the server seconds to parse.
pub(crate) fn one_line(prefix: &str, piece: &str) -> String {
    let hidden: Vec<char> = ['\n', '\r', '\0']
        .into_iter()
        .filter(|character| piece.contains(*character))
        .collect();
    if hidden.is_empty() {
        return format!("{prefix}{}", string_literal(piece));
    }
    let markers: Vec<char> = MARKERS
        .chars()
        .filter(|marker| !piece.contains(*marker))
        .take(hidden.len())
        .collect();
    if markers.len() < hidden.len() {
        let (left, right) = piece.split_at(piece.floor_char_boundary(piece.len() / 2));
        return format!("{}||{}", one_line(prefix, left), one_line(prefix, right));
    }
    let mut marked = piece.to_owned();
    for (character, marker) in hidden.iter().zip(&markers) {
        marked = marked.replace(*character, &marker.to_string());
    }
    let codes: Vec<String> = hidden
        .iter()
        .map(|character| format!("CHR({})", u32::from(*character)))
        .collect();
    format!(
        "TRANSLATE({prefix}{}, '{}', {})",
        string_literal(&marked),
        markers.iter().collect::<String>(),
        codes.join("||")
    )
}

fn is_national(column: &ColumnType) -> bool {
    column.name.starts_with(['N', 'n']) && matches!(column.kind, ColumnKind::Text { .. })
}

// A literal and a parameter both go through the database's character set, which may lack what the national one has.
fn needs_national_codes(text: &str, column: &ColumnType) -> bool {
    is_national(column) && !text.is_ascii()
}

// The most a string literal may hold, and the most a VARCHAR2 or NVARCHAR2 may, past which a server cut the text short
// with no error. Each character counts as its widest in either national set.
fn national_codes(text: &str, column: &ColumnType) -> String {
    let mut pieces = vec![String::new()];
    let mut stored = 0;
    for character in text.chars() {
        let mut units = [0; 2];
        let (code, width) = match character {
            '\'' => ("''".to_owned(), 2),
            '\\' => ("\\\\".to_owned(), 2),
            ' '..='~' => (character.to_string(), 2),
            _ => {
                let units = character.encode_utf16(&mut units);
                let code = units.iter().map(|unit| format!("\\{unit:04X}")).collect();
                (code, 3 * units.len())
            }
        };
        let full = pieces
            .last()
            .is_none_or(|piece| piece.len() + code.len() > MAX_LITERAL_BYTES);
        if full || stored + width > MAX_LITERAL_BYTES {
            pieces.push(String::new());
            stored = 0;
        }
        stored += width;
        if let Some(piece) = pieces.last_mut() {
            piece.push_str(&code);
        }
    }
    let large = column.name.eq_ignore_ascii_case("NCLOB");
    let pieces: Vec<String> = pieces
        .iter()
        .map(|piece| match large {
            true => format!("TO_NCLOB(UNISTR('{piece}'))"),
            false => format!("UNISTR('{piece}')"),
        })
        .collect();
    pieces.join("||")
}

fn text_literal(text: &str, column: &ColumnType) -> String {
    if needs_national_codes(text, column) {
        return national_codes(text, column);
    }
    let national = is_national(column);
    let prefix = if national { "N" } else { "" };
    if text.len() <= MAX_LITERAL_BYTES {
        return one_line(prefix, text);
    }
    let function = if national { "TO_NCLOB" } else { "TO_CLOB" };
    pieces(text)
        .iter()
        .map(|piece| format!("{function}({})", one_line(prefix, piece)))
        .collect::<Vec<_>>()
        .join(" || ")
}

fn pieces(text: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while rest.len() > MAX_LITERAL_BYTES {
        let (piece, after) = rest.split_at(rest.floor_char_boundary(MAX_LITERAL_BYTES));
        pieces.push(piece);
        rest = after;
    }
    pieces.push(rest);
    pieces
}

fn interval_literal(interval: &SqlInterval) -> Option<String> {
    if interval.months != 0 {
        if interval.days != 0 || interval.microseconds != 0 {
            return None;
        }
        return Some(format!(
            "INTERVAL '{}' YEAR(9) TO MONTH",
            interval.text(IntervalText::YearToMonth)
        ));
    }
    Some(format!(
        "INTERVAL '{}' DAY(9) TO SECOND(6)",
        interval.text(IntervalText::DayToSecond)
    ))
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::ColumnDefault;
    use tablepro_core::value::OffsetTimestamp;

    use super::*;

    fn dialect() -> OracleDialect {
        OracleDialect::new(23)
    }

    fn column(declaration: &str) -> ColumnInfo {
        ColumnInfo {
            name: "C".to_owned(),
            column_type: column_type(declaration),
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    fn bound(declaration: &str, value: Value) -> String {
        dialect()
            .placeholder(1, value, BindTarget::Column(&column(declaration)))
            .unwrap()
            .sql
    }

    fn stamp(text: &str) -> Value {
        Value::Timestamp(Temporal::Finite(text.parse().unwrap()))
    }

    #[test]
    fn a_date_is_bound_as_one_so_its_index_serves() {
        assert_eq!(bound("DATE", stamp("2024-01-02T03:04:05")), "CAST(:2 AS DATE)");
        assert_eq!(bound("TIMESTAMP(6)", stamp("2024-01-02T03:04:05")), ":2");
    }

    #[test]
    fn a_zoned_key_read_as_text_is_bound_with_its_offset() {
        assert_eq!(
            bound(
                "TIMESTAMP(6) WITH TIME ZONE",
                Value::Text("2024-01-02 03:04:05.500000+05:30".to_owned())
            ),
            "TO_TIMESTAMP_TZ(:2, 'SYYYY-MM-DD HH24:MI:SS.FFTZH:TZM')"
        );
    }

    #[test]
    fn a_moment_in_a_region_goes_back_in_it() {
        let shown = "2024-10-27 02:30:00.5 Europe/Paris CET";
        let written = dialect().literal(
            &Value::Text(shown.to_owned()),
            &column_type("TIMESTAMP(6) WITH TIME ZONE"),
        );

        assert_eq!(
            bound("TIMESTAMP(6) WITH TIME ZONE", Value::Text(shown.to_owned())),
            "TO_TIMESTAMP_TZ(:2, 'SYYYY-MM-DD HH24:MI:SS.FF TZR TZD')"
        );
        assert_eq!(
            written.as_deref(),
            Ok("TO_TIMESTAMP_TZ('2024-10-27 02:30:00.5 Europe/Paris CET', 'SYYYY-MM-DD HH24:MI:SS.FF TZR TZD')")
        );
    }

    #[test]
    fn a_file_is_written_by_the_call_it_reads_as_and_by_nothing_else() {
        let place =
            |text: &str| dialect().placeholder(0, Value::Text(text.to_owned()), BindTarget::Column(&column("BFILE")));

        assert_eq!(
            place("BFILENAME('DOCS', 'it''s.pdf')"),
            Ok(Placeholder::inline("BFILENAME('DOCS', 'it''s.pdf')"))
        );
        assert!(place("(SELECT f FROM t)").is_err());
        assert_eq!(bound("BFILE", Value::Null), "NULL");
    }

    #[test]
    fn a_row_of_defaults_names_one_column() {
        let columns = [column("NUMBER")];
        let insert = tablepro_core::dml::build_insert(
            &dialect(),
            &TableRef::new(Some("SHOP".to_owned()), "ORDERS"),
            &columns,
            &[tablepro_core::edit::CellInput::Default],
        );

        assert_eq!(
            insert.unwrap().sql(),
            "INSERT INTO \"SHOP\".\"ORDERS\" (\"C\") VALUES (DEFAULT)"
        );
    }

    #[test]
    fn a_null_document_is_not_built_from_nothing() {
        assert_eq!(bound("XMLTYPE", Value::Null), ":2");
        assert_eq!(bound("XMLTYPE", Value::Text("<a/>".to_owned())), "XMLTYPE(:2)");
    }

    #[test]
    fn a_char_is_compared_with_its_padding() {
        let compared = |declaration: &str| dialect().compared_marker(&column(declaration), ":1".to_owned());

        assert_eq!(compared("CHAR(3 BYTE)"), "CAST(:1 AS CHAR(2000))");
        assert_eq!(compared("VARCHAR2(3 CHAR)"), ":1");
    }

    #[test]
    fn a_row_address_goes_with_its_change_number() {
        assert_eq!(
            dialect().engine_row_id(EngineRowId::OracleRowid).as_deref(),
            Some("ROWID AS \"__tablepro_row_id\", ORA_ROWSCN AS \"__tablepro_row_scn\"")
        );
        assert_eq!(dialect().engine_row_id(EngineRowId::SqliteRowid), None);
    }

    #[test]
    fn a_long_text_is_put_together_from_pieces_a_literal_can_hold() {
        let text = "é'".repeat(3_000);
        let literal = dialect().literal(&Value::Text(text), &column_type("CLOB")).unwrap();

        assert_eq!(literal.matches("TO_CLOB(").count(), 3);
        assert_eq!(literal.matches("é").count(), 3_000);
        assert_eq!(
            dialect()
                .literal(&Value::Text("it's".to_owned()), &column_type("NVARCHAR2(9)"))
                .unwrap(),
            "N'it''s'"
        );
    }

    #[test]
    fn a_zoned_moment_is_sent_with_its_offset() {
        let zoned = chrono::DateTime::parse_from_rfc3339("2024-01-02T12:00:00.5+05:30").unwrap();
        let sent = dialect()
            .placeholder(
                0,
                Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(zoned))),
                BindTarget::Column(&column("TIMESTAMP(6) WITH TIME ZONE")),
            )
            .unwrap();

        assert_eq!(sent.sql, "TO_TIMESTAMP_TZ(:1, 'SYYYY-MM-DD HH24:MI:SS.FFTZH:TZM')");
        assert_eq!(
            sent.param.unwrap().value(),
            &Value::Text("2024-01-02 12:00:00.500000000+05:30".to_owned())
        );
    }

    #[test]
    fn a_name_is_measured_in_the_databases_own_characters() {
        let server = |major, is_utf8| Server {
            info: tablepro_core::ServerInfo::new("Oracle Database", "", major, 1, 0),
            schema: "HR".to_owned(),
            user: "HR".to_owned(),
            names_identity_sequences: false,
            is_utf8,
        };
        let accented = "é".repeat(30);

        assert!(OracleDialect::of(&server(11, false)).takes_name(&accented));
        assert!(!OracleDialect::of(&server(11, true)).takes_name(&accented));
        assert!(!OracleDialect::of(&server(12, true)).takes_name(&accented));
        assert!(OracleDialect::of(&server(19, true)).takes_name(&accented));
    }

    #[test]
    fn an_interval_of_nothing_keeps_its_columns_kind() {
        let nothing = Value::Interval(SqlInterval {
            months: 0,
            days: 0,
            microseconds: 0,
        });

        assert_eq!(bound("INTERVAL YEAR(4) TO MONTH", nothing.clone()), "TO_YMINTERVAL(:2)");
        assert_eq!(bound("INTERVAL DAY(3) TO SECOND(6)", nothing.clone()), ":2");
        assert_eq!(
            dialect()
                .literal(&nothing, &column_type("INTERVAL YEAR(4) TO MONTH"))
                .as_deref(),
            Ok("INTERVAL '0-0' YEAR TO MONTH")
        );
    }

    #[test]
    fn an_interval_finer_than_a_microsecond_is_sent_as_its_text() {
        let column = column_type("INTERVAL DAY(3) TO SECOND(9)");
        let typed = tablepro_core::edit::parse_literal_text("-1 02:03:04.000000001", &column).unwrap();

        assert_eq!(
            bound("INTERVAL DAY(3) TO SECOND(9)", typed.clone()),
            "TO_DSINTERVAL(:2)"
        );
        assert_eq!(
            dialect().literal(&typed, &column).as_deref(),
            Ok("TO_DSINTERVAL('-1 02:03:04.000000001')")
        );
    }

    #[test]
    fn an_interval_of_more_months_than_32_bits_count_is_sent_as_its_text() {
        let column = column_type("INTERVAL YEAR(9) TO MONTH");
        let ages = Value::Other(Box::new(tablepro_core::value::OtherValue {
            type_name: "INTERVAL YEAR TO MONTH".to_owned(),
            text: "-200000000-11".to_owned(),
        }));

        assert_eq!(bound("INTERVAL YEAR(9) TO MONTH", ages.clone()), "TO_YMINTERVAL(:2)");
        assert_eq!(
            dialect().literal(&ages, &column).as_deref(),
            Ok("TO_YMINTERVAL('-200000000-11')")
        );
    }

    #[test]
    fn an_interval_shown_is_typed_back_as_the_same_one() {
        for (declaration, shown) in [
            ("INTERVAL DAY(3) TO SECOND(6)", "-1 02:03:04.5"),
            ("INTERVAL DAY(3) TO SECOND(6)", "0 00:00:00"),
            ("INTERVAL YEAR(4) TO MONTH", "2-03"),
        ] {
            let column = column_type(declaration);
            let value = tablepro_core::edit::parse_literal_text(shown, &column).unwrap();

            assert!(matches!(value, Value::Interval(_)), "{value:?}");
            assert_eq!(
                tablepro_core::export::value_text(&value, &column).as_deref(),
                Some(shown)
            );
        }
    }

    #[test]
    fn a_line_break_in_a_literal_is_not_one_in_the_script() {
        let written = dialect().literal(&Value::Text("a\n/\nHOST id".to_owned()), &column_type("VARCHAR2(40)"));

        assert_eq!(written.as_deref(), Ok("TRANSLATE('a|/|HOST id', '|', CHR(10))"));
    }

    #[test]
    fn a_value_is_written_so_no_session_setting_changes_it() {
        let literal = |value: Value, declaration: &str| dialect().literal(&value, &column_type(declaration)).unwrap();

        assert_eq!(
            literal(
                Value::Text("2024-01-02 03:04:05.5+05:30".to_owned()),
                "TIMESTAMP(6) WITH TIME ZONE"
            ),
            "TO_TIMESTAMP_TZ('2024-01-02 03:04:05.5+05:30', 'SYYYY-MM-DD HH24:MI:SS.FFTZH:TZM')"
        );

        assert_eq!(
            literal(stamp("2024-01-02T03:04:05"), "DATE"),
            "TO_DATE('2024-01-02 03:04:05', 'SYYYY-MM-DD HH24:MI:SS')"
        );
        // 15 March 44 BC, which chrono puts in year -43.
        assert_eq!(
            literal(stamp("-0043-03-15T03:04:05"), "DATE"),
            "TO_DATE('-0044-03-15 03:04:05', 'SYYYY-MM-DD HH24:MI:SS')"
        );
        assert_eq!(
            literal(stamp("-0043-03-15T03:04:05.250"), "TIMESTAMP(3)"),
            "TIMESTAMP '-0044-03-15 03:04:05.250'"
        );
        assert_eq!(
            literal(stamp("2024-01-02T03:04:05.250"), "TIMESTAMP(3)"),
            "TIMESTAMP '2024-01-02 03:04:05.250'"
        );
        assert_eq!(literal(Value::Float64(f64::NAN), "BINARY_DOUBLE"), "BINARY_DOUBLE_NAN");
        assert_eq!(literal(Value::Float64(1.5), "BINARY_DOUBLE"), "1.5e0d");
        assert_eq!(
            literal(
                Value::Interval(SqlInterval {
                    months: 0,
                    days: -1,
                    microseconds: -500_000
                }),
                "INTERVAL DAY(2) TO SECOND(6)"
            ),
            "INTERVAL '-1 00:00:00.5' DAY(9) TO SECOND(6)"
        );
    }

    #[test]
    fn the_next_page_is_found_without_a_row_comparison() {
        let keys = ["\"A\"".to_owned(), "\"B\"".to_owned()];
        let markers = [":1".to_owned(), ":2".to_owned()];

        assert_eq!(
            dialect().row_value_after(&keys, &markers, KeysetDirection::After),
            "\"A\" > :1 OR (\"A\" = :1 AND \"B\" > :2)"
        );
    }

    #[test]
    fn a_large_value_is_searched_and_never_compared() {
        assert!(!dialect().filter_operators(&column("CLOB")).contains(&FilterOp::Eq));
        assert!(
            dialect()
                .filter_operators(&column("CLOB"))
                .contains(&FilterOp::Contains)
        );
        assert_eq!(dialect().filter_operators(&column("BLOB")), NULL_TESTS);
        assert!(dialect().filter_operators(&column("RAW(16)")).contains(&FilterOp::Eq));
    }
}
