use tablepro_core::column::{ColumnInfo, ColumnKind, ColumnType, SqlExpression};
use tablepro_core::ddl::DdlDialect;
use tablepro_core::dialect::{
    BindError, BindTarget, DialectCapabilities, InsertBatchLimits, InsertConflict, KeysetDirection, LikeCase, LikeForm,
    LiteralError, LongTextSearch, Placeholder, SqlDialect, TextPlace, TextSearch,
};
use tablepro_core::dump::DumpDialect;
use tablepro_core::edit::{CellExpression, MomentKind};
use tablepro_core::export::value_to_text;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::statement::{BoundParam, ParamType};
use tablepro_core::value::Value;

use crate::catalog::{SqliteVersion, declared_column_type, may_store_integers};

/// How SQLite spells SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqliteDialect {
    version: SqliteVersion,
    host: SqliteHost,
}

/// What runs the SQL, which decides the statements it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SqliteHost {
    Library,
    /// A libSQL server, which refuses VACUUM, ANALYZE and ATTACH.
    LibSqlServer,
    /// Cloudflare D1, which also keeps nothing from one request to the
    /// next and cannot turn foreign keys off.
    D1,
}

impl SqliteDialect {
    pub fn new(version: SqliteVersion) -> Self {
        Self {
            version,
            host: SqliteHost::Library,
        }
    }

    /// The dialect of a libSQL server, by the SQLite it was built from.
    pub fn libsql_server(version: SqliteVersion) -> Self {
        Self {
            version,
            host: SqliteHost::LibSqlServer,
        }
    }

    /// The dialect of Cloudflare D1, by the SQLite it was built from.
    pub fn d1(version: SqliteVersion) -> Self {
        Self {
            version,
            host: SqliteHost::D1,
        }
    }

    pub(crate) fn host(&self) -> SqliteHost {
        self.host
    }

    pub fn version(&self) -> SqliteVersion {
        self.version
    }
}

/// D1 refuses a longer one with "LIKE or GLOB pattern too complex".
const D1_PATTERN_BYTES: usize = 50;

/// `LOWER` folds the ASCII letters alone, as LIKE does. The end is compared
/// by itself, since `instr` gives only the first place.
fn find_without_like(search: &TextSearch<'_>) -> String {
    let column = format!("LOWER({})", search.column_sql);
    let text = format!("LOWER({})", search.text_sql);
    match (search.place, search.negated) {
        (TextPlace::Anywhere, false) => format!("instr({column}, {text}) > 0"),
        (TextPlace::Anywhere, true) => format!("instr({column}, {text}) = 0"),
        (TextPlace::Start, false) => format!("instr({column}, {text}) = 1"),
        (TextPlace::Start, true) => format!("instr({column}, {text}) <> 1"),
        (TextPlace::End, false) => format!("substr({column}, -{}) = {text}", search.characters),
        (TextPlace::End, true) => format!("substr({column}, -{}) <> {text}", search.characters),
    }
}

impl SqlDialect for SqliteDialect {
    /// main's objects are listed with no schema.
    fn unqualified_default_schema(&self) -> bool {
        true
    }

    fn storage_limits_column_types(&self) -> bool {
        true
    }

    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        SqlGrammar::Sqlite
    }

    fn cell_expressions(&self) -> &'static [CellExpression] {
        const MOMENT: &[MomentKind] = &[MomentKind::Timestamp];
        const DATE: &[MomentKind] = &[MomentKind::Date];
        const TIME: &[MomentKind] = &[MomentKind::Time];
        const EXPRESSIONS: &[CellExpression] = &[
            CellExpression::new("CURRENT_TIMESTAMP", MOMENT, &[]),
            CellExpression::new("datetime('now')", MOMENT, &[]),
            CellExpression::new("datetime('now','localtime')", MOMENT, &[]),
            CellExpression::new("CURRENT_DATE", DATE, &[]),
            CellExpression::new("date('now')", DATE, &[]),
            CellExpression::new("CURRENT_TIME", TIME, &[]),
            CellExpression::new("time('now')", TIME, &[]),
        ];
        EXPRESSIONS
    }

    fn quote_identifier(&self, name: &str) -> String {
        quoted(name)
    }

    fn placeholder(&self, _ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let (value, param_type) = match target {
            BindTarget::Pattern => (value, ParamType::Text),
            BindTarget::EngineRowId(EngineRowIdPart::SqliteRowid) => (value, ParamType::Int64),
            BindTarget::EngineRowId(_) => {
                return Err(BindError::Unrepresentable {
                    expected: "a SQLite rowid",
                    found: "another engine's row address",
                });
            }
            BindTarget::Column(column) => column_param(value, column)?,
        };
        let marker = match self.host {
            SqliteHost::D1 if is_i64(&value) => D1_INTEGER_MARKER,
            _ => "?",
        };
        Ok(Placeholder::bound(marker, BoundParam::new(value, param_type)?))
    }

    fn projection(&self, column: &ColumnInfo) -> String {
        let name = self.quote_identifier(&column.name);
        if self.host != SqliteHost::D1 || !may_store_integers(&column.column_type.name) {
            return name;
        }
        marked_projection(&name, &name)
    }

    fn literal(&self, value: &Value, _column: &ColumnType) -> Result<String, LiteralError> {
        match value {
            Value::Null => Ok("NULL".to_owned()),
            Value::Bool(flag) => Ok(if *flag { "1" } else { "0" }.to_owned()),
            Value::Int32(integer) => Ok(integer.to_string()),
            Value::Int(integer) => Ok(integer.to_string()),
            Value::UInt(integer) => Ok(integer.to_string()),
            Value::WideInt(integer) => Ok(integer.to_string()),
            Value::Decimal(decimal) if decimal.is_finite() => Ok(decimal.to_string()),
            // Debug keeps the decimal point or exponent, so `2.0` stays
            // a real instead of reading back as the integer 2.
            Value::Float32(real) if real.is_finite() => Ok(format!("{:?}", f64::from(*real))),
            Value::Float64(real) if real.is_finite() => Ok(format!("{real:?}")),
            Value::Bytes(bytes) => Ok(format!("X'{}'", tablepro_core::hex::encode_lower(bytes))),
            Value::Undecodable(undecodable) => Err(LiteralError::Undecodable {
                reason: format!("{:?}", undecodable.reason),
            }),
            Value::Array(_) | Value::Decimal(_) | Value::Float32(_) | Value::Float64(_) => {
                Err(LiteralError::Unrepresentable {
                    found: value.variant_name(),
                })
            }
            // Text and the temporal values, stored as the ISO text
            // SQLite's date functions read.
            other => match value_to_text(other) {
                Some(text) => Ok(text_literal(&text)),
                None => Ok("NULL".to_owned()),
            },
        }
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

    /// LIKE ignores ASCII case already, but only for LIKE: LOWER() on
    /// both sides keeps an insensitive filter insensitive whatever
    /// `case_sensitive_like` a session set.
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

    fn long_text_search(&self) -> Option<LongTextSearch> {
        (self.host == SqliteHost::D1).then_some(LongTextSearch {
            pattern_bytes: D1_PATTERN_BYTES,
            predicate: find_without_like,
        })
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

    fn engine_row_id(&self, id: EngineRowId) -> Option<String> {
        match id {
            EngineRowId::SqliteRowid => {
                let rowid = self.engine_row_id_column(EngineRowIdPart::SqliteRowid)?;
                let alias = self.quote_identifier(EngineRowIdPart::SqliteRowid.projection_alias());
                Some(match self.host {
                    SqliteHost::D1 => marked_projection(&rowid, &alias),
                    _ => format!("{rowid} AS {alias}"),
                })
            }
            EngineRowId::PostgresCtid | EngineRowId::PostgresTableoidCtid | EngineRowId::OracleRowid => None,
        }
    }

    fn engine_row_id_column(&self, part: EngineRowIdPart) -> Option<String> {
        match part {
            EngineRowIdPart::SqliteRowid => Some(self.quote_identifier("rowid")),
            _ => None,
        }
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        let parsed = parse_type(SqlGrammar::Sqlite, text, MAX_TYPE_LEN)?;
        // A draft column has no table yet, so it reads as it would in
        // an ordinary table, the only kind the app creates.
        Ok(declared_column_type(&parsed.text, false))
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        let parsed = parse_expression(SqlGrammar::Sqlite, text, MAX_EXPRESSION_LEN)?;
        Ok(SqlExpression::from_catalog_text(parsed.text))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        SqlGrammar::Sqlite.history_recording(sql)
    }

    /// D1 takes 100 parameters in a statement.
    fn insert_batch_limits(&self) -> InsertBatchLimits {
        match self.host {
            SqliteHost::D1 => InsertBatchLimits {
                rows: 100,
                params: 100,
                ..InsertBatchLimits::DEFAULT
            },
            _ => InsertBatchLimits::DEFAULT,
        }
    }

    fn ddl(&self) -> Option<&dyn DdlDialect> {
        Some(self)
    }

    fn dump(&self) -> Option<&dyn DumpDialect> {
        Some(self)
    }
}

/// The integers a double holds without rounding.
const MAX_EXACT_IN_JSON: i64 = (1 << 53) - 1;

/// D1 binds every JSON number as a real, so an integer is turned back into
/// one. The plus takes the cast's affinity away: with it, a text '5' in an
/// untyped column would equal the integer 5.
const D1_INTEGER_MARKER: &str = "+CAST(? AS INTEGER)";

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// What stands before the digits of an integer `exact_in_json` sent as
/// text. Digits alone would read as a text value.
pub const D1_LARGE_INTEGER_PREFIX: &str = "tablepro:int64:";

/// D1 answers in JSON, whose numbers are doubles, so it rounds an integer
/// past 2^53. Such a one is asked for as marked text.
fn exact_in_json(column: &str) -> String {
    format!(
        "CASE WHEN typeof({column}) = 'integer' AND {column} NOT BETWEEN -{MAX_EXACT_IN_JSON} AND {MAX_EXACT_IN_JSON} \
         THEN '{D1_LARGE_INTEGER_PREFIX}' || {column} ELSE {column} END"
    )
}

fn marked_projection(column: &str, alias: &str) -> String {
    format!("{} AS {alias}", exact_in_json(column))
}

/// Whether a read the app built asks for the large integers of this result
/// column as marked text. In any other column the same text is stored text.
pub fn d1_marks_integers(sql: &str, column: &str) -> bool {
    let name = quoted(column);
    let source = match column == EngineRowIdPart::SqliteRowid.projection_alias() {
        true => quoted("rowid"),
        false => name.clone(),
    };
    sql.contains(&marked_projection(&source, &name))
}

/// Whether the value is an integer SQLite can store. CAST would cut a
/// larger one to the nearest it can.
fn is_i64(value: &Value) -> bool {
    match value {
        Value::Bool(_) | Value::Int32(_) | Value::Int(_) => true,
        Value::UInt(value) => i64::try_from(*value).is_ok(),
        Value::WideInt(value) => value.to_i128().is_some_and(|wide| i64::try_from(wide).is_ok()),
        _ => false,
    }
}

/// SQLite ends SQL text at the first NUL, wherever it stands, so a NUL
/// inside quotes would cut the literal short. Each one is joined in
/// with `char(0)` instead.
fn text_literal(text: &str) -> String {
    let quoted = |piece: &str| format!("'{}'", piece.replace('\'', "''"));
    match text.contains('\0') {
        false => quoted(text),
        true => {
            let pieces: Vec<String> = text.split('\0').map(quoted).collect();
            format!("({})", pieces.join(" || char(0) || "))
        }
    }
}

/// The parameter a value takes for a column.
///
/// A column of an ordinary table stores whatever class it is given, so
/// the value names its own type. A STRICT column takes only its
/// declared class, which is checked here before the server refuses it.
fn column_param(value: Value, column: &ColumnInfo) -> Result<(Value, ParamType), BindError> {
    if !column.column_type.dynamic_storage {
        let strict = match &column.column_type.kind {
            ColumnKind::Integer(_) => Some(ParamType::Int64),
            ColumnKind::Float(_) => Some(ParamType::Float64),
            ColumnKind::Text { .. } => Some(ParamType::Text),
            ColumnKind::Bytes { .. } => Some(ParamType::Bytes),
            _ => None,
        };
        if let Some(param_type) = strict {
            return Ok((value, param_type));
        }
    }
    value_param(value)
}

fn value_param(value: Value) -> Result<(Value, ParamType), BindError> {
    // A value only the server could name travels as the text it was
    // typed as, which is what SQLite stores for it anyway.
    if let Value::Other(other) = value {
        return Ok((Value::Text(other.text), ParamType::Text));
    }
    let param_type = match &value {
        Value::Null | Value::Text(_) => ParamType::Text,
        Value::Bool(_) => ParamType::Bool,
        Value::Int32(_) | Value::Int(_) | Value::UInt(_) => ParamType::Int64,
        Value::WideInt(_) | Value::Decimal(_) => ParamType::Decimal,
        Value::Float32(_) | Value::Float64(_) => ParamType::Float64,
        Value::Bytes(_) => ParamType::Bytes,
        Value::Bits(_) => ParamType::Bits,
        Value::Uuid(_) => ParamType::Uuid,
        Value::Json(_) => ParamType::Json,
        Value::Date(_) => ParamType::Date,
        Value::Time(_) => ParamType::Time,
        Value::TimeTz(_) => ParamType::TimeTz,
        Value::Timestamp(_) => ParamType::Timestamp,
        Value::TimestampTz(_) => ParamType::TimestampTz,
        Value::Interval(_) => ParamType::Interval,
        Value::Other(_) | Value::Undecodable(_) => ParamType::Text,
        Value::Array(_) => {
            return Err(BindError::Unrepresentable {
                expected: "a SQLite value",
                found: "Array",
            });
        }
    };
    Ok((value, param_type))
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{BoolStorage, ColumnDefault, ReadForm, TextLength};
    use tablepro_core::filter::{FilterOp, FilterRule, FilterSet, FilterValue, build_filter, contains_ignoring_case};
    use tablepro_core::statement::StatementBuilder;
    use tablepro_core::value::OtherValue;

    use super::*;

    fn dialect() -> SqliteDialect {
        SqliteDialect::new(SqliteVersion::new(3, 46, 1))
    }

    fn column(declared: &str, strict: bool) -> ColumnInfo {
        ColumnInfo {
            name: "c".to_owned(),
            column_type: declared_column_type(declared, strict),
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
    fn sqlite_rowid_placeholder_is_a_question_mark() {
        let placeholder = dialect()
            .placeholder(3, Value::Int(42), BindTarget::EngineRowId(EngineRowIdPart::SqliteRowid))
            .unwrap();

        assert_eq!(placeholder.sql, "?");
        assert_eq!(
            placeholder.param.as_ref().map(BoundParam::param_type),
            Some(&ParamType::Int64)
        );
        assert_eq!(
            dialect().engine_row_id(EngineRowId::SqliteRowid),
            Some(r#""rowid" AS "__tablepro_row_id""#.to_owned())
        );
        assert!(
            dialect()
                .placeholder(0, Value::Int(1), BindTarget::EngineRowId(EngineRowIdPart::PostgresCtid))
                .is_err()
        );
    }

    #[test]
    fn row_value_after_compares_the_whole_key() {
        let keys = ["\"a\"".to_owned(), "\"b\"".to_owned()];
        let markers = ["?".to_owned(), "?".to_owned()];

        assert_eq!(
            dialect().row_value_after(&keys, &markers, KeysetDirection::After),
            "(\"a\", \"b\") > (?, ?)"
        );
        assert_eq!(
            dialect().row_value_after(&keys, &markers, KeysetDirection::Before),
            "(\"a\", \"b\") < (?, ?)"
        );
    }

    #[test]
    fn an_ordinary_column_binds_the_class_the_value_has() {
        let integer = column("INTEGER", false);

        let text = dialect()
            .placeholder(0, Value::Text("n/a".to_owned()), BindTarget::Column(&integer))
            .unwrap();
        let typed_other = dialect()
            .placeholder(
                0,
                Value::Other(Box::new(OtherValue {
                    type_name: "STRING".to_owned(),
                    text: "kept".to_owned(),
                })),
                BindTarget::Column(&column("STRING", false)),
            )
            .unwrap();

        assert_eq!(
            text.param.map(|param| param.value().clone()),
            Some(Value::Text("n/a".to_owned()))
        );
        assert_eq!(
            typed_other.param.map(|param| param.value().clone()),
            Some(Value::Text("kept".to_owned()))
        );
    }

    #[test]
    fn d1_binds_an_integer_as_an_integer_and_nothing_else_differently() {
        let d1 = SqliteDialect::d1(SqliteVersion::new(3, 46, 0));
        let untyped = column("", false);
        let marker = |value| {
            d1.placeholder(0, value, BindTarget::Column(&untyped))
                .expect("a placeholder")
                .sql
        };

        assert_eq!(marker(Value::Int(9_007_199_254_740_993)), "+CAST(? AS INTEGER)");
        assert_eq!(marker(Value::Bool(true)), "+CAST(? AS INTEGER)");
        assert_eq!(marker(Value::UInt(u64::MAX)), "?", "a cast would cut it to i64::MAX");
        assert_eq!(marker(Value::Float64(5.0)), "?");
        assert_eq!(marker(Value::Text("5".to_owned())), "?");
        assert_eq!(
            dialect()
                .placeholder(0, Value::Int(5), BindTarget::Column(&untyped))
                .expect("a placeholder")
                .sql,
            "?"
        );
    }

    #[test]
    fn d1_marks_a_large_integer_where_a_column_can_hold_one() {
        let d1 = SqliteDialect::d1(SqliteVersion::new(3, 46, 0));

        for declared in ["INTEGER", "NUMERIC", ""] {
            let projection = d1.projection(&column(declared, false));
            assert!(
                projection.contains("THEN 'tablepro:int64:' || \"c\""),
                "{declared}: {projection}"
            );
            assert!(projection.ends_with("END AS \"c\""), "{declared}: {projection}");
        }
        assert_eq!(d1.projection(&column("TEXT", false)), "\"c\"");
        assert_eq!(d1.projection(&column("REAL", false)), "\"c\"");
        assert_eq!(dialect().projection(&column("INTEGER", false)), "\"c\"");

        let rowid = d1.engine_row_id(EngineRowId::SqliteRowid).expect("a row id");
        assert!(rowid.contains("THEN 'tablepro:int64:' || \"rowid\""), "{rowid}");
        assert!(d1_marks_integers(
            &rowid,
            EngineRowIdPart::SqliteRowid.projection_alias()
        ));
        assert!(d1_marks_integers(&d1.projection(&column("INTEGER", false)), "c"));
        assert!(!d1_marks_integers(&d1.projection(&column("TEXT", false)), "c"));
    }

    #[test]
    fn a_strict_column_refuses_another_class_before_the_server_does() {
        let strict_integer = column("INTEGER", true);

        let refused = dialect().placeholder(0, Value::Text("7".to_owned()), BindTarget::Column(&strict_integer));

        assert_eq!(
            refused,
            Err(BindError::ValueTypeMismatch {
                expected: "Int64",
                found: "Text"
            })
        );
    }

    #[test]
    fn like_escapes_with_bang_and_lowers_both_sides_when_insensitive() {
        assert_eq!(dialect().escape_like_text("50%_!"), "50!%!_!!");
        assert_eq!(
            dialect().like_predicate("\"a\"", "?", LikeForm::contains()),
            "\"a\" LIKE ? ESCAPE '!'"
        );
        assert_eq!(
            dialect().like_predicate("\"a\"", "?", LikeForm::contains_ignoring_case()),
            "LOWER(\"a\") LIKE LOWER(?) ESCAPE '!'"
        );
        assert_eq!(
            dialect().like_predicate("\"a\"", "?", LikeForm::insensitive(true)),
            "LOWER(\"a\") NOT LIKE LOWER(?)"
        );
    }

    #[test]
    fn a_text_too_long_for_d1s_like_is_found_without_it() {
        let d1 = SqliteDialect::d1(SqliteVersion::new(3, 46, 0));
        let long = d1.long_text_search().expect("D1 limits a pattern");
        let find = |place, negated| {
            (long.predicate)(&TextSearch {
                column_sql: "\"a\"",
                text_sql: "?",
                characters: 60,
                place,
                negated,
            })
        };

        assert_eq!(long.pattern_bytes, 50);
        assert_eq!(find(TextPlace::Anywhere, false), "instr(LOWER(\"a\"), LOWER(?)) > 0");
        assert_eq!(find(TextPlace::Anywhere, true), "instr(LOWER(\"a\"), LOWER(?)) = 0");
        assert_eq!(find(TextPlace::Start, false), "instr(LOWER(\"a\"), LOWER(?)) = 1");
        assert_eq!(find(TextPlace::End, false), "substr(LOWER(\"a\"), -60) = LOWER(?)");
        assert!(
            dialect().long_text_search().is_none(),
            "a local file takes a long pattern"
        );
    }

    #[test]
    fn a_filter_leaves_like_only_once_its_pattern_is_past_the_limit() {
        let d1 = SqliteDialect::d1(SqliteVersion::new(3, 46, 0));
        let columns = [column("TEXT", false)];
        let filtered = |op, text: &str| {
            let filter = FilterSet {
                rules: vec![FilterRule {
                    column: "c".to_owned(),
                    op,
                    value: Some(FilterValue::Single(text.to_owned())),
                }],
                ..FilterSet::default()
            };
            let mut builder = StatementBuilder::new();
            assert!(build_filter(&mut builder, &d1, &columns, &filter).expect("a filter"));
            let statement = builder.finish();
            (statement.sql().to_owned(), statement.params()[0].value().clone())
        };
        let (fits, long) = ("a".repeat(48), "\u{e9}".repeat(25));

        assert_eq!(
            filtered(FilterOp::Contains, &fits),
            ("\"c\" LIKE ? ESCAPE '!'".to_owned(), Value::Text(format!("%{fits}%")))
        );
        assert_eq!(
            filtered(FilterOp::Contains, &long),
            (
                "instr(LOWER(\"c\"), LOWER(?)) > 0".to_owned(),
                Value::Text(long.clone())
            )
        );
        assert_eq!(
            filtered(FilterOp::EndsWith, &long),
            (
                "substr(LOWER(\"c\"), -25) = LOWER(?)".to_owned(),
                Value::Text(long.clone())
            )
        );
        let mut builder = StatementBuilder::new();
        assert_eq!(
            contains_ignoring_case(&mut builder, &d1, &columns[0], &long).expect("a search"),
            Some("instr(LOWER(\"c\"), LOWER(?)) > 0".to_owned()),
            "the search box goes the same way"
        );
        let escaped = "%".repeat(24);
        assert_eq!(
            filtered(FilterOp::StartsWith, &escaped).0,
            "\"c\" LIKE ? ESCAPE '!'",
            "49 bytes still fit"
        );
        assert_eq!(
            filtered(FilterOp::StartsWith, &format!("{escaped}%")).0,
            "instr(LOWER(\"c\"), LOWER(?)) = 1"
        );
    }

    #[test]
    fn literals_keep_their_storage_class() {
        let text = ColumnType::untyped_text("TEXT");
        let cases = [
            (Value::Null, "NULL"),
            (Value::Bool(true), "1"),
            (Value::Int(-3), "-3"),
            (Value::Float64(2.0), "2.0"),
            (Value::Float64(1e300), "1e300"),
            (Value::Bytes(vec![0xde, 0xad]), "X'dead'"),
            (Value::Text("it's".to_owned()), "'it''s'"),
        ];
        for (value, expected) in cases {
            assert_eq!(dialect().literal(&value, &text).as_deref(), Ok(expected), "{value:?}");
        }
        assert!(dialect().literal(&Value::Float64(f64::NAN), &text).is_err());
    }

    #[test]
    fn a_nul_in_text_is_joined_in_rather_than_quoted() {
        let text = ColumnType::untyped_text("TEXT");

        assert_eq!(
            dialect().literal(&Value::Text("a\0b'c".to_owned()), &text).as_deref(),
            Ok("('a' || char(0) || 'b''c')")
        );
        assert_eq!(
            dialect().literal(&Value::Text("\0".to_owned()), &text).as_deref(),
            Ok("('' || char(0) || '')")
        );
    }

    #[test]
    fn literal_round_trips_through_the_sqlite_parser() {
        use sqlparser::dialect::SQLiteDialect;
        use sqlparser::tokenizer::{Token, Tokenizer};

        let text = ColumnType::untyped_text("TEXT");
        let cases = [
            (
                Value::Text("a;b'c".to_owned()),
                Token::SingleQuotedString("a;b'c".to_owned()),
            ),
            (Value::Float64(0.5), Token::Number("0.5".to_owned(), false)),
            (Value::Int(12), Token::Number("12".to_owned(), false)),
            (
                Value::Bytes(vec![0xde, 0xad]),
                Token::HexStringLiteral("dead".to_owned()),
            ),
        ];
        for (value, expected) in cases {
            let literal = dialect().literal(&value, &text).unwrap();
            let tokens = Tokenizer::new(&SQLiteDialect {}, &literal).tokenize().unwrap();
            assert_eq!(tokens, [expected], "{literal}");
        }
    }

    #[test]
    fn a_draft_type_reads_as_in_an_ordinary_table() {
        let parsed = dialect().parse_type("boolean").unwrap();

        assert_eq!(parsed.kind, ColumnKind::Bool(BoolStorage::Integer));
        assert!(parsed.dynamic_storage);
        assert_eq!(parsed.read_form, ReadForm::Native);
        assert_eq!(
            dialect().parse_type("varchar(20)").map(|parsed| parsed.kind),
            Ok(ColumnKind::Text {
                length: TextLength::Unbounded
            })
        );
        assert!(dialect().ddl().is_some_and(|ddl| ddl.capabilities().partial_indexes));
    }

    #[test]
    fn history_withholds_statements_that_carry_credentials() {
        for sql in [
            "PRAGMA key = 'x'",
            "PRAGMA main.rekey = 'x'",
            "ATTACH DATABASE 'other.db' AS other KEY 'x'",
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
    }
}
