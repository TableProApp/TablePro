use tablepro_core::ServerInfo;
use tablepro_core::admin::ActivityDialect;
use tablepro_core::column::{
    BoolStorage, ColumnInfo, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, SqlExpression,
    TemporalZone, TextLength,
};
use tablepro_core::ddl::DdlDialect;
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LikeCase, LikeForm,
    LiteralError, Placeholder, SqlDialect,
};
use tablepro_core::dump::DumpDialect;
use tablepro_core::edit::{CellExpression, MomentKind};
use tablepro_core::export::value_to_text;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::server_settings::ServerSettingsDialect;
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::statement::{BoundParam, ParamType};
use tablepro_core::value::{Temporal, Value};

use crate::catalog::{TypeFacts, column_type};
use crate::flavour::MySqlFlavour;

/// How MySQL and MariaDB spell the SQL the app generates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MySqlDialect {
    major: u32,
    minor: u32,
    patch: u32,
    flavour: MySqlFlavour,
}

impl MySqlDialect {
    pub fn new(flavour: MySqlFlavour, server: &ServerInfo) -> Self {
        Self {
            major: server.major,
            minor: server.minor,
            patch: server.patch,
            flavour,
        }
    }

    pub fn flavour(&self) -> MySqlFlavour {
        self.flavour
    }

    pub fn version(&self) -> (u32, u32, u32) {
        (self.major, self.minor, self.patch)
    }

    /// Whether this is MySQL at `version` or later. MariaDB numbers its
    /// releases on its own line, so no MySQL version gate applies to it.
    pub fn mysql_at_least(&self, version: (u32, u32, u32)) -> bool {
        self.flavour == MySqlFlavour::MySql && self.version() >= version
    }

    /// Indexes on expressions, and the STATISTICS column naming them,
    /// arrived in MySQL 8.0.13.
    pub fn has_functional_key_parts(&self) -> bool {
        self.mysql_at_least((8, 0, 13))
    }
}

pub(crate) fn quote(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

impl SqlDialect for MySqlDialect {
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::AsSchemas
    }

    fn capabilities(&self) -> DialectCapabilities {
        // CLIENT_FOUND_ROWS is on, so a MySQL/MariaDB UPDATE reports the
        // rows it matched, including ones it left unchanged. StarRocks
        // under-reports a primary-key write's affected count, so its saves
        // are confirmed by a COUNT(*) probe instead. A StarRocks INSERT on
        // a PRIMARY KEY table replaces a row whose key is taken, so a save
        // probes the key first; MySQL and MariaDB refuse a taken key.
        DialectCapabilities {
            exact_row_counts: !self.flavour().is_starrocks(),
            insert_conflict: match self.flavour().is_starrocks() {
                true => InsertConflict::ReplacedWhenKeyed,
                false => InsertConflict::Refused,
            },
        }
    }

    fn inlines_values(&self) -> bool {
        self.flavour().is_starrocks()
    }

    fn takes_parameters(&self, _sql: &str) -> bool {
        !self.flavour().is_starrocks()
    }

    fn grammar(&self) -> SqlGrammar {
        self.flavour.grammar()
    }

    fn cell_expressions(&self) -> &'static [CellExpression] {
        const MOMENT: &[MomentKind] = &[MomentKind::Timestamp];
        const DATE: &[MomentKind] = &[MomentKind::Date];
        const TIME: &[MomentKind] = &[MomentKind::Time];
        const EXPRESSIONS: &[CellExpression] = &[
            CellExpression::new(
                "NOW()",
                MOMENT,
                &["LOCALTIMESTAMP", "LOCALTIMESTAMP()", "LOCALTIME", "LOCALTIME()"],
            ),
            CellExpression::new("CURRENT_TIMESTAMP", MOMENT, &["CURRENT_TIMESTAMP()"]),
            // Not NOW(): it reads the clock as the row is written and ignores SET TIMESTAMP.
            CellExpression::new("SYSDATE()", MOMENT, &[]),
            CellExpression::new("UTC_TIMESTAMP()", MOMENT, &[]),
            CellExpression::new("CURDATE()", DATE, &["CURRENT_DATE", "CURRENT_DATE()"]),
            CellExpression::new("UTC_DATE()", DATE, &[]),
            CellExpression::new("CURTIME()", TIME, &["CURRENT_TIME", "CURRENT_TIME()"]),
            CellExpression::new("UTC_TIME()", TIME, &[]),
        ];
        EXPRESSIONS
    }

    fn update_sets_default(&self) -> bool {
        true
    }

    fn quote_identifier(&self, name: &str) -> String {
        quote(name)
    }

    fn placeholder(&self, _ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let param_type = match target {
            BindTarget::Pattern => ParamType::Text,
            BindTarget::EngineRowId(_) => {
                return Err(BindError::Unrepresentable {
                    expected: "a MySQL column",
                    found: "an engine row address",
                });
            }
            BindTarget::Column(column) => column_param_type(column),
        };
        let (value, param_type) = adapt(value, param_type)?;
        let marker = match param_type {
            ParamType::TimestampTz => crate::server_zone::TIMESTAMP_PLACEHOLDER,
            _ => "?",
        };
        Ok(Placeholder::bound(marker, BoundParam::new(value, param_type)?))
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        literal(value, self.flavour())
    }

    fn escape_like_text(&self, text: &str) -> String {
        // StarRocks takes no ESCAPE clause, so a pattern escapes its wildcards with the
        // default backslash. The string literal doubles each backslash again on the way out.
        let (escape, reserved) = match self.flavour.is_starrocks() {
            true => ('\\', ['\\', '%', '_']),
            false => ('!', ['!', '%', '_']),
        };
        let mut escaped = String::with_capacity(text.len());
        for character in text.chars() {
            if reserved.contains(&character) {
                escaped.push(escape);
            }
            escaped.push(character);
        }
        escaped
    }

    /// MySQL compares a document with a string as two JSON types, which
    /// are never equal. MariaDB keeps JSON as text and has no such cast.
    fn compared_marker(&self, column: &ColumnInfo, marker: String) -> String {
        match (self.flavour, &column.column_type.kind) {
            (MySqlFlavour::MySql, ColumnKind::Json { .. }) => format!("CAST({marker} AS JSON)"),
            _ => marker,
        }
    }

    /// LOWER() on both sides is what makes a match case-insensitive
    /// whatever the column's collation, `_bin` included.
    fn like_predicate(&self, column_sql: &str, pattern_sql: &str, form: LikeForm) -> String {
        let (left, right) = match form.case {
            LikeCase::Insensitive => (format!("LOWER({column_sql})"), format!("LOWER({pattern_sql})")),
            LikeCase::EngineDefault => (column_sql.to_owned(), pattern_sql.to_owned()),
        };
        let operator = match form.negated {
            true => "NOT LIKE",
            false => "LIKE",
        };
        match form.escaped && !self.flavour.is_starrocks() {
            true => format!("{left} {operator} {right} ESCAPE '!'"),
            false => format!("{left} {operator} {right}"),
        }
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

    fn engine_row_id(&self, _id: EngineRowId) -> Option<String> {
        None
    }

    fn engine_row_id_column(&self, _part: EngineRowIdPart) -> Option<String> {
        None
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        let parsed = parse_type(self.grammar(), text, MAX_TYPE_LEN)?;
        let spelled = catalog_spelling(&parsed.text);
        let declared = spelled.as_str();
        let data_type = data_type_of(declared);
        let args = arguments(declared);
        let first = args.first().copied();
        let lower = data_type.to_ascii_lowercase();
        let facts = TypeFacts {
            data_type: &data_type,
            column_type: declared,
            numeric_precision: match lower.as_str() {
                "decimal" | "numeric" | "fixed" | "bit" => first,
                _ => None,
            },
            numeric_scale: match lower.as_str() {
                "decimal" | "numeric" | "fixed" => Some(args.get(1).copied().unwrap_or(0)),
                _ => None,
            },
            datetime_precision: match lower.as_str() {
                "time" | "datetime" | "timestamp" => Some(first.unwrap_or(0)),
                _ => None,
            },
            character_maximum_length: match lower.as_str() {
                "char" | "varchar" | "binary" | "varbinary" => first,
                _ => None,
            },
            has_character_set: true,
            // A typed type is never information_schema's "bigint unsigned" spelling, and LARGEINT has its own arm.
            is_starrocks: false,
        };
        Ok(column_type(&facts))
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        let parsed = parse_expression(self.grammar(), text, MAX_EXPRESSION_LEN)?;
        Ok(SqlExpression::from_catalog_text(parsed.text))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        self.grammar().history_recording(sql)
    }

    fn ddl(&self) -> Option<&dyn DdlDialect> {
        // StarRocks structure is OLAP-shaped (DISTRIBUTED BY, table models),
        // so the MySQL ALTER grammar does not edit it. The structure tab
        // stays read-only until StarRocks has its own DDL.
        match self.flavour().is_starrocks() {
            true => None,
            false => Some(self),
        }
    }

    fn activity(&self) -> Option<&dyn ActivityDialect> {
        // StarRocks has no information_schema.PROCESSLIST to read sessions from.
        match self.flavour().is_starrocks() {
            true => None,
            false => Some(self),
        }
    }

    fn settings(&self) -> Option<&dyn ServerSettingsDialect> {
        // StarRocks refuses SHOW over the prepared protocol and has no Server Dashboard in the apps.
        match self.flavour().is_starrocks() {
            true => None,
            false => Some(self),
        }
    }

    fn dump(&self) -> Option<&dyn DumpDialect> {
        Some(self)
    }

    fn insert_default_row(&self, table_sql: &str) -> Option<String> {
        Some(format!("INSERT INTO {table_sql} () VALUES ()"))
    }
}

/// A typed type as COLUMN_TYPE would spell it, so it classifies as the
/// catalogue's does: no space before the parentheses, and the standard
/// names of CHAR and VARCHAR in MySQL's own words. A national spelling
/// stays as typed, since it takes no CHARACTER SET.
fn catalog_spelling(typed: &str) -> String {
    let typed = typed.trim();
    let (head, arguments) = typed.split_at(typed.find('(').unwrap_or(typed.len()));
    let words: Vec<&str> = head.split_whitespace().collect();
    let is = |index: usize, word: &str| words.get(index).is_some_and(|found| found.eq_ignore_ascii_case(word));
    let (name, rest) = if (is(0, "character") || is(0, "char")) && is(1, "varying") {
        ("varchar", words.get(2..).unwrap_or_default())
    } else if is(0, "character") {
        ("char", words.get(1..).unwrap_or_default())
    } else {
        return format!("{}{arguments}", head.trim_end());
    };
    let name = std::iter::once(name)
        .chain(rest.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");
    format!("{name}{arguments}")
}

/// The type's leading name, as DATA_TYPE would spell it.
fn data_type_of(declared: &str) -> String {
    let lower = declared.trim().to_ascii_lowercase();
    if lower.starts_with("double precision") {
        return "double precision".to_owned();
    }
    lower
        .chars()
        .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect()
}

/// The numbers inside the type's parentheses, where they are numbers.
fn arguments(declared: &str) -> Vec<u64> {
    let Some((_, inner)) = declared.split_once('(') else {
        return Vec::new();
    };
    let inner = inner.split(')').next().unwrap_or_default();
    inner
        .split(',')
        .map_while(|part| part.trim().parse::<u64>().ok())
        .collect()
}

/// The parameter type a column takes. Only BIGINT UNSIGNED runs past
/// `i64`, so only it binds unsigned.
fn column_param_type(column: &ColumnInfo) -> ParamType {
    let column_type = &column.column_type;
    match &column_type.kind {
        ColumnKind::Bool(BoolStorage::Native) => ParamType::Bool,
        ColumnKind::Bool(BoolStorage::Integer) => ParamType::Int64,
        ColumnKind::Integer(kind) => integer_param_type(*kind),
        ColumnKind::Decimal { .. } | ColumnKind::Money { .. } => ParamType::Decimal,
        ColumnKind::Float(FloatWidth::F32) => ParamType::Float32,
        ColumnKind::Float(FloatWidth::F64) => ParamType::Float64,
        ColumnKind::Text {
            length: TextLength::Fixed(_),
        } => ParamType::FixedText,
        ColumnKind::Text { .. } | ColumnKind::Enum { .. } => ParamType::Text,
        ColumnKind::Bytes { .. } | ColumnKind::Spatial => ParamType::Bytes,
        ColumnKind::Uuid => ParamType::Uuid,
        ColumnKind::Json { binary: false } => ParamType::Json,
        ColumnKind::Json { binary: true } => ParamType::JsonBinary,
        ColumnKind::Date => ParamType::Date,
        ColumnKind::Time { with_offset: false, .. } => ParamType::Time,
        ColumnKind::Time { with_offset: true, .. } => ParamType::TimeTz,
        // The instant binds as its UTC wall time, which the placeholder
        // converts to whatever zone the session is in.
        ColumnKind::Timestamp {
            zone: TemporalZone::Offset,
            ..
        } => ParamType::TimestampTz,
        ColumnKind::Timestamp { .. } => ParamType::Timestamp,
        ColumnKind::Interval(_) => ParamType::Interval,
        ColumnKind::BitString { .. } => ParamType::UInt64,
        ColumnKind::Network(_)
        | ColumnKind::Xml
        | ColumnKind::Variant
        | ColumnKind::Composite
        | ColumnKind::Array { .. }
        | ColumnKind::Other => match &column_type.catalog {
            Some(catalog) => ParamType::ServerText(catalog.cast_target.clone()),
            None => ParamType::Text,
        },
    }
}

fn integer_param_type(kind: IntegerKind) -> ParamType {
    match (kind.width, kind.signed) {
        (IntegerWidth::W64 | IntegerWidth::W128 | IntegerWidth::W256, false) => ParamType::UInt64,
        (IntegerWidth::W8 | IntegerWidth::W16, true) | (IntegerWidth::W8, false) => ParamType::Int16,
        (IntegerWidth::W24 | IntegerWidth::W32, true) | (IntegerWidth::W16 | IntegerWidth::W24, false) => {
            ParamType::Int32
        }
        _ => ParamType::Int64,
    }
}

/// Values the grid holds in a form the column's own parameter does not
/// take: a BIT read back as bits binds as the number they spell, a value
/// kept as the server's text (a zero date) goes back as that text, and a
/// non-negative integer fits an unsigned column.
fn adapt(value: Value, param_type: ParamType) -> Result<(Value, ParamType), BindError> {
    Ok(match (value, param_type) {
        (Value::Bits(bits), ParamType::UInt64) => match bits.to_u64() {
            Some(number) => (Value::UInt(number), ParamType::UInt64),
            None => {
                return Err(BindError::Unrepresentable {
                    expected: "BIT(64) or narrower",
                    found: "a longer bit string",
                });
            }
        },
        (Value::Int(number), ParamType::UInt64) if number >= 0 => {
            (Value::UInt(number.unsigned_abs()), ParamType::UInt64)
        }
        (Value::Int32(number), ParamType::UInt64) if number >= 0 => {
            (Value::UInt(u64::from(number.unsigned_abs())), ParamType::UInt64)
        }
        (Value::Other(other), _) => (Value::Text(other.text), ParamType::Text),
        (value, param_type) => (value, param_type),
    })
}

fn literal(value: &Value, flavour: MySqlFlavour) -> Result<String, LiteralError> {
    Ok(match value {
        Value::Null => "NULL".to_owned(),
        Value::Bool(flag) => match flag {
            true => "TRUE".to_owned(),
            false => "FALSE".to_owned(),
        },
        Value::Int32(integer) => integer.to_string(),
        Value::Int(integer) => integer.to_string(),
        Value::UInt(integer) => integer.to_string(),
        Value::WideInt(integer) => integer.to_string(),
        Value::Float32(float) if float.is_finite() => float.to_string(),
        Value::Float64(float) if float.is_finite() => double_literal(*float),
        Value::Decimal(decimal) if decimal.is_finite() => decimal.to_string(),
        Value::Bytes(bytes) => format!("X'{}'", tablepro_core::hex::encode_lower(bytes)),
        Value::Bits(bits) => format!("b'{bits}'"),
        Value::Date(Temporal::Finite(date)) => format!("'{}'", date.format("%Y-%m-%d")),
        Value::Timestamp(Temporal::Finite(stamp)) => format!("'{}'", stamp.format("%Y-%m-%d %H:%M:%S%.6f")),
        Value::Time(time) => format!("'{}'", time.format(Some(6))),
        // An offset literal is mis-converted into TIMESTAMP for fractions
        // of .5 or more (MySQL bug #118011), and named zones need the
        // time zone tables loaded. FROM_UNIXTIME gives the instant in
        // whatever zone the session that runs the SQL is in.
        Value::TimestampTz(Temporal::Finite(stamp)) => {
            let instant = stamp.utc().and_utc();
            let seconds = instant.timestamp();
            if seconds < 0 {
                return Err(LiteralError::Unrepresentable {
                    found: "a TIMESTAMP before 1970",
                });
            }
            format!("FROM_UNIXTIME({seconds}.{:06})", instant.timestamp_subsec_micros())
        }
        Value::Undecodable(undecodable) => {
            return Err(LiteralError::Undecodable {
                reason: format!("{:?}", undecodable.reason),
            });
        }
        Value::Float32(_)
        | Value::Float64(_)
        | Value::Decimal(_)
        | Value::Date(_)
        | Value::Timestamp(_)
        | Value::TimestampTz(_)
        | Value::Array(_) => {
            return Err(LiteralError::Unrepresentable {
                found: value.variant_name(),
            });
        }
        other => match value_to_text(other) {
            Some(text) => string_literal(&text, flavour),
            None => {
                return Err(LiteralError::Unrepresentable {
                    found: other.variant_name(),
                });
            }
        },
    })
}

/// A number written without an exponent is a DECIMAL, which holds 65 digits
/// and no negative zero, so a DOUBLE past what it keeps goes with one.
fn double_literal(float: f64) -> String {
    let positive_zero = float.to_bits() == 0;
    match positive_zero || (1e-5..1e16).contains(&float.abs()) {
        true => float.to_string(),
        false => format!("{float:e}"),
    }
}

/// A string literal that reads the same under any sql_mode. On MySQL and
/// MariaDB a backslash is an escape unless NO_BACKSLASH_ESCAPES is set, and
/// a control character may not survive a copy, so text holding either goes
/// as the hex of its UTF-8 bytes.
fn string_literal(text: &str, flavour: MySqlFlavour) -> String {
    if flavour.is_starrocks() {
        return starrocks_string_literal(text);
    }
    if text
        .chars()
        .any(|character| character == '\\' || character.is_control())
    {
        return format!("_utf8mb4 X'{}'", tablepro_core::hex::encode_lower(text.as_bytes()));
    }
    format!("'{}'", text.replace('\'', "''"))
}

/// StarRocks keeps backslash escapes in a string whatever sql_mode says
/// (measured: NO_BACKSLASH_ESCAPES forced on, `\\` still read as one), so a
/// quoted string with the escaping the Mac driver uses round-trips text and
/// casts to JSON. A plain `X'..'` can't: the server refuses VARBINARY to JSON.
pub(crate) fn starrocks_string_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("''"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            '\u{08}' => out.push_str("\\b"),
            _ => out.push(character),
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, NaiveDate};
    use tablepro_core::column::{CatalogType, ColumnDefault, ReadForm, SqlTypeExpr};
    use tablepro_core::value::{BitString, OffsetTimestamp};

    use super::*;

    // These cover the MySQL flavour; StarRocks has its own round-trip test against a live server.
    fn literal(value: &Value) -> Result<String, LiteralError> {
        super::literal(value, MySqlFlavour::MySql)
    }

    fn dialect(flavour: MySqlFlavour) -> MySqlDialect {
        MySqlDialect::new(flavour, &ServerInfo::new(flavour.product(), "8.4.3", 8, 4, 3))
    }

    #[test]
    fn only_starrocks_inlines_and_distrusts_counts() {
        for flavour in [MySqlFlavour::MySql, MySqlFlavour::MariaDb] {
            assert!(!dialect(flavour).inlines_values(), "{flavour:?} inlines");
            assert!(dialect(flavour).takes_parameters(""), "{flavour:?} takes no parameters");
            assert!(
                SqlDialect::capabilities(&dialect(flavour)).exact_row_counts,
                "{flavour:?} distrusts counts"
            );
        }
        let starrocks = dialect(MySqlFlavour::StarRocks);
        assert!(starrocks.inlines_values());
        assert!(!starrocks.takes_parameters(""));
        assert!(!SqlDialect::capabilities(&starrocks).exact_row_counts);
    }

    // The editor reads a typed type by its name, not by information_schema's spelling: LARGEINT is a signed
    // 128-bit integer, and a typed BIGINT UNSIGNED stays an unsigned 64-bit one, never reread as LARGEINT.
    #[test]
    fn a_typed_largeint_is_128_bit_and_a_typed_bigint_unsigned_stays_unsigned() {
        let starrocks = dialect(MySqlFlavour::StarRocks);
        assert_eq!(
            SqlDialect::parse_type(&starrocks, "LARGEINT").expect("largeint").kind,
            ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W128,
                signed: true
            })
        );
        assert_eq!(
            SqlDialect::parse_type(&starrocks, "BIGINT UNSIGNED")
                .expect("bigint unsigned")
                .kind,
            ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W64,
                signed: false
            })
        );
    }

    // StarRocks sends each value inlined as a literal and binds none, since the text protocol carries no parameters.
    #[test]
    fn a_starrocks_insert_inlines_the_value_it_sends() {
        let columns = [column(ColumnKind::Text {
            length: TextLength::Unbounded,
        })];
        let cells = [tablepro_core::edit::CellInput::Value(Value::Text("o'brien".to_owned()))];
        let insert = |flavour| {
            tablepro_core::dml::build_insert(
                &dialect(flavour),
                &tablepro_core::meta::TableRef::unqualified("t"),
                &columns,
                &cells,
            )
            .expect("insert")
        };

        let starrocks = insert(MySqlFlavour::StarRocks);
        assert!(starrocks.sql().contains("'o''brien'"), "{}", starrocks.sql());
        assert!(!starrocks.sql().contains('?'), "{}", starrocks.sql());
        assert!(starrocks.params().is_empty());

        let mysql = insert(MySqlFlavour::MySql);
        assert!(mysql.sql().contains('?'), "{}", mysql.sql());
        assert_eq!(mysql.params().len(), 1);
    }

    #[test]
    fn starrocks_quotes_text_with_backslash_escapes() {
        // A quoted string, backslash-escaped: X'..' would refuse a JSON target.
        assert_eq!(
            super::literal(&Value::Text("abc\\".to_owned()), MySqlFlavour::StarRocks),
            Ok("'abc\\\\'".to_owned())
        );
        assert_eq!(
            super::literal(&Value::Text("line\nbreak".to_owned()), MySqlFlavour::StarRocks),
            Ok("'line\\nbreak'".to_owned())
        );
        assert_eq!(
            super::literal(&Value::Text("it's".to_owned()), MySqlFlavour::StarRocks),
            Ok("'it''s'".to_owned())
        );
        assert_eq!(
            super::literal(&Value::Text("say \\\"hi\\\"".to_owned()), MySqlFlavour::StarRocks),
            Ok("'say \\\\\"hi\\\\\"'".to_owned())
        );
    }

    /// MySQL and MariaDB read a backslash in a string as an escape
    /// unless NO_BACKSLASH_ESCAPES is set, so a value that ends in one
    /// would close the string early.
    #[test]
    fn an_in_clause_keeps_a_backslash_inside_its_value() {
        let values = [
            Value::Text("\\') OR 1=1 -- ".to_owned()),
            Value::Text("plain".to_owned()),
            Value::Float32(0.1),
        ];

        for flavour in [MySqlFlavour::MySql, MySqlFlavour::MariaDb] {
            let clause =
                tablepro_core::export::render_in_clause(&dialect(flavour), &ColumnType::untyped_text("text"), &values)
                    .expect("the list");

            assert_eq!(
                clause.sql,
                format!(
                    "(_utf8mb4 X'{}', 'plain', {})",
                    tablepro_core::hex::encode_lower("\\') OR 1=1 -- ".as_bytes()),
                    f64::from(0.1_f32)
                )
            );
        }
    }

    #[test]
    fn an_sql_export_quotes_with_backticks() {
        let columns = [tablepro_core::column::ResultColumn::new(
            "a`b",
            tablepro_core::column::ColumnType::untyped_text("int"),
        )];

        let sql = tablepro_core::export::render_sql_insert(
            &dialect(MySqlFlavour::MySql),
            &tablepro_core::meta::TableRef::unqualified("t"),
            &columns,
            &[],
            &[],
            &[vec![Value::Int(1)]],
        );

        assert_eq!(sql, "INSERT INTO `t` (`a``b`) VALUES (1);\n");
    }

    #[test]
    fn functional_key_parts_are_gated_on_mysql_8_0_13() {
        let mysql = |patch| {
            MySqlDialect::new(
                MySqlFlavour::MySql,
                &ServerInfo::new("MySQL", format!("8.0.{patch}"), 8, 0, patch),
            )
        };
        let expression_keys = |dialect: MySqlDialect| {
            dialect
                .ddl()
                .is_some_and(|ddl| ddl.capabilities().expression_index_keys)
        };

        assert!(!expression_keys(mysql(12)));
        assert!(expression_keys(mysql(13)));
        assert!(!mysql(20).mysql_at_least((8, 0, 21)));
        assert!(mysql(21).mysql_at_least((8, 0, 21)));
        assert!(
            !MySqlDialect::new(
                MySqlFlavour::MariaDb,
                &ServerInfo::new("MariaDB", "11.4.5-MariaDB", 11, 4, 5)
            )
            .mysql_at_least((8, 0, 13)),
            "MariaDB's version is not on MySQL's line"
        );
    }

    #[test]
    fn starrocks_offers_no_structure_editing_yet() {
        assert!(dialect(MySqlFlavour::StarRocks).ddl().is_none());
        assert!(dialect(MySqlFlavour::MySql).ddl().is_some());
        assert!(dialect(MySqlFlavour::MariaDb).ddl().is_some());
        // The MySQL version gates never fire for StarRocks.
        assert!(!dialect(MySqlFlavour::StarRocks).mysql_at_least((5, 0, 0)));
    }

    fn column(kind: ColumnKind) -> ColumnInfo {
        ColumnInfo {
            name: "c".to_owned(),
            column_type: ColumnType {
                name: "c".to_owned(),
                kind,
                catalog: Some(CatalogType {
                    declaration: SqlTypeExpr::from_catalog_text("c"),
                    cast_target: SqlTypeExpr::from_catalog_text("c"),
                }),
                dynamic_storage: false,
                read_form: ReadForm::Native,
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

    fn bind(value: Value, kind: ColumnKind) -> Result<Placeholder, BindError> {
        dialect(MySqlFlavour::MySql).placeholder(3, value, BindTarget::Column(&column(kind)))
    }

    #[test]
    fn a_backslash_or_control_character_goes_as_hex() {
        assert_eq!(
            literal(&Value::Text("abc\\".to_owned())),
            Ok("_utf8mb4 X'6162635c'".to_owned())
        );
        assert_eq!(
            literal(&Value::Text("a\nb".to_owned())),
            Ok("_utf8mb4 X'610a62'".to_owned())
        );
        assert_eq!(literal(&Value::Text("it's".to_owned())), Ok("'it''s'".to_owned()));
        assert_eq!(literal(&Value::Bytes(vec![0xab, 0x01])), Ok("X'ab01'".to_owned()));
        assert_eq!(
            literal(&Value::Bits(BitString::from_u64(5, 4))),
            Ok("b'0101'".to_owned())
        );
        assert!(literal(&Value::Float64(f64::NAN)).is_err());
    }

    #[test]
    fn a_double_past_a_decimal_s_digits_goes_with_an_exponent() {
        for (float, expected) in [
            (0.0, "0"),
            (1.5, "1.5"),
            (-2.5e-5, "-0.000025"),
            (1234567890123456.8, "1234567890123456.8"),
            (-0.0, "-0e0"),
            (4.2e-85, "4.2e-85"),
            (3.123456789012345e-60, "3.123456789012345e-60"),
            (5e-324, "5e-324"),
            (1e82, "1e82"),
            (-1e300, "-1e300"),
            (f64::MAX, "1.7976931348623157e308"),
        ] {
            assert_eq!(literal(&Value::Float64(float)), Ok(expected.to_owned()));
        }
    }

    #[test]
    fn a_json_document_is_compared_as_json_on_mysql_only() {
        let json = column(ColumnKind::Json { binary: true });
        let text = column(ColumnKind::Text {
            length: TextLength::Unbounded,
        });
        let compared = |flavour, column| dialect(flavour).compared_marker(column, "?".to_owned());

        assert_eq!(compared(MySqlFlavour::MySql, &json), "CAST(? AS JSON)");
        assert_eq!(compared(MySqlFlavour::MySql, &text), "?");
        assert_eq!(compared(MySqlFlavour::MariaDb, &json), "?");
    }

    #[test]
    fn a_timestamp_with_offset_is_an_epoch_instant() {
        let instant = DateTime::parse_from_rfc3339("2025-04-01T00:00:00.5+00:00").expect("an instant");
        let value = Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(instant)));

        assert_eq!(literal(&value), Ok("FROM_UNIXTIME(1743465600.500000)".to_owned()));

        let before_epoch = DateTime::parse_from_rfc3339("1969-12-31T23:59:59+00:00").expect("an instant");
        let value = Value::TimestampTz(Temporal::Finite(OffsetTimestamp::from_datetime(before_epoch)));
        assert!(literal(&value).is_err());
    }

    #[test]
    fn temporal_literals() {
        let date = NaiveDate::from_ymd_opt(2025, 4, 1).expect("a date");
        assert_eq!(
            literal(&Value::Date(Temporal::Finite(date))),
            Ok("'2025-04-01'".to_owned())
        );
        let stamp = date.and_hms_micro_opt(1, 2, 3, 4).expect("a time");
        assert_eq!(
            literal(&Value::Timestamp(Temporal::Finite(stamp))),
            Ok("'2025-04-01 01:02:03.000004'".to_owned())
        );
        let time = "-838:59:59".parse().expect("a time");
        assert_eq!(literal(&Value::Time(time)), Ok("'-838:59:59.000000'".to_owned()));
    }

    #[test]
    fn mysql_has_no_engine_row_address() {
        let dialect = dialect(MySqlFlavour::MySql);

        assert_eq!(dialect.engine_row_id(EngineRowId::SqliteRowid), None);
        assert_eq!(dialect.engine_row_id_column(EngineRowIdPart::PostgresCtid), None);
        assert!(matches!(
            dialect.placeholder(0, Value::Int(1), BindTarget::EngineRowId(EngineRowIdPart::SqliteRowid)),
            Err(BindError::Unrepresentable { .. })
        ));
    }

    #[test]
    fn values_bind_as_their_columns_type() {
        let unsigned = ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: false,
        });
        let placeholder = bind(Value::UInt(u64::MAX), unsigned.clone()).expect("an unsigned bind");
        assert_eq!(placeholder.sql, "?");
        assert_eq!(
            placeholder.param.map(|param| param.param_type().clone()),
            Some(ParamType::UInt64)
        );
        assert!(bind(Value::Int(7), unsigned).is_ok(), "a non-negative Int fits");

        let bits = bind(
            Value::Bits(BitString::from_u64(5, 10)),
            ColumnKind::BitString {
                length: Some(10),
                varying: false,
            },
        )
        .expect("bits");
        assert_eq!(bits.param.map(|param| param.value().clone()), Some(Value::UInt(5)));

        let stamp = bind(
            Value::Null,
            ColumnKind::Timestamp {
                fractional_digits: None,
                zone: TemporalZone::Offset,
            },
        )
        .expect("a typed null");
        assert_eq!(
            stamp.sql, "CONVERT_TZ(?, '+00:00', @@session.time_zone)",
            "a write runs in the server's zone, so the UTC wall time is converted there"
        );
        assert_eq!(
            stamp.param.map(|param| param.param_type().clone()),
            Some(ParamType::TimestampTz)
        );
        let naive = bind(
            Value::Null,
            ColumnKind::Timestamp {
                fractional_digits: None,
                zone: TemporalZone::Naive,
            },
        )
        .expect("a DATETIME null");
        assert_eq!(naive.sql, "?", "a DATETIME is wall time in any zone");
        assert!(matches!(
            bind(Value::Text("x".to_owned()), ColumnKind::Date),
            Err(BindError::ValueTypeMismatch { .. })
        ));
    }

    #[test]
    fn like_and_keyset_spelling() {
        let dialect = dialect(MySqlFlavour::MariaDb);

        assert_eq!(dialect.escape_like_text("50%_!"), "50!%!_!!");
        assert_eq!(
            dialect.like_predicate("`a`", "?", LikeForm::insensitive(false)),
            "LOWER(`a`) LIKE LOWER(?)"
        );
        assert_eq!(
            dialect.like_predicate("`a`", "?", LikeForm::contains()),
            "`a` LIKE ? ESCAPE '!'"
        );
        assert_eq!(
            dialect.like_predicate("`a`", "?", LikeForm::contains_ignoring_case()),
            "LOWER(`a`) LIKE LOWER(?) ESCAPE '!'"
        );
        assert_eq!(
            dialect.row_value_after(
                &["`a`".to_owned(), "`b`".to_owned()],
                &["?".to_owned(), "?".to_owned()],
                KeysetDirection::After
            ),
            "(`a`, `b`) > (?, ?)"
        );
        assert_eq!(dialect.quote_identifier("a`b"), "`a``b`");
        assert_eq!(
            dialect.insert_default_row("`t`"),
            Some("INSERT INTO `t` () VALUES ()".to_owned())
        );
        assert!(
            dialect
                .ddl()
                .is_some_and(|ddl| !ddl.capabilities().expression_index_keys)
        );
        assert!(
            self::dialect(MySqlFlavour::MySql)
                .ddl()
                .is_some_and(|ddl| ddl.capabilities().expression_index_keys)
        );
    }

    #[test]
    fn a_draft_type_classifies_like_the_catalogue() {
        let dialect = dialect(MySqlFlavour::MySql);

        assert_eq!(
            dialect.parse_type("tinyint(1)").map(|column| column.kind),
            Ok(ColumnKind::Bool(BoolStorage::Integer))
        );
        assert_eq!(
            dialect.parse_type("decimal(65,30)").map(|column| column.kind),
            Ok(ColumnKind::Decimal {
                precision: Some(65),
                scale: Some(30)
            })
        );
        assert_eq!(
            dialect.parse_type("varchar(20)").map(|column| column.kind),
            Ok(ColumnKind::Text {
                length: TextLength::Varying(20)
            })
        );
        assert!(dialect.parse_type("int; DROP TABLE t").is_err());
    }

    #[test]
    fn a_standard_or_spaced_text_spelling_holds_text() {
        let dialect = dialect(MySqlFlavour::MySql);
        let kind = |typed: &str| dialect.parse_type(typed).map(|column| column.kind);
        let varying = Ok(ColumnKind::Text {
            length: TextLength::Varying(64),
        });

        assert_eq!(kind("VARCHAR (64)"), varying);
        assert_eq!(kind("character varying(64)"), varying);
        assert_eq!(kind("CHAR VARYING (64)"), varying);
        assert_eq!(
            kind("character(10)"),
            Ok(ColumnKind::Text {
                length: TextLength::Fixed(10)
            })
        );
        assert_eq!(
            kind("ENUM ('a','b')"),
            Ok(ColumnKind::Enum {
                labels: vec!["a".to_owned(), "b".to_owned()],
                multiple: false
            })
        );
        assert!(matches!(
            kind("TIMESTAMP (6)"),
            Ok(ColumnKind::Timestamp {
                fractional_digits: Some(6),
                ..
            })
        ));
        assert_eq!(kind("nvarchar(10)"), Ok(ColumnKind::Other));
        assert_eq!(kind("nchar(10)"), Ok(ColumnKind::Other));
        assert_eq!(catalog_spelling("int(10) unsigned"), "int(10) unsigned");
        assert_eq!(catalog_spelling("double precision"), "double precision");
    }

    #[test]
    fn history_withholds_statements_that_carry_credentials() {
        for sql in [
            "CREATE USER 'u'@'%' IDENTIFIED BY 'p'",
            "SET PASSWORD FOR 'u'@'h' = 'x'",
            "CHANGE REPLICATION SOURCE TO SOURCE_PASSWORD='x'",
            "CHANGE MASTER TO MASTER_PASSWORD='x'",
            "GRANT ALL ON *.* TO u IDENTIFIED BY 'p'",
            "START REPLICA USER='u' PASSWORD='p'",
            "CREATE TABLE t (id INT) ENGINE=FEDERATED CONNECTION='mysql://u:p@h:3306/d/t'",
            "UPDATE mysql.user SET authentication_string = PASSWORD('x') WHERE User = 'root'",
            "SELECT OLD_PASSWORD('x')",
            "START GROUP_REPLICATION USER='u', PASSWORD='p'",
            "CREATE TABLE t (id int) /*!50100 ENGINE=FEDERATED CONNECTION='mysql://u:p@h/d/t' */",
            "SELECT u.id FROM users u JOIN logins l ON PASSWORD('secret') = l.hash",
            "CLONE INSTANCE FROM 'u'@'h':3306 IDENTIFIED BY 'pw'",
            "SELECT AES_ENCRYPT('text', 'key')",
            "SELECT AES_DECRYPT(secret, UNHEX(SHA2('passphrase', 512))) FROM t",
            "SELECT DES_ENCRYPT('text', 'key'), DES_DECRYPT(secret, 'key') FROM t",
            "SELECT ENCODE('text', 'pass'), DECODE(secret, 'pass') FROM t",
            "SELECT VALIDATE_PASSWORD_STRENGTH('Hunter2!')",
            "PREPARE s FROM 'CREATE USER app IDENTIFIED BY ''p'''; EXECUTE s; DEALLOCATE PREPARE s",
            "SET @s = 'CREATE USER app IDENTIFIED BY ''Hunter2!'''",
        ] {
            assert_eq!(
                dialect(MySqlFlavour::MySql).history_recording(sql),
                HistoryRecording::Withhold(tablepro_core::sql_syntax::WithholdReason::CredentialStatement),
                "{sql}"
            );
        }
        assert_eq!(
            dialect(MySqlFlavour::MariaDb).history_recording("EXECUTE IMMEDIATE 'CREATE USER app IDENTIFIED BY ''p'''"),
            HistoryRecording::Withhold(tablepro_core::sql_syntax::WithholdReason::CredentialStatement)
        );
    }

    #[test]
    fn history_records_plain_statements_as_they_are() {
        assert_eq!(
            tablepro_test_support::history_cases::unrecorded_plain_statements(&dialect(MySqlFlavour::MySql)),
            Vec::<&str>::new()
        );
        for sql in [
            "CREATE TABLE users (id INT, password VARCHAR(100))",
            "INSERT INTO users (name, password) VALUES ('a', 'b')",
            "SELECT start, password FROM sessions",
            "START TRANSACTION",
            "CREATE INDEX by_user USING BTREE ON password (user_id)",
            "SELECT aes_encrypt, decode FROM settings",
            "CREATE TABLE aes_decrypt (id INT)",
            "CLONE LOCAL DATA DIRECTORY = '/var/lib/clone'",
        ] {
            assert_eq!(
                dialect(MySqlFlavour::MySql).history_recording(sql),
                HistoryRecording::Record,
                "{sql}"
            );
        }
    }
}
