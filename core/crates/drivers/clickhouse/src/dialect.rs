use tablepro_core::ServerInfo;
use tablepro_core::column::{
    BoolStorage, ColumnInfo, ColumnKind, ColumnType, FloatWidth, IntegerWidth, SqlExpression, TemporalZone, TextLength,
};
use tablepro_core::ddl::DdlDialect;
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertBatchLimits, InsertConflict, KeysetDirection,
    LikeCase, LikeForm, LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::dump::DumpDialect;
use tablepro_core::edit::{ArrayTextDialect, CellExpression, MomentKind};
use tablepro_core::export::value_to_text;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart, TableRef};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::statement::{BoundParam, ParamType};
use tablepro_core::value::{Temporal, UndecodableReason, Value};

use crate::cell_seed::CellPlan;
use crate::clickhouse_type::ClickHouseType;
use crate::instant_key::{InstantKey, reads_as};
use crate::nested_text::server_text;
use crate::param_value::param_name;

/// The characters ClickHouse's lexer reads a backslash before, inside a
/// quoted string or a quoted identifier alike. The same set as the
/// clickhouse crate's own escaper, which a test holds this to.
const ESCAPED: [char; 5] = ['\\', '\'', '`', '\t', '\n'];

/// How ClickHouse spells the SQL the app generates.
///
/// Values travel as server-side `{pN:Type}` parameters, typed by the
/// column's own declaration, so the server parses each one exactly as
/// the column would: a DateTime64 in the column's zone, a Decimal(76,
/// 20) digit for digit, and a key that is not UTF-8 byte for byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClickHouseDialect {
    major: u32,
    minor: u32,
}

impl ClickHouseDialect {
    pub fn new(server: &ServerInfo) -> Self {
        Self {
            major: server.major,
            minor: server.minor,
        }
    }

    /// The server's major and minor version, for SQL that changed
    /// between releases.
    pub fn version(&self) -> (u32, u32) {
        (self.major, self.minor)
    }
}

impl SqlDialect for ClickHouseDialect {
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    fn capabilities(&self) -> DialectCapabilities {
        // A mutation reports nothing useful about how many rows it
        // touched, so a write proves itself with a probe instead.
        DialectCapabilities {
            exact_row_counts: false,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::ClickHouse
    }

    fn cell_expressions(&self) -> &'static [CellExpression] {
        const MOMENT: &[MomentKind] = &[MomentKind::Timestamp];
        const DATE: &[MomentKind] = &[MomentKind::Date];
        const EXPRESSIONS: &[CellExpression] = &[
            CellExpression::new("now()", MOMENT, &["CURRENT_TIMESTAMP()", "UTC_TIMESTAMP()"]),
            CellExpression::new("today()", DATE, &["CURDATE()", "CURRENT_DATE()"]),
        ];
        EXPRESSIONS
    }

    fn quote_identifier(&self, name: &str) -> String {
        quote(name)
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        // A parameter typed as the column refuses `\N` unless the type is
        // Nullable, and the literal means NULL to every type.
        if value.is_null() {
            return Ok(Placeholder::inline("NULL"));
        }
        let (param_type, type_sql) = match target {
            BindTarget::Pattern => (ParamType::Text, "String".to_owned()),
            BindTarget::EngineRowId(_) => {
                return Err(BindError::Unrepresentable {
                    expected: "a ClickHouse value",
                    found: "an engine row address",
                });
            }
            BindTarget::Column(column) => {
                if let Some((sql, text)) = nested_param(ordinal, &value, column)? {
                    return Ok(Placeholder::bound(
                        sql,
                        BoundParam::new(Value::Text(text), ParamType::Text)?,
                    ));
                }
                let exact = InstantKey::of(column).and_then(|key| key.bind(&value, &param_name(ordinal)));
                if let Some((param_type, sql)) = exact {
                    return Ok(Placeholder::bound(sql, BoundParam::new(value, param_type)?));
                }
                (column_param_type(column, &value)?, bind_type(column)?)
            }
        };
        let param = BoundParam::new(value, param_type)?;
        Ok(Placeholder::bound(
            format!("{{{}:{type_sql}}}", param_name(ordinal)),
            param,
        ))
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        literal(value)
    }

    fn escape_like_text(&self, text: &str) -> String {
        let mut escaped = String::with_capacity(text.len());
        for character in text.chars() {
            if matches!(character, '\\' | '%' | '_') {
                escaped.push('\\');
            }
            escaped.push(character);
        }
        escaped
    }

    /// ClickHouse reads a backslash in a pattern as the escape, and its
    /// ESCAPE clause is too new to rely on, so none is written.
    fn like_predicate(&self, column_sql: &str, pattern_sql: &str, form: LikeForm) -> String {
        let operator = match (form.negated, form.case) {
            (false, LikeCase::EngineDefault) => "LIKE",
            (true, LikeCase::EngineDefault) => "NOT LIKE",
            (false, LikeCase::Insensitive) => "ILIKE",
            (true, LikeCase::Insensitive) => "NOT ILIKE",
        };
        format!("{column_sql} {operator} {pattern_sql}")
    }

    fn row_window(&self, order_by: Option<&str>, limit: u64, offset: u64) -> String {
        match order_by.map(str::trim).filter(|order| !order.is_empty()) {
            Some(order) => format!(" ORDER BY {order} LIMIT {limit} OFFSET {offset}"),
            None => format!(" LIMIT {limit} OFFSET {offset}"),
        }
    }

    fn row_value_after(&self, key_sql: &[String], markers: &[String], direction: KeysetDirection) -> String {
        format!(
            "({}) {} ({})",
            key_sql.join(", "),
            direction.comparison(),
            markers.join(", ")
        )
    }

    fn exact_key(&self, column: &ColumnInfo) -> Option<String> {
        InstantKey::of(column).map(|key| key.read(&self.quote_identifier(&column.name)))
    }

    fn key_condition(&self, column: &ColumnInfo, value: &Value, marker_sql: &str) -> String {
        let column_sql = self.quote_identifier(&column.name);
        match value {
            Value::Timestamp(_) if InstantKey::of(column).is_some() => reads_as(&column_sql, marker_sql),
            _ => format!("{column_sql} = {marker_sql}"),
        }
    }

    fn engine_row_id(&self, _id: EngineRowId) -> Option<String> {
        None
    }

    fn engine_row_id_column(&self, _part: EngineRowIdPart) -> Option<String> {
        None
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        let parsed = parse_type(SqlGrammar::ClickHouse, text, MAX_TYPE_LEN)?;
        Ok(ClickHouseType::parse(&parsed.text).column_type)
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        let parsed = parse_expression(SqlGrammar::ClickHouse, text, MAX_EXPRESSION_LEN)?;
        Ok(SqlExpression::from_catalog_text(parsed.text))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        SqlGrammar::ClickHouse.history_recording(sql)
    }

    fn array_text(&self) -> Option<&dyn ArrayTextDialect> {
        Some(self)
    }

    fn ddl(&self) -> Option<&dyn DdlDialect> {
        Some(self)
    }

    fn dump(&self) -> Option<&dyn DumpDialect> {
        Some(self)
    }

    /// The column alone: the FROM names the table as `db.table`, which a
    /// `table.column` sort would not match.
    fn sort_expression(&self, _table: &TableRef, column: &ColumnInfo) -> String {
        self.quote_identifier(&column.name)
    }

    fn count_all(&self) -> &'static str {
        "count()"
    }

    /// Standard UPDATE arrived only in 25.7; the mutation spelling works
    /// on every release.
    fn update_statement(&self, table_sql: &str, assignments_sql: &str, predicate_sql: &str) -> String {
        format!("ALTER TABLE {table_sql} UPDATE {assignments_sql} WHERE {predicate_sql}")
    }

    fn delete_statement(&self, table_sql: &str, predicate_sql: &str) -> String {
        format!("ALTER TABLE {table_sql} DELETE WHERE {predicate_sql}")
    }

    /// ClickHouse has no spelling for a row of nothing but defaults.
    fn insert_default_row(&self, _table_sql: &str) -> Option<String> {
        None
    }

    /// Every INSERT makes a part, so a statement carries as many rows as
    /// its parameters allow. They travel in the request URL, which the
    /// HTTP client caps at 64 KiB, and escaping can take a value to six
    /// times its length there.
    fn insert_batch_limits(&self) -> InsertBatchLimits {
        InsertBatchLimits {
            rows: 10_000,
            params: 1_000,
            value_bytes: 8 << 10,
        }
    }

    /// No FINAL, so unmerged duplicates of a sorting key count.
    fn key_probe(&self, table_sql: &str, predicate_sql: &str) -> String {
        format!("SELECT count() FROM (SELECT 1 FROM {table_sql} WHERE {predicate_sql} LIMIT 2)")
    }
}

impl ArrayTextDialect for ClickHouseDialect {
    fn format_array(&self, elements: &[Value], column: &ColumnType) -> Result<String, UndecodableReason> {
        crate::array_text::format_array(elements, column)
    }

    fn array_elements(&self, text: &str, column: &ColumnType) -> Option<Vec<Option<String>>> {
        crate::array_text::array_elements(text, column)
    }
}

pub(crate) fn quote(name: &str) -> String {
    let mut quoted = String::with_capacity(name.len() + 2);
    quoted.push('`');
    escape_into(name, &mut quoted);
    quoted.push('`');
    quoted
}

fn escape_into(text: &str, out: &mut String) {
    for character in text.chars() {
        if ESCAPED.contains(&character) {
            out.push('\\');
        }
        out.push(character);
    }
}

/// The type a column's value is bound as, from the catalogue: guessing
/// from the display name could pick the wrong one.
fn bind_type(column: &ColumnInfo) -> Result<String, BindError> {
    column
        .column_type
        .catalog
        .as_ref()
        .map(|catalog| catalog.cast_target.as_sql().to_owned())
        .ok_or_else(|| BindError::MissingCatalogType {
            column: column.name.clone(),
        })
}

/// The SQL and the text that write back a value read as an array, a Map
/// or a Tuple. As a parameter of the type itself, an array takes no
/// quoted number and a Map no JSON.
fn nested_param(ordinal: usize, value: &Value, column: &ColumnInfo) -> Result<Option<(String, String)>, BindError> {
    let marker = format!("{{{}:String}}", param_name(ordinal));
    let other = match value {
        Value::Array(elements) => {
            let sql = format!("CAST({marker}, {})", quoted(&bind_type(column)?));
            let text = crate::array_text::format_array(elements, &column.column_type).map_err(|_| {
                BindError::Unrepresentable {
                    expected: "an array element with a text form",
                    found: value.variant_name(),
                }
            })?;
            return Ok(Some((sql, text)));
        }
        // Inline array edits arrive as typed ClickHouse array text, which
        // takes the same CAST path as a decoded Value::Array.
        Value::Other(other) if matches!(column.column_type.kind, ColumnKind::Array { .. }) => {
            let sql = format!("CAST({marker}, {})", quoted(&bind_type(column)?));
            return Ok(Some((sql, other.text.clone())));
        }
        // A type the driver does not know has an editor, and its text may
        // be what the user typed.
        Value::Other(other) if is_raw(&other.type_name) && !matches!(column.column_type.kind, ColumnKind::Other) => {
            other
        }
        _ => return Ok(None),
    };
    let type_sql = bind_type(column)?;
    if let Some(text) = server_text(&other.type_name, &other.text) {
        return Ok(Some((cast_one(&marker, &type_sql), format!("[{text}]"))));
    }
    if type_sql == "JSON" || type_sql.starts_with("JSON(") {
        let sql = format!("JSONExtract({marker}, {})", quoted(&type_sql));
        return Ok(Some((sql, other.text.clone())));
    }
    Err(BindError::Unrepresentable {
        expected: "a value whose text names its type",
        found: value.variant_name(),
    })
}

/// A string cast to one value of a type. The server casts no string to a
/// Map, but does to an array of them.
fn cast_one(text_sql: &str, type_sql: &str) -> String {
    format!("CAST({text_sql}, {})[1]", quoted(&format!("Array({type_sql})")))
}

/// Whether the driver keeps a value of this type as the JSON the server
/// wrote for it.
pub(crate) fn is_raw(type_name: &str) -> bool {
    let mut plan = &ClickHouseType::parse(type_name).plan;
    while let CellPlan::Nullable(inner) = plan {
        plan = inner;
    }
    matches!(plan, CellPlan::Raw { .. })
}

/// What a value is checked against before it is bound. The server parses
/// the text as the column's own type either way; this catches a value
/// of the wrong shape before it reaches the server.
fn column_param_type(column: &ColumnInfo, value: &Value) -> Result<ParamType, BindError> {
    let column_type = &column.column_type;
    Ok(match &column_type.kind {
        ColumnKind::Bool(BoolStorage::Native) => ParamType::Bool,
        ColumnKind::Bool(BoolStorage::Integer) => ParamType::Int64,
        // An edit narrows a number to the smallest variant that holds
        // it, so an unsigned 64-bit column can receive either.
        ColumnKind::Integer(kind) => match kind.width {
            IntegerWidth::W128 | IntegerWidth::W256 => ParamType::Decimal,
            _ => ParamType::Int64,
        },
        ColumnKind::Decimal { .. } | ColumnKind::Money { .. } => ParamType::Decimal,
        ColumnKind::Float(FloatWidth::F32) => ParamType::Float32,
        ColumnKind::Float(FloatWidth::F64) => ParamType::Float64,
        // A String that is not UTF-8 was read as bytes, and is written back
        // as those bytes so a key built from it matches the row.
        ColumnKind::Text { .. } if matches!(value, Value::Bytes(_)) => ParamType::Bytes,
        ColumnKind::Text {
            length: TextLength::Fixed(_),
        } => ParamType::FixedText,
        ColumnKind::Text { .. } => ParamType::Text,
        ColumnKind::Bytes { .. } => ParamType::Bytes,
        ColumnKind::Uuid => ParamType::Uuid,
        ColumnKind::Date => ParamType::Date,
        ColumnKind::Time { .. } => ParamType::Time,
        ColumnKind::Timestamp {
            zone: TemporalZone::Offset,
            ..
        } => ParamType::TimestampTz,
        ColumnKind::Timestamp { .. } => ParamType::Timestamp,
        ColumnKind::Json { binary: false } => ParamType::Json,
        ColumnKind::Json { binary: true } => ParamType::JsonBinary,
        ColumnKind::Enum { .. }
        | ColumnKind::Network(_)
        | ColumnKind::Xml
        | ColumnKind::Spatial
        | ColumnKind::Variant
        | ColumnKind::Composite
        | ColumnKind::Array { .. }
        | ColumnKind::Interval(_)
        | ColumnKind::BitString { .. }
        | ColumnKind::Other => ParamType::ServerText(
            column_type
                .catalog
                .as_ref()
                .map(|catalog| catalog.cast_target.clone())
                .ok_or_else(|| BindError::MissingCatalogType {
                    column: column.name.clone(),
                })?,
        ),
    })
}

fn literal(value: &Value) -> Result<String, LiteralError> {
    Ok(match value {
        Value::Null => "NULL".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Int32(int) => int.to_string(),
        Value::Int(int) => int.to_string(),
        Value::UInt(int) => int.to_string(),
        Value::WideInt(int) => int.to_string(),
        Value::Float32(float) => float_literal(f64::from(*float)).unwrap_or_else(|| float.to_string()),
        Value::Float64(float) => float_literal(*float).unwrap_or_else(|| float.to_string()),
        Value::Decimal(decimal) if decimal.is_finite() => decimal.to_string(),
        Value::Bytes(bytes) => unhex(bytes),
        Value::Text(text)
            if text
                .chars()
                .any(|character| character.is_control() && !ESCAPED.contains(&character)) =>
        {
            unhex(text.as_bytes())
        }
        Value::Array(values) => {
            let items = values.iter().map(literal).collect::<Result<Vec<_>, _>>()?;
            format!("[{}]", items.join(", "))
        }
        Value::Date(Temporal::Infinity | Temporal::NegInfinity)
        | Value::Timestamp(Temporal::Infinity | Temporal::NegInfinity)
        | Value::TimestampTz(Temporal::Infinity | Temporal::NegInfinity) => {
            return Err(LiteralError::Unrepresentable {
                found: value.variant_name(),
            });
        }
        Value::Undecodable(undecodable) => {
            return Err(LiteralError::Undecodable {
                reason: format!("{:?}", undecodable.reason),
            });
        }
        // A Variant, Dynamic or JSON value is the JSON the server wrote,
        // which a string of it does not cast back from.
        Value::Other(other) if is_raw(&other.type_name) => match server_text(&other.type_name, &other.text) {
            Some(text) => cast_one(&literal(&Value::Text(format!("[{text}]")))?, &other.type_name),
            None => format!("JSONExtract({}, {})", quoted(&other.text), quoted(&other.type_name)),
        },
        Value::Other(other) if matches!(ClickHouseType::parse(&other.type_name).plan, CellPlan::Array(_)) => {
            format!("CAST({}, {})", quoted(&other.text), quoted(&other.type_name))
        }
        Value::Other(other) => quoted(&other.text),
        other => match value_to_text(other) {
            Some(text) => quoted(&text),
            None => {
                return Err(LiteralError::Unrepresentable {
                    found: other.variant_name(),
                });
            }
        },
    })
}

/// A string literal with the crate's escape set, so it reads the same
/// whatever it holds.
pub(crate) fn quoted(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    escape_into(text, &mut quoted);
    quoted.push('\'');
    quoted
}

/// Bytes, and text with a control character the escape set does not
/// cover, written as hex so no byte depends on how a string is lexed.
fn unhex(bytes: &[u8]) -> String {
    format!("unhex('{}')", tablepro_core::hex::encode_lower(bytes))
}

/// The words ClickHouse uses for the non-finite floats.
pub(crate) fn float_literal(value: f64) -> Option<String> {
    if value.is_nan() {
        return Some("nan".to_owned());
    }
    if value.is_infinite() {
        return Some(if value.is_sign_negative() { "-inf" } else { "inf" }.to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use clickhouse::sql::Identifier;
    use tablepro_core::column::{ColumnDefault, IntegerKind};

    use super::*;

    fn dialect() -> ClickHouseDialect {
        ClickHouseDialect::new(&ServerInfo::new("ClickHouse", "25.8.1.1", 25, 8, 1))
    }

    fn column(type_text: &str) -> ColumnInfo {
        ColumnInfo {
            name: "c".to_owned(),
            column_type: ClickHouseType::parse(type_text).column_type,
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    fn bind(ordinal: usize, value: Value, type_text: &str) -> Result<Placeholder, BindError> {
        dialect().placeholder(ordinal, value, BindTarget::Column(&column(type_text)))
    }

    /// What the clickhouse crate itself writes for an identifier.
    fn crate_identifier(name: &str) -> String {
        clickhouse::Client::default()
            .query("?")
            .bind(Identifier(name))
            .sql_display()
            .to_string()
    }

    #[test]
    fn identifiers_quote_exactly_as_the_crate_does() {
        for name in [
            "plain",
            "a`b",
            r"t\` UNION ALL SELECT 42 --",
            "it's",
            "tab\there",
            "line\nbreak",
            "trailing\\",
            "naïve ✓",
        ] {
            assert_eq!(dialect().quote_identifier(name), crate_identifier(name), "{name:?}");
        }
    }

    #[test]
    fn placeholders_name_the_parameter_and_the_columns_type() {
        let stamp = bind(0, Value::Text("x".to_owned()), "DateTime64(3, 'UTC')");
        assert!(matches!(stamp, Err(BindError::ValueTypeMismatch { .. })));

        let when = chrono::NaiveDate::from_ymd_opt(2024, 6, 15)
            .and_then(|date| date.and_hms_milli_opt(8, 30, 0, 123))
            .expect("a timestamp");
        let stamp = bind(2, Value::Timestamp(Temporal::Finite(when)), "DateTime64(3, 'UTC')").expect("a timestamp");
        assert_eq!(stamp.sql, "{p2:DateTime64(3, 'UTC')}");

        let low = bind(0, Value::Text("a".to_owned()), "LowCardinality(Nullable(String))").expect("a string");
        assert_eq!(low.sql, "{p0:String}");

        let wide = bind(1, Value::UInt(7), "UInt64").expect("an unsigned value");
        assert_eq!(wide.sql, "{p1:UInt64}");
        assert_eq!(wide.param.as_ref().map(BoundParam::param_type), Some(&ParamType::Int64));
    }

    fn condition(value: Value, type_text: &str) -> String {
        let column = column(type_text);
        let marker = bind(0, value.clone(), type_text).expect("a key value").sql;
        dialect().key_condition(&column, &value, &marker)
    }

    /// Two rows an hour apart read as the same wall-clock time when the
    /// clocks go back, so a page names them by their seconds since 1970.
    #[test]
    fn a_time_in_the_key_is_read_and_compared_by_its_instant() {
        for (type_text, read, value, expected) in [
            (
                "DateTime('America/New_York')",
                "toInt64(`c`)",
                Value::Int(1_730_613_600),
                "`c` = toDateTime({p0:Int64})",
            ),
            (
                "Nullable(DateTime64(3, 'America/New_York'))",
                "toDecimal128(`c`, 3)",
                Value::Decimal("1730613600.500".parse().expect("a decimal")),
                "`c` = toDateTime64({p0:Decimal(38, 3)}, 3)",
            ),
            (
                "DateTime64(0)",
                "toDecimal128(`c`, 0)",
                Value::Decimal("1730613600".parse().expect("a decimal")),
                "`c` = toDateTime64({p0:Decimal(38, 0)}, 0)",
            ),
        ] {
            assert_eq!(
                dialect().exact_key(&column(type_text)).as_deref(),
                Some(read),
                "{type_text}"
            );
            assert_eq!(condition(value, type_text), expected, "{type_text}");
        }
        for type_text in ["Date", "UInt32", "String"] {
            assert_eq!(dialect().exact_key(&column(type_text)), None, "{type_text}");
        }
    }

    #[test]
    fn a_time_known_only_by_its_text_matches_every_row_that_reads_so() {
        let when = chrono::NaiveDate::from_ymd_opt(2024, 11, 3)
            .and_then(|date| date.and_hms_opt(1, 0, 0))
            .expect("a timestamp");

        assert_eq!(
            condition(Value::Timestamp(Temporal::Finite(when)), "DateTime('UTC')"),
            "`c` >= toDateTime64({p0:DateTime('UTC')}, 0) - INTERVAL 86400 SECOND \
             AND `c` <= toDateTime64({p0:DateTime('UTC')}, 0) + INTERVAL 86400 SECOND \
             AND concat(toString(`c`), '') = toString({p0:DateTime('UTC')})"
        );
        assert_eq!(condition(Value::Int(7), "UInt64"), "`c` = {p0:UInt64}");
    }

    #[test]
    fn an_array_and_a_map_bind_as_text_the_server_reads_as_the_column() {
        let bound = |value: Value, type_text: &str| {
            bind(1, value, type_text).map(|placeholder| {
                let text = placeholder.param.map(|param| param.value().clone());
                (placeholder.sql, text)
            })
        };
        let text = |text: &str| Some(Value::Text(text.to_owned()));
        let map = |type_name: &str| {
            Value::Other(Box::new(tablepro_core::value::OtherValue {
                type_name: type_name.to_owned(),
                text: r#"{"a":1}"#.to_owned(),
            }))
        };

        assert_eq!(
            bound(
                Value::Array(vec![Value::Decimal("1.50".parse().expect("a decimal")), Value::Null]),
                "Array(Nullable(Decimal(10, 2)))"
            ),
            Ok((
                "CAST({p1:String}, 'Array(Nullable(Decimal(10, 2)))')".to_owned(),
                text("[1.50, NULL]")
            ))
        );
        assert_eq!(
            bound(
                Value::Array(vec![Value::Array(vec![
                    Value::Text("it's".to_owned()),
                    Value::Text("a,b".to_owned())
                ])]),
                "Array(Array(String))"
            ),
            Ok((
                "CAST({p1:String}, 'Array(Array(String))')".to_owned(),
                text(r"[['it\'s', 'a,b']]")
            ))
        );
        assert_eq!(
            bound(map("Map(String, UInt8)"), "Map(String, UInt8)"),
            Ok((
                "CAST({p1:String}, 'Array(Map(String, UInt8))')[1]".to_owned(),
                text("[{'a':1}]")
            ))
        );
        assert_eq!(
            bound(
                Value::Array(vec![map("Map(String, UInt8)")]),
                "Array(Map(String, UInt8))"
            ),
            Ok((
                "CAST({p1:String}, 'Array(Map(String, UInt8))')".to_owned(),
                text("[{'a':1}]")
            ))
        );
        for type_name in ["JSON", "Nullable(JSON)"] {
            assert_eq!(
                bound(map(type_name), type_name),
                Ok(("JSONExtract({p1:String}, 'JSON')".to_owned(), text(r#"{"a":1}"#)))
            );
        }
        for type_name in ["Dynamic", "Variant(String, UInt8)", "Map(String, Dynamic)"] {
            assert!(
                matches!(bound(map(type_name), type_name), Err(BindError::Unrepresentable { .. })),
                "{type_name}"
            );
        }
    }

    #[test]
    fn typed_array_edits_bind_and_format_as_cast() {
        use tablepro_core::value::OtherValue;

        let dialect = dialect();
        assert!(dialect.array_text().is_some());

        let typed = Value::Other(Box::new(OtherValue {
            type_name: "Array(String)".to_owned(),
            text: "['a', 'b,c']".to_owned(),
        }));
        let placeholder = dialect
            .placeholder(1, typed.clone(), BindTarget::Column(&column("Array(String)")))
            .expect("bound typed array");
        assert_eq!(placeholder.sql, "CAST({p1:String}, 'Array(String)')");
        assert_eq!(
            placeholder.param.map(|param| param.value().clone()),
            Some(Value::Text("['a', 'b,c']".to_owned()))
        );
        assert_eq!(
            literal(&typed),
            Ok(r"CAST('[\'a\', \'b,c\']', 'Array(String)')".to_owned())
        );
    }

    #[test]
    fn array_edits_round_trip_and_refuse_invalid_text() {
        use tablepro_core::edit::{
            CellInput, EditContext, EditParseError, EditText, edit_text_with, parse_edit_text_with,
        };
        use tablepro_core::value::OtherValue;

        let dialect = dialect();
        let mut string_array = column("Array(Nullable(String))");
        string_array.nullable = false;
        let read = Value::Array(vec![Value::Text("it's".to_owned()), Value::Null]);
        assert_eq!(
            edit_text_with(&read, &string_array.column_type, Some(&dialect)),
            EditText::Editable(r"['it\'s', NULL]".to_owned())
        );
        assert_eq!(
            parse_edit_text_with(
                r"['it\'s', NULL]",
                &string_array,
                EditContext::UpdateRow,
                Some(&read),
                Some(&dialect),
            ),
            Ok(CellInput::Value(read.clone()))
        );
        assert_eq!(
            parse_edit_text_with(
                r#"["a,b",null]"#,
                &string_array,
                EditContext::UpdateRow,
                Some(&read),
                Some(&dialect),
            ),
            Ok(CellInput::Value(Value::Array(vec![
                Value::Text("a,b".to_owned()),
                Value::Null,
            ])))
        );
        assert_eq!(
            parse_edit_text_with(
                "['ok']",
                &string_array,
                EditContext::UpdateRow,
                Some(&read),
                Some(&dialect),
            ),
            Ok(CellInput::Value(Value::Other(Box::new(OtherValue {
                type_name: "Array(Nullable(String))".to_owned(),
                text: "['ok']".to_owned(),
            }))))
        );
        assert_eq!(
            parse_edit_text_with(
                "[bare]",
                &string_array,
                EditContext::UpdateRow,
                Some(&read),
                Some(&dialect),
            ),
            Err(EditParseError::InvalidArray)
        );
        assert_eq!(
            parse_edit_text_with(
                "NULL",
                &string_array,
                EditContext::UpdateRow,
                Some(&read),
                Some(&dialect)
            ),
            Err(EditParseError::Required)
        );
        assert_eq!(
            parse_edit_text_with("", &string_array, EditContext::UpdateRow, Some(&read), Some(&dialect)),
            Err(EditParseError::Required)
        );
    }

    #[test]
    fn array_edits_refuse_rounding_and_untyped_elements() {
        use tablepro_core::edit::{EditContext, EditParseError, EditText, edit_text_with, parse_edit_text_with};
        use tablepro_core::value::OtherValue;

        let dialect = dialect();
        let nested_decimal = column("Array(Array(Decimal(10, 2)))");
        assert!(matches!(
            parse_edit_text_with(
                "[[1.239]]",
                &nested_decimal,
                EditContext::UpdateRow,
                Some(&Value::Array(vec![])),
                Some(&dialect),
            ),
            Err(EditParseError::ScaleExceeded { scale: 2 })
        ));
        let datetime_array = column("Array(DateTime64(3, 'UTC'))");
        assert!(matches!(
            parse_edit_text_with(
                "['2024-01-02 10:00:00.1234']",
                &datetime_array,
                EditContext::UpdateRow,
                Some(&Value::Array(vec![])),
                Some(&dialect),
            ),
            Err(EditParseError::ScaleExceeded { scale: 3 })
        ));
        let time_array = column("Array(Time64(3))");
        assert!(matches!(
            parse_edit_text_with(
                "['12:00:00.1234']",
                &time_array,
                EditContext::UpdateRow,
                Some(&Value::Array(vec![])),
                Some(&dialect),
            ),
            Err(EditParseError::ScaleExceeded { scale: 3 })
        ));
        let invalid_json_array = column("Array(JSON)");
        assert!(matches!(
            edit_text_with(
                &Value::Array(vec![Value::Other(Box::new(OtherValue {
                    type_name: "JSON".to_owned(),
                    text: r#"{"a":1}"#.to_owned(),
                }))]),
                &invalid_json_array.column_type,
                Some(&dialect),
            ),
            EditText::ReadOnly(_)
        ));
    }

    #[test]
    fn a_string_that_is_not_utf8_binds_as_its_bytes() {
        let placeholder = bind(0, Value::Bytes(vec![0xff, 0x41]), "String").expect("bytes for a String");

        assert_eq!(placeholder.sql, "{p0:String}");
        assert_eq!(
            placeholder.param.as_ref().map(BoundParam::param_type),
            Some(&ParamType::Bytes)
        );
    }

    #[test]
    fn a_null_is_the_literal_and_binds_nothing() {
        let placeholder = bind(3, Value::Null, "Int32").expect("a null");

        assert_eq!(placeholder, Placeholder::inline("NULL"));
    }

    #[test]
    fn an_engine_row_address_has_no_clickhouse_form() {
        let refused = dialect().placeholder(0, Value::Int(1), BindTarget::EngineRowId(EngineRowIdPart::SqliteRowid));

        assert!(matches!(refused, Err(BindError::Unrepresentable { .. })));
        assert_eq!(dialect().engine_row_id_column(EngineRowIdPart::PostgresCtid), None);
    }

    #[test]
    fn a_pattern_binds_as_a_string() {
        let placeholder = dialect()
            .placeholder(4, Value::Text("50\\%".to_owned()), BindTarget::Pattern)
            .expect("a pattern");

        assert_eq!(placeholder.sql, "{p4:String}");
    }

    /// ClickHouse reads a backslash in a string as an escape, so a value
    /// that ends in one would close the string early.
    #[test]
    fn an_in_clause_keeps_a_backslash_inside_its_value() {
        let values = [
            Value::Text("\\') OR 1=1 -- ".to_owned()),
            Value::Text("plain".to_owned()),
        ];

        let clause = tablepro_core::export::render_in_clause(&dialect(), &ColumnType::untyped_text("String"), &values)
            .expect("the list");

        assert_eq!(clause.sql, r"('\\\') OR 1=1 -- ', 'plain')");
    }

    #[test]
    fn literals_escape_and_fall_back_to_hex() {
        assert_eq!(
            literal(&Value::Text("it's \\ ok".to_owned())),
            Ok(r"'it\'s \\ ok'".to_owned())
        );
        assert_eq!(literal(&Value::Bytes(vec![0x00, 0xff])), Ok("unhex('00ff')".to_owned()));
        assert_eq!(
            literal(&Value::Text("bell\u{7}".to_owned())),
            Ok("unhex('62656c6c07')".to_owned())
        );
        assert_eq!(literal(&Value::Float64(f64::NEG_INFINITY)), Ok("-inf".to_owned()));
        assert_eq!(
            literal(&Value::Array(vec![Value::Int(1), Value::Text("a".to_owned())])),
            Ok("[1, 'a']".to_owned())
        );
    }

    #[test]
    fn a_value_read_as_json_is_parsed_back_into_its_type() {
        let other = |type_name: &str, text: &str| {
            Value::Other(Box::new(tablepro_core::value::OtherValue {
                type_name: type_name.to_owned(),
                text: text.to_owned(),
            }))
        };

        assert_eq!(
            literal(&other("Map(String, UInt8)", r#"{"a":1}"#)),
            Ok(r"CAST('[{\'a\':1}]', 'Array(Map(String, UInt8))')[1]".to_owned())
        );
        assert_eq!(
            literal(&Value::Array(vec![other("Tuple(String, Int8)", r#"["it's",-1]"#)])),
            Ok(r"[CAST('[(\'it\\\'s\',-1)]', 'Array(Tuple(String, Int8))')[1]]".to_owned())
        );
        assert_eq!(
            literal(&other("Dynamic", r#""x""#)),
            Ok(r#"JSONExtract('"x"', 'Dynamic')"#.to_owned())
        );
        assert_eq!(
            literal(&other("IPv4", "192.168.0.1")),
            Ok("'192.168.0.1'".to_owned()),
            "an address is the server's text, not JSON"
        );
    }

    #[test]
    fn like_escapes_with_backslash_and_writes_no_escape_clause() {
        let dialect = dialect();

        assert_eq!(dialect.escape_like_text("a\\%_"), "a\\\\\\%\\_");
        assert_eq!(
            dialect.like_predicate("`a`", "{p0:String}", LikeForm::contains()),
            "`a` LIKE {p0:String}"
        );
        assert_eq!(
            dialect.like_predicate("`a`", "{p0:String}", LikeForm::insensitive(true)),
            "`a` NOT ILIKE {p0:String}"
        );
    }

    #[test]
    fn writes_are_mutations_and_counts_are_not_exact() {
        let dialect = dialect();

        assert!(!SqlDialect::capabilities(&dialect).exact_row_counts);
        assert_eq!(
            dialect.update_statement("t", "a = 1", "id = 2"),
            "ALTER TABLE t UPDATE a = 1 WHERE id = 2"
        );
        assert_eq!(
            dialect.delete_statement("t", "id = 1"),
            "ALTER TABLE t DELETE WHERE id = 1"
        );
        assert!(dialect.insert_default_row("t").is_none());
        assert_eq!(
            dialect.key_probe("t", "id = 1"),
            "SELECT count() FROM (SELECT 1 FROM t WHERE id = 1 LIMIT 2)"
        );
        assert_eq!(dialect.count_all(), "count()");
        assert_eq!(
            dialect.row_value_after(
                &["`a`".to_owned(), "`b`".to_owned()],
                &["{p0:Int32}".to_owned(), "{p1:Int32}".to_owned()],
                KeysetDirection::After
            ),
            "(`a`, `b`) > ({p0:Int32}, {p1:Int32})"
        );
    }

    #[test]
    fn parse_type_classifies_through_the_server_type_parser() {
        let parsed = dialect().parse_type("Nullable(Decimal(18, 4))").expect("a type");

        assert_eq!(
            parsed.kind,
            ColumnKind::Decimal {
                precision: Some(18),
                scale: Some(4)
            }
        );
        assert_eq!(
            dialect().parse_type("UInt8").map(|parsed| parsed.kind),
            Ok(ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W8,
                signed: false
            }))
        );
    }

    #[test]
    fn parse_type_takes_a_datetime_with_a_time_zone() {
        let zoned = dialect().parse_type("DateTime('UTC')").expect("a type").kind;
        let plain = dialect().parse_type("DateTime").expect("a type").kind;

        assert!(
            matches!(
                zoned,
                ColumnKind::Timestamp {
                    fractional_digits: Some(0),
                    ..
                }
            ),
            "{zoned:?}"
        );
        assert_ne!(zoned, plain, "the time zone reaches the column kind");
        assert!(dialect().parse_type("Nullable(DateTime('Asia/Ho_Chi_Minh'))").is_ok());
    }

    #[test]
    fn history_withholds_statements_that_carry_credentials() {
        for sql in [
            "CREATE USER u IDENTIFIED WITH sha256_password BY 'p'",
            "SELECT * FROM mysql('h','d','t','u','p')",
            "CREATE TABLE t ENGINE = PostgreSQL('h','d','t','u','p')",
            "SELECT * FROM remoteSecure('h', d.t, 'u', 'p')",
            "CREATE NAMED COLLECTION c AS password = 'p'",
            "SELECT * FROM deltaLake('url', 'key', 'secret')",
            "CREATE TABLE q (m String) ENGINE = Kafka SETTINGS kafka_sasl_password = 'p'",
            "BACKUP TABLE t TO Disk('backups', 'b.zip') SETTINGS password = 'x'",
            "RESTORE TABLE t FROM Disk('backups', 'b.zip') SETTINGS password = 'x'",
            "SELECT * FROM url('http://u:p@h/f.csv', CSV)",
            "CREATE TABLE t (id Int32) ENGINE = URL('http://u:p@h/f.csv', CSV)",
            "SELECT * FROM urlCluster('c', 'http://u:p@h/f.csv', CSV)",
            "SELECT * FROM ytsaurus('http://h:80', '//tmp/t', 'oauth-token', 'JSONEachRow')",
            "SELECT * FROM odbc('DSN=d;UID=u;PWD=p', 't')",
            "SELECT * FROM jdbc('jdbc:mysql://h/?user=u&password=p', 's', 't')",
            "SELECT encrypt('aes-256-gcm', 'text', 'key', 'iv')",
            "SELECT decrypt('aes-256-gcm', secret, 'key', 'iv') FROM t",
            "SELECT tryDecrypt('aes-256-gcm', secret, 'key', 'iv') FROM t",
            "SELECT aes_encrypt_mysql('aes-256-ecb', 'text', 'key')",
            "SELECT aes_decrypt_mysql('aes-256-ecb', secret, 'key') FROM t",
            "SELECT a.id FROM a JOIN b ON decrypt('aes-256-gcm', b.v, 'key', 'iv') = a.v",
        ] {
            assert_eq!(
                dialect().history_recording(sql),
                HistoryRecording::Withhold(tablepro_core::sql_syntax::WithholdReason::CredentialStatement),
                "{sql}"
            );
        }
    }

    #[test]
    fn history_records_plain_statements_as_they_are() {
        assert_eq!(
            tablepro_test_support::history_cases::unrecorded_plain_statements(&dialect()),
            Vec::<&str>::new()
        );
        for sql in [
            "SELECT url, domain(url) FROM visits",
            "CREATE TABLE url (id Int32) ENGINE = Memory",
            "BACKUP TABLE t TO Disk('backups', 'b.zip')",
            "SELECT encrypt, decrypt FROM settings",
            "CREATE TABLE encrypt (id Int32) ENGINE = Memory",
        ] {
            assert_eq!(dialect().history_recording(sql), HistoryRecording::Record, "{sql}");
        }
    }
}
