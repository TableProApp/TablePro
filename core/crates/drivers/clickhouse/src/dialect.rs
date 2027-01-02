use chrono::{Datelike, Timelike};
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
use tablepro_core::edit::{ArrayTextDialect, CellExpression, EditParseError, MomentKind, read_only_reason};
use tablepro_core::export::value_to_text;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart, TableRef};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::statement::{BoundParam, ParamType};
use tablepro_core::value::{Temporal, UndecodableReason, Value};

use crate::array_text::{array_text, float_array_json, float_json, read_array};
use crate::cell_seed::CellPlan;
use crate::clickhouse_type::{ClickHouseType, HeldRange};
use crate::instant_key::{InstantKey, reads_as};
use crate::nested_text::{float_json as nested_float_json, server_text};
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
                if let Some((sql, text)) = text_param(ordinal, &value, column)? {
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

    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError> {
        let written = with_fraction(value, column);
        let value = written.as_ref().unwrap_or(value);
        // Before 26.7 the server reads some floats in SQL as the one next to them, as `1.66`.
        let floats = match self.version() < (26, 7) {
            true => FloatSql::Json,
            false => FloatSql::Plain,
        };
        // One call for the whole array: one for each element makes the file four times as large, and -0 lost its
        // sign beside them (measured on 26.3).
        if let (FloatSql::Json, Value::Array(elements), Some(type_sql)) = (floats, value, float_array_type(column))
            && let Ok(json) = float_array_json(elements)
        {
            return Ok(format!("JSONExtract({}, {})", quoted(&json), quoted(type_sql)));
        }
        literal_with(value, floats)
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

    fn refuse_misfit(&self, value: &Value, column: &ColumnType) -> Result<(), EditParseError> {
        match HeldRange::of(&column.name, self.version()) {
            Some(range) if !range.holds(value) => Err(EditParseError::DateOutOfRange),
            _ => Ok(()),
        }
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
    fn edits_arrays_of(&self, element: &ColumnKind) -> bool {
        match element {
            ColumnKind::Array { element } => self.edits_arrays_of(element),
            ColumnKind::Other => false,
            element => read_only_reason(element).is_none(),
        }
    }

    fn format_array(&self, elements: &[Value], _column: &ColumnType) -> Result<String, UndecodableReason> {
        array_text(elements).map_err(|_| UndecodableReason::UnsupportedType)
    }

    fn read_array(&self, text: &str, column: &ColumnType) -> Result<Value, EditParseError> {
        read_array(text, column)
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

// The server reads a whole second as 1970 where its zone, west of UTC, is already in the next UTC year: 26.3 on
// 2299-12-31, and a typed parameter on 9999-12-31 in 26.8. With a fraction it stores the time as written.
fn with_fraction(value: &Value, column: &ColumnType) -> Option<Value> {
    let mut kind = &column.kind;
    while let ColumnKind::Array { element } = kind {
        kind = element;
    }
    let has_fraction = matches!(kind, ColumnKind::Timestamp { fractional_digits: Some(digits), .. } if *digits > 0);
    (has_fraction && ends_in_next_utc_year(value)).then(|| fractioned(value))
}

fn ends_in_next_utc_year(value: &Value) -> bool {
    match value {
        Value::Array(elements) => elements.iter().any(ends_in_next_utc_year),
        Value::Timestamp(Temporal::Finite(stamp)) => {
            stamp.nanosecond() == 0 && stamp.ordinal() == 365 && [2299, 9999].contains(&stamp.year())
        }
        _ => false,
    }
}

fn fractioned(value: &Value) -> Value {
    match value {
        Value::Array(elements) => Value::Array(elements.iter().map(fractioned).collect()),
        Value::Timestamp(Temporal::Finite(stamp)) if ends_in_next_utc_year(value) => {
            Value::Text(stamp.format("%Y-%m-%d %H:%M:%S.0").to_string())
        }
        other => other.clone(),
    }
}

// For a float, an array, a Map or a Tuple. As a parameter of the type itself, a float can be rounded, an array takes no
// quoted number and a Map no JSON.
fn text_param(ordinal: usize, value: &Value, column: &ColumnInfo) -> Result<Option<(String, String)>, BindError> {
    let marker = format!("{{{}:String}}", param_name(ordinal));
    let written = with_fraction(value, &column.column_type);
    if let Some(Value::Text(text)) = written {
        return Ok(Some((
            format!("{{{}:{}}}", param_name(ordinal), bind_type(column)?),
            text,
        )));
    }
    let value = written.as_ref().unwrap_or(value);
    let other = match value {
        Value::Float32(_) | Value::Float64(_) => {
            let Some(type_sql) = json_float_type(column)? else {
                return Ok(None);
            };
            let sql = format!("JSONExtract({marker}, {})", quoted(&type_sql));
            return Ok(float_json(value).map(|text| (sql, text)));
        }
        Value::Array(elements) => {
            let (function, type_sql, text) = match json_float_type(column)? {
                Some(type_sql) => ("JSONExtract", type_sql, float_array_json(elements)),
                None => ("CAST", bind_type(column)?, array_text(elements)),
            };
            let sql = format!("{function}({marker}, {})", quoted(&type_sql));
            let text = text.map_err(|found| BindError::Unrepresentable {
                expected: "an array element with a text form",
                found,
            })?;
            return Ok(Some((sql, text)));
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
        if let Some(json) = nested_float_json(&other.type_name, &text) {
            return Ok(Some((format!("JSONExtract({marker}, {})", quoted(&type_sql)), json)));
        }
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

// Before 26.7 a parameter or a cast reads some floats as the one next to them, as `1.66`. JSONExtract reads all but a BFloat16.
fn json_float_type(column: &ColumnInfo) -> Result<Option<String>, BindError> {
    if !holds_floats(&column.column_type.kind) {
        return Ok(None);
    }
    Ok(Some(bind_type(column)?).filter(|type_sql| !type_sql.contains("BFloat16")))
}

fn float_array_type(column: &ColumnType) -> Option<&str> {
    let type_sql = column.catalog.as_ref()?.cast_target.as_sql();
    let is_float_array = matches!(column.kind, ColumnKind::Array { .. }) && holds_floats(&column.kind);
    (is_float_array && !type_sql.contains("BFloat16")).then_some(type_sql)
}

fn holds_floats(kind: &ColumnKind) -> bool {
    match kind {
        ColumnKind::Array { element } => holds_floats(element),
        kind => matches!(kind, ColumnKind::Float(_)),
    }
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

#[derive(Clone, Copy)]
enum FloatSql {
    Plain,
    Json,
}

pub(crate) fn literal(value: &Value) -> Result<String, LiteralError> {
    literal_with(value, FloatSql::Plain)
}

fn literal_with(value: &Value, floats: FloatSql) -> Result<String, LiteralError> {
    Ok(match value {
        Value::Null => "NULL".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Int32(int) => int.to_string(),
        Value::Int(int) => int.to_string(),
        Value::UInt(int) => int.to_string(),
        Value::WideInt(int) => int.to_string(),
        Value::Float32(float) => float_sql(f64::from(*float), float.to_string(), value, "Float32", floats),
        Value::Float64(float) => float_sql(*float, float.to_string(), value, "Float64", floats),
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
            let items = values
                .iter()
                .map(|value| literal_with(value, floats))
                .collect::<Result<Vec<_>, _>>()?;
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
        Value::Other(other) if is_raw(&other.type_name) => {
            let text = server_text(&other.type_name, &other.text);
            let json = match (&text, floats) {
                (Some(text), FloatSql::Json) => nested_float_json(&other.type_name, text),
                (Some(_), FloatSql::Plain) => None,
                (None, _) => Some(other.text.clone()),
            };
            match (json, text) {
                (None, Some(text)) => cast_one(&literal(&Value::Text(format!("[{text}]")))?, &other.type_name),
                (json, _) => format!(
                    "JSONExtract({}, {})",
                    quoted(&json.unwrap_or_default()),
                    quoted(&other.type_name)
                ),
            }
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

// A whole number is read exactly either way.
fn float_sql(wide: f64, plain: String, value: &Value, type_name: &str, floats: FloatSql) -> String {
    let is_whole = wide.fract() == 0.0 && wide.abs() < 1e15;
    match (float_literal(wide), floats, float_json(value)) {
        (Some(word), _, _) => word,
        (None, FloatSql::Json, Some(json)) if !is_whole => format!("JSONExtract('{json}', '{type_name}')"),
        _ => plain,
    }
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

    // Measured on 26.8: in New York, 9999-12-31 23:59:59 in a DateTime64(3) parameter was stored as 1978.
    #[test]
    fn a_whole_second_on_the_last_day_is_written_with_a_fraction() {
        let stamp = |year, second_fraction| {
            let day = chrono::NaiveDate::from_ymd_opt(year, 12, 31).expect("a day");
            Value::Timestamp(Temporal::Finite(
                day.and_hms_milli_opt(23, 59, 59, second_fraction).expect("a time"),
            ))
        };
        let bound = |value: Value, type_text: &str| {
            let placeholder = bind(0, value, type_text).expect("a time");
            (placeholder.sql, placeholder.param.expect("a parameter").value().clone())
        };
        let text = |text: &str| Value::Text(text.to_owned());
        let marker = "{p0:DateTime64(3, 'America/New_York')}".to_owned();
        for type_text in [
            "DateTime64(3, 'America/New_York')",
            "Nullable(DateTime64(3, 'America/New_York'))",
        ] {
            for year in [2299, 9999] {
                assert_eq!(
                    bound(stamp(year, 0), type_text),
                    (marker.clone(), text(&format!("{year}-12-31 23:59:59.0")))
                );
            }
        }
        for (value, type_text) in [
            (stamp(9999, 999), "DateTime64(3)"),
            (stamp(2024, 0), "DateTime64(3)"),
            (stamp(9999, 0), "DateTime64(0)"),
        ] {
            assert_eq!(bound(value.clone(), type_text).1, value, "{type_text}");
        }
        let times = Value::Array(vec![stamp(2299, 0), Value::Null, stamp(2024, 0)]);
        assert_eq!(
            bound(times.clone(), "Array(Nullable(DateTime64(3)))").1,
            text("['2299-12-31 23:59:59.0', NULL, '2024-12-31 23:59:59']")
        );
        let column = column("Array(Nullable(DateTime64(3)))").column_type;
        assert_eq!(
            SqlDialect::literal(&dialect(), &times, &column).expect("a literal"),
            "['2299-12-31 23:59:59.0', NULL, '2024-12-31 23:59:59']"
        );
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
    fn a_float_binds_as_json() {
        for (value, type_name, text) in [
            (Value::Float64(1e23), "Float64", "1e23"),
            (Value::Float64(-0.0), "Float64", "-0.0"),
            (Value::Float64(f64::NAN), "Float64", "\"nan\""),
            (Value::Float32(0.1), "Float32", "0.1"),
        ] {
            for type_text in [type_name.to_owned(), format!("LowCardinality(Nullable({type_name}))")] {
                let bound = bind(1, value.clone(), &type_text).expect("a float");
                assert_eq!(bound.sql, format!("JSONExtract({{p1:String}}, '{type_name}')"));
                assert_eq!(
                    bound.param.map(|param| param.value().clone()),
                    Some(Value::Text(text.to_owned()))
                );
            }
        }
        let short = bind(1, Value::Float32(0.5), "BFloat16").expect("a float");
        assert_eq!(short.sql, "{p1:BFloat16}");
        assert!(matches!(
            bind(1, Value::Float64(0.5), "Int32"),
            Err(BindError::ValueTypeMismatch { .. })
        ));
    }

    #[test]
    fn an_array_of_floats_binds_as_json() {
        let floats = [f64::NAN, f64::NEG_INFINITY, -0.0, 1e23].map(Value::Float64);
        let nested = Value::Array(vec![Value::Array(floats.to_vec()), Value::Array(vec![Value::Null])]);
        let bound = bind(1, nested, "Array(Array(Nullable(Float64)))").expect("an array");

        assert_eq!(bound.sql, "JSONExtract({p1:String}, 'Array(Array(Nullable(Float64)))')");
        assert_eq!(
            bound.param.map(|param| param.value().clone()),
            Some(Value::Text(r#"[["nan", "-inf", -0.0, 1e23], [null]]"#.to_owned()))
        );

        let short = bind(1, Value::Array(vec![Value::Float32(0.5)]), "Array(BFloat16)").expect("an array");
        assert_eq!(short.sql, "CAST({p1:String}, 'Array(BFloat16)')");
    }

    #[test]
    fn an_array_opens_where_its_elements_do() {
        use tablepro_core::edit::{EditText, edit_text_with, read_only_reason_for};

        let dialect = dialect();
        let opens = |type_name: &str| {
            let kind = column(type_name).column_type.kind;
            read_only_reason_for(&kind, Some(&dialect)).is_none()
        };
        for type_name in ["Array(String)", "Array(Array(Nullable(Int8)))", "Array(Enum8('a' = 1))"] {
            assert!(opens(type_name), "{type_name}");
        }
        for type_name in [
            "Array(Map(String, UInt8))",
            "Array(Array(Tuple(UInt8, String)))",
            "Array(Tuple(a UInt8))",
            "Array(Variant(Date, String))",
            "Array(Dynamic)",
            "Array(JSON)",
            "Array(Point)",
        ] {
            assert!(!opens(type_name), "{type_name}");
        }

        let binary = Value::Array(vec![Value::Bytes(vec![0xff])]);
        assert!(matches!(
            edit_text_with(&binary, &column("Array(String)").column_type, Some(&dialect)),
            EditText::ReadOnly(_)
        ));
    }

    #[test]
    fn an_edited_array_is_typed_or_pasted_as_json() {
        use tablepro_core::edit::{CellInput, EditContext, parse_edit_text_with};

        let tags = column("Array(Nullable(String))");
        let expected = Value::Array(vec![Value::Text("a,b".to_owned()), Value::Null]);
        for typed in ["['a,b', NULL]", r#"["a,b",null]"#] {
            assert_eq!(
                parse_edit_text_with(typed, &tags, EditContext::InsertDraft, None, Some(&dialect())),
                Ok(CellInput::Value(expected.clone())),
                "{typed}"
            );
        }
        let bytes = column("Array(UInt8)");
        assert!(
            parse_edit_text_with(r#"["300"]"#, &bytes, EditContext::InsertDraft, None, Some(&dialect())).is_err(),
            "the server would store 44"
        );
    }

    #[test]
    fn a_date_the_server_would_move_is_refused() {
        use tablepro_core::edit::{EditContext, parse_edit_text_with};

        let read = |type_name: &str, minor, text: &str| {
            let dialect = ClickHouseDialect { major: 26, minor };
            parse_edit_text_with(text, &column(type_name), EditContext::UpdateRow, None, Some(&dialect)).map(drop)
        };
        for (type_name, held, moved) in [
            ("Date", ["1970-01-01", "2149-06-06"], ["1969-12-31", "2149-06-07"]),
            (
                "Nullable(Date)",
                ["1970-01-01", "2149-06-06"],
                ["1960-01-01", "infinity"],
            ),
            (
                "DateTime('UTC')",
                ["1970-01-01 00:00:00", "2106-02-07 06:28:15"],
                ["1969-12-31 23:59:59", "2106-02-07 06:28:16"],
            ),
            (
                "Nullable(DateTime('America/New_York'))",
                ["1969-12-31 19:00:00", "2106-02-07 01:28:15"],
                ["1969-12-31 18:59:59", "2106-02-07 01:28:16"],
            ),
            (
                "DateTime('Asia/Tokyo')",
                ["1970-01-01 09:00:00", "2106-02-07 15:28:15"],
                ["1970-01-01 08:59:59", "2106-02-07 15:28:16"],
            ),
            (
                "DateTime",
                ["1969-12-31 12:00:00", "2106-02-07 20:28:15"],
                ["1969-12-30 23:59:59", "2106-02-08 00:00:00"],
            ),
            (
                "LowCardinality(Date32)",
                ["1900-01-01", "2299-12-31"],
                ["1899-12-31", "2300-01-01"],
            ),
            (
                "DateTime64(3, 'America/New_York')",
                ["1900-01-01 00:00:00", "2299-12-31 23:59:59.999"],
                ["1899-12-31 23:59:59", "300000-01-01 00:00:00"],
            ),
            (
                "Array(DateTime('Asia/Tokyo'))",
                ["['1970-01-01 09:00:00']", "['2106-02-07 15:28:15']"],
                ["['1970-01-01 00:00:00']", "['2106-02-07 15:28:16']"],
            ),
            (
                "Array(Date)",
                ["['1970-01-01']", "[]"],
                ["['2024-01-01', '1960-01-01']", r#"["1960-01-01"]"#],
            ),
        ] {
            for text in held {
                assert_eq!(read(type_name, 3, text), Ok(()), "{type_name} {text}");
            }
            for text in moved {
                assert_eq!(
                    read(type_name, 3, text),
                    Err(EditParseError::DateOutOfRange),
                    "{type_name} {text}"
                );
            }
        }
        assert_eq!(read("DateTime64(3)", 7, "0001-01-01 00:00:00"), Ok(()));
        assert!(read("DateTime64(3)", 7, "0000-12-31 00:00:00").is_err());
        assert_eq!(read("Date32", 8, "0000-01-01"), Ok(()));
        assert!(read("Date32", 7, "1800-01-01").is_err());
        assert_eq!(read("Date32", 8, "1800-01-01"), Ok(()));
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

    // Measured on 26.3: `1.66` in SQL is stored as 1.6600000000000001.
    #[test]
    fn a_float_literal_is_exact_on_a_server_that_rounds_one() {
        let written = |version: (u32, u32), value: Value| {
            let info = ServerInfo::new("ClickHouse", "", version.0, version.1, 0);
            SqlDialect::literal(
                &ClickHouseDialect::new(&info),
                &value,
                &ClickHouseType::parse("Array(Nullable(Float64))").column_type,
            )
            .expect("a literal")
        };
        let point = Value::Other(Box::new(tablepro_core::value::OtherValue {
            type_name: "Point".to_owned(),
            text: "[1.66,2]".to_owned(),
        }));
        for (value, exact, plain) in [
            (Value::Float64(1.66), "JSONExtract('1.66', 'Float64')", "1.66"),
            (
                Value::Float32(1e-20),
                "JSONExtract('1e-20', 'Float32')",
                "0.00000000000000000001",
            ),
            (Value::Float64(2.0), "2", "2"),
            (Value::Float64(f64::NAN), "nan", "nan"),
            (
                Value::Array(vec![
                    Value::Float64(1.66),
                    Value::Float64(5e9),
                    Value::Null,
                    Value::Float64(-0.0),
                    Value::Float64(f64::NAN),
                ]),
                r#"JSONExtract('[1.66, 5000000000.0, null, -0.0, "nan"]', 'Array(Nullable(Float64))')"#,
                "[1.66, 5000000000, NULL, -0, nan]",
            ),
            (
                point,
                "JSONExtract('[1.66,2.0]', 'Point')",
                r"CAST('[(1.66,2)]', 'Array(Point)')[1]",
            ),
        ] {
            assert_eq!(written((26, 6), value.clone()), exact);
            assert_eq!(written((26, 7), value), plain);
        }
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
        assert_eq!(
            dialect.like_predicate("`a`", "{p0:String}", LikeForm::contains_ignoring_case()),
            "`a` ILIKE {p0:String}"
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
