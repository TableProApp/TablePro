use postgres_protocol::escape::{escape_identifier, escape_literal};
use tablepro_core::ServerInfo;
use tablepro_core::admin::ActivityDialect;
use tablepro_core::column::{
    BoolStorage, CatalogType, ColumnInfo, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, ReadForm,
    SqlExpression, SqlTypeExpr, TemporalZone, TextLength, classify_type_name, has_dynamic_storage,
};
use tablepro_core::ddl::DdlDialect;
use tablepro_core::dialect::{
    BindError, BindTarget, DatabaseLayout, DialectCapabilities, InsertConflict, KeysetDirection, LiteralError,
    Placeholder, SqlDialect,
};
use tablepro_core::dump::DumpDialect;
use tablepro_core::edit::{ArrayForm, ArrayTextDialect, CellExpression, EditParseError, MomentKind, refuse_rounding};
use tablepro_core::export::value_to_text;
use tablepro_core::meta::{EngineRowId, EngineRowIdPart};
use tablepro_core::plan::ExplainVariant;
use tablepro_core::server_settings::ServerSettingsDialect;
use tablepro_core::sql_syntax::{
    ExpressionSyntaxError, HistoryRecording, MAX_EXPRESSION_LEN, MAX_TYPE_LEN, SqlGrammar, TypeSyntaxError,
    parse_expression, parse_type,
};
use tablepro_core::statement::{BoundParam, ParamType};
use tablepro_core::value::{OtherValue, Temporal, UndecodableReason, Value};

use crate::cockroach_activity::CockroachActivity;
use crate::codec::{array_elements, array_text, high_char};
use crate::driver::COCKROACH_EXPLAIN_VARIANTS;
use crate::dump::{CockroachImport, PgDump};
use crate::server_product::ServerProduct;

/// The type a bit string is cast to. A cast to the column's own `bit`
/// would silently truncate to one bit, while `varbit` keeps every bit and
/// leaves the length check to the column's assignment cast.
const BIT_CAST: &str = "varbit";

/// `"char"` as the catalogue read names a cast to it.
pub(crate) const ONE_BYTE_CHAR: &str = "pg_catalog.\"char\"";

/// How PostgreSQL spells the SQL the app generates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PgDialect {
    server_version_num: u32,
    product: ServerProduct,
    string_escapes: bool,
}

impl PgDialect {
    pub fn new(server: &ServerInfo) -> Self {
        Self {
            server_version_num: server.major * 10_000 + server.minor,
            product: ServerProduct::of(server),
            string_escapes: false,
        }
    }

    // `standard_conforming_strings` is off.
    pub(crate) fn with_string_escapes(self, string_escapes: bool) -> Self {
        Self { string_escapes, ..self }
    }

    /// The server's own version, which on CockroachDB is no PostgreSQL
    /// release: ask `is_cockroach` before comparing it.
    pub fn server_version_num(&self) -> u32 {
        self.server_version_num
    }

    pub(crate) fn is_cockroach(&self) -> bool {
        self.product.is_cockroach()
    }
}

impl SqlDialect for PgDialect {
    fn database_layout(&self) -> DatabaseLayout {
        DatabaseLayout::WithSchemas
    }

    fn capabilities(&self) -> DialectCapabilities {
        DialectCapabilities {
            exact_row_counts: true,
            insert_conflict: InsertConflict::Refused,
        }
    }

    fn grammar(&self) -> SqlGrammar {
        self.product.grammar()
    }

    fn escapes_plain_strings(&self) -> bool {
        self.string_escapes
    }

    fn cell_expressions(&self) -> &'static [CellExpression] {
        const MOMENT: &[MomentKind] = &[MomentKind::Timestamp];
        const DATE: &[MomentKind] = &[MomentKind::Date];
        const TIME: &[MomentKind] = &[MomentKind::Time];
        const EXPRESSIONS: &[CellExpression] = &[
            CellExpression::new("now()", MOMENT, &[]),
            CellExpression::new("CURRENT_TIMESTAMP", MOMENT, &[]),
            CellExpression::new("LOCALTIMESTAMP", MOMENT, &[]),
            CellExpression::new("CURRENT_DATE", DATE, &[]),
            CellExpression::new("CURRENT_TIME", TIME, &[]),
            CellExpression::new("LOCALTIME", TIME, &[]),
        ];
        EXPRESSIONS
    }

    fn update_sets_default(&self) -> bool {
        true
    }

    fn quote_identifier(&self, name: &str) -> String {
        escape_identifier(name)
    }

    fn placeholder(&self, ordinal: usize, value: Value, target: BindTarget<'_>) -> Result<Placeholder, BindError> {
        let marker = format!("${}", ordinal + 1);
        let (value, binding) = match target {
            BindTarget::Pattern => (value, Binding::plain(ParamType::Text)),
            BindTarget::EngineRowId(part) => {
                let binding = row_id_binding(part, &value)?;
                (value, binding)
            }
            BindTarget::Column(column) => match one_byte_number(&value, &column.column_type) {
                Some((number, cast)) => (Value::Int(number.into()), Binding::cast(ParamType::Int32, cast)),
                None => {
                    let binding = column_binding(column, &value)?;
                    (server_input(value, &column.column_type)?, binding)
                }
            },
        };
        let param = BoundParam::new(value, binding.param_type)?;
        let sql = match binding.cast {
            Some(cast) => format!("{marker}::{cast}"),
            None => marker,
        };
        Ok(Placeholder::bound(sql, param))
    }

    fn literal(&self, value: &Value, column: &ColumnType) -> Result<String, LiteralError> {
        match one_byte_number(value, column) {
            Some((number, cast)) => Ok(format!("({number})::{cast}")),
            None => literal(value, &column.name),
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
        let projections: Option<Vec<String>> = id
            .parts()
            .iter()
            .map(|part| {
                let column = self.engine_row_id_column(*part)?;
                let alias = self.quote_identifier(part.projection_alias());
                Some(match part {
                    EngineRowIdPart::PostgresTableOid => format!("{column}::oid::int8 AS {alias}"),
                    _ => format!("{column}::text AS {alias}"),
                })
            })
            .collect();
        projections.map(|projections| projections.join(", "))
    }

    fn engine_row_id_column(&self, part: EngineRowIdPart) -> Option<String> {
        match part {
            EngineRowIdPart::PostgresCtid => Some(self.quote_identifier("ctid")),
            EngineRowIdPart::PostgresTableOid => Some(self.quote_identifier("tableoid")),
            EngineRowIdPart::PostgresXmin => Some(self.quote_identifier("xmin")),
            EngineRowIdPart::SqliteRowid | EngineRowIdPart::OracleRowid | EngineRowIdPart::OracleRowScn => None,
        }
    }

    fn parse_type(&self, text: &str) -> Result<ColumnType, TypeSyntaxError> {
        let parsed = parse_type(self.grammar(), text, MAX_TYPE_LEN)?;
        let kind = classify_type_name(&parsed.text);
        let declaration = SqlTypeExpr::from_catalog_text(parsed.text.as_str());
        Ok(ColumnType {
            dynamic_storage: has_dynamic_storage(&kind),
            kind,
            // Before the column exists its declaration is the only
            // spelling there is, and nothing binds against a draft.
            catalog: Some(CatalogType {
                cast_target: declaration.clone(),
                declaration,
            }),
            name: parsed.text,
            read_form: ReadForm::Native,
        })
    }

    fn parse_expression(&self, text: &str) -> Result<SqlExpression, ExpressionSyntaxError> {
        let parsed = parse_expression(self.grammar(), text, MAX_EXPRESSION_LEN)?;
        Ok(SqlExpression::from_catalog_text(parsed.text))
    }

    fn history_recording(&self, sql: &str) -> HistoryRecording {
        self.grammar().history_recording(sql)
    }

    fn ddl(&self) -> Option<&dyn DdlDialect> {
        Some(self)
    }

    fn activity(&self) -> Option<&dyn ActivityDialect> {
        match self.product {
            ServerProduct::PostgreSql | ServerProduct::KingbaseEs => Some(self),
            ServerProduct::CockroachDb => Some(&CockroachActivity),
        }
    }

    fn array_text(&self) -> Option<&dyn ArrayTextDialect> {
        Some(self)
    }

    fn dump(&self) -> Option<&dyn DumpDialect> {
        match self.product {
            ServerProduct::PostgreSql | ServerProduct::KingbaseEs => Some(&PgDump),
            ServerProduct::CockroachDb => Some(&CockroachImport),
        }
    }

    fn settings(&self) -> Option<&dyn ServerSettingsDialect> {
        Some(self)
    }

    fn explain_variants(&self) -> Option<&'static [ExplainVariant]> {
        self.is_cockroach().then_some(COCKROACH_EXPLAIN_VARIANTS)
    }

    /// A column without a binary decoder is read as the server's text,
    /// and money as the numeric it is, so no row ever carries a type the
    /// driver would have to look up by name.
    fn projection(&self, column: &ColumnInfo) -> String {
        let name = self.quote_identifier(&column.name);
        match column.column_type.read_form {
            ReadForm::ServerText => format!("{name}::text AS {name}"),
            ReadForm::ServerNumeric => format!("{name}::numeric AS {name}"),
            ReadForm::Native | ReadForm::Rounded => name,
        }
    }

    /// json, jsonb, xml, enums and the types with no kind of their own,
    /// such as hstore, tsvector and ranges, have no LIKE: `jsonb ~~ text`
    /// does not exist.
    fn text_operand(&self, column: &ColumnInfo) -> Option<String> {
        match column.column_type.kind {
            ColumnKind::Json { .. } | ColumnKind::Enum { .. } | ColumnKind::Xml | ColumnKind::Other => {
                Some(format!("{}::text", self.quote_identifier(&column.name)))
            }
            _ => None,
        }
    }

    /// json and xml have no `=`; jsonb and an enum do.
    fn equality_as_text(&self, column: &ColumnInfo) -> bool {
        matches!(
            column.column_type.kind,
            ColumnKind::Json { binary: false } | ColumnKind::Xml
        )
    }

    /// The clause came with identity columns in PostgreSQL 10, and an
    /// INSERT into a serial or plain column takes it too, so a statement
    /// needs no word on which kind of numbering the column has.
    fn insert_overriding_clause(&self) -> Option<&'static str> {
        (self.server_version_num >= 100_000).then_some("OVERRIDING SYSTEM VALUE")
    }
}

impl ArrayTextDialect for PgDialect {
    fn format_array(&self, elements: &[Value], column: &ColumnType) -> Result<String, UndecodableReason> {
        array_text(elements, &column.name)
    }

    // Sent as it was typed: reading the elements here and writing them again could change one.
    fn read_array(&self, text: &str, column: &ColumnType) -> Result<Value, EditParseError> {
        let elements = array_elements(text, &column.name).ok_or(EditParseError::InvalidArray(ArrayForm::Braces))?;
        refuse_rounding(&elements, column)?;
        Ok(Value::Other(Box::new(OtherValue {
            type_name: column.name.clone(),
            text: text.to_owned(),
        })))
    }
}

/// What a value binds as, and the cast that turns the parameter into the
/// column's own type.
struct Binding {
    param_type: ParamType,
    cast: Option<SqlTypeExpr>,
}

impl Binding {
    fn plain(param_type: ParamType) -> Self {
        Self { param_type, cast: None }
    }

    fn cast(param_type: ParamType, cast: SqlTypeExpr) -> Self {
        Self {
            param_type,
            cast: Some(cast),
        }
    }

    fn server_text(cast: SqlTypeExpr) -> Self {
        Self::cast(ParamType::ServerText(cast.clone()), cast)
    }
}

fn row_id_binding(part: EngineRowIdPart, value: &Value) -> Result<Binding, BindError> {
    let named = |name: &str| SqlTypeExpr::from_catalog_text(name);
    Ok(match (part, value) {
        // The page reads tableoid as an integer, and a ctid window may
        // hand one back as text, so both forms bind.
        (EngineRowIdPart::PostgresTableOid, Value::Int32(_) | Value::Int(_) | Value::UInt(_)) => {
            Binding::cast(ParamType::Int64, named("oid"))
        }
        (EngineRowIdPart::PostgresTableOid, _) => Binding::server_text(named("oid")),
        (EngineRowIdPart::PostgresCtid, _) => Binding::server_text(named("tid")),
        (EngineRowIdPart::PostgresXmin, _) => Binding::server_text(named("xid")),
        (EngineRowIdPart::SqliteRowid | EngineRowIdPart::OracleRowid | EngineRowIdPart::OracleRowScn, _) => {
            return Err(BindError::Unrepresentable {
                expected: "a PostgreSQL row address",
                found: "another engine's row address",
            });
        }
    })
}

fn column_binding(column: &ColumnInfo, value: &Value) -> Result<Binding, BindError> {
    let column_type = &column.column_type;
    let catalog_cast = || {
        column_type
            .catalog
            .as_ref()
            .map(|catalog| catalog.cast_target.clone())
            .ok_or_else(|| BindError::MissingCatalogType {
                column: column.name.clone(),
            })
    };
    Ok(match &column_type.kind {
        ColumnKind::Bool(BoolStorage::Native) => Binding::plain(ParamType::Bool),
        ColumnKind::Bool(BoolStorage::Integer) => Binding::plain(ParamType::Int64),
        ColumnKind::Integer(kind) => Binding::plain(integer_param_type(*kind)),
        ColumnKind::Decimal { .. } => Binding::plain(ParamType::Decimal),
        // money has no binary form the driver writes; a numeric parameter
        // cast to money keeps every digit.
        ColumnKind::Money { .. } => Binding::cast(ParamType::Decimal, SqlTypeExpr::from_catalog_text("money")),
        ColumnKind::Float(FloatWidth::F32) => Binding::plain(ParamType::Float32),
        ColumnKind::Float(FloatWidth::F64) => Binding::plain(ParamType::Float64),
        ColumnKind::Text {
            length: TextLength::Fixed(_),
        } => Binding::plain(ParamType::FixedText),
        // citext: a parameter typed as text would compare as text, case
        // and all.
        ColumnKind::Text { .. } if column_type.read_form == ReadForm::ServerText => {
            Binding::server_text(catalog_cast()?)
        }
        ColumnKind::Text { .. } => Binding::plain(ParamType::Text),
        ColumnKind::Bytes { .. } => Binding::plain(ParamType::Bytes),
        // A date or timestamp past chrono's last year is the server's own
        // text, which the server reads under a cast to the column's type.
        ColumnKind::Date | ColumnKind::Timestamp { .. } if matches!(value, Value::Other(_)) => {
            Binding::server_text(catalog_cast()?)
        }
        ColumnKind::Date => Binding::plain(ParamType::Date),
        ColumnKind::Time { with_offset: false, .. } => Binding::plain(ParamType::Time),
        ColumnKind::Time { with_offset: true, .. } => Binding::plain(ParamType::TimeTz),
        ColumnKind::Timestamp {
            zone: TemporalZone::Offset,
            ..
        } => Binding::plain(ParamType::TimestampTz),
        ColumnKind::Timestamp { .. } => Binding::plain(ParamType::Timestamp),
        ColumnKind::Interval(_) => Binding::plain(ParamType::Interval),
        ColumnKind::Uuid => Binding::plain(ParamType::Uuid),
        ColumnKind::Json { binary: false } => Binding::plain(ParamType::Json),
        ColumnKind::Json { binary: true } => Binding::plain(ParamType::JsonBinary),
        ColumnKind::BitString { .. } => Binding::cast(ParamType::Bits, SqlTypeExpr::from_catalog_text(BIT_CAST)),
        // A type only the server names binds as text cast to the type the
        // catalogue gave: guessing from the display name could pick the
        // wrong one.
        ColumnKind::Enum { .. }
        | ColumnKind::Network(_)
        | ColumnKind::Xml
        | ColumnKind::Spatial
        | ColumnKind::Variant
        | ColumnKind::Composite
        | ColumnKind::Array { .. }
        | ColumnKind::Other => Binding::server_text(catalog_cast()?),
    })
}

/// An array goes as the text the server casts to the column's own type.
fn server_input(value: Value, column: &ColumnType) -> Result<Value, BindError> {
    match value {
        Value::Array(elements) if matches!(column.kind, ColumnKind::Array { .. }) => {
            array_text(&elements, &column.name)
                .map(Value::Text)
                .map_err(|reason| BindError::Undecodable {
                    reason: format!("{reason:?}"),
                })
        }
        value => Ok(value),
    }
}

/// The number, and the cast to `"char"`, for a one-byte value whose own
/// text PostgreSQL 14 and older would read as a backslash.
fn one_byte_number(value: &Value, column: &ColumnType) -> Option<(i8, SqlTypeExpr)> {
    let Value::Text(text) = value else {
        return None;
    };
    let cast = &column.catalog.as_ref()?.cast_target;
    (cast.as_sql() == ONE_BYTE_CHAR)
        .then(|| high_char(text))
        .flatten()
        .map(|number| (number, cast.clone()))
}

fn integer_param_type(kind: IntegerKind) -> ParamType {
    match (kind.width, kind.signed) {
        (IntegerWidth::W8 | IntegerWidth::W16, true) | (IntegerWidth::W8, false) => ParamType::Int16,
        (IntegerWidth::W24 | IntegerWidth::W32, true) | (IntegerWidth::W16 | IntegerWidth::W24, false) => {
            ParamType::Int32
        }
        (IntegerWidth::W64 | IntegerWidth::W128 | IntegerWidth::W256, false) => ParamType::UInt64,
        (IntegerWidth::W64 | IntegerWidth::W128 | IntegerWidth::W256, true) | (IntegerWidth::W32, false) => {
            ParamType::Int64
        }
    }
}

fn literal(value: &Value, type_name: &str) -> Result<String, LiteralError> {
    Ok(match value {
        Value::Null => "NULL".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Int32(int) => int.to_string(),
        Value::Int(int) => int.to_string(),
        Value::UInt(int) => int.to_string(),
        Value::WideInt(int) => int.to_string(),
        Value::Float32(float) if float.is_finite() => float.to_string(),
        Value::Float64(float) if float.is_finite() => float.to_string(),
        Value::Float32(_) | Value::Float64(_) => {
            format!("{}::float8", quoted(&value_to_text(value).unwrap_or_default()))
        }
        Value::Decimal(decimal) if decimal.is_finite() => decimal.to_string(),
        Value::Decimal(decimal) => format!("{}::numeric", quoted(&decimal.to_string())),
        Value::Bytes(bytes) => format!("decode('{}', 'hex')", tablepro_core::hex::encode_lower(bytes)),
        Value::Bits(bits) => format!("B'{bits}'"),
        Value::Interval(interval) => format!("INTERVAL '{interval}'"),
        Value::Date(Temporal::Infinity)
        | Value::Timestamp(Temporal::Infinity)
        | Value::TimestampTz(Temporal::Infinity) => "'infinity'".to_owned(),
        Value::Date(Temporal::NegInfinity)
        | Value::Timestamp(Temporal::NegInfinity)
        | Value::TimestampTz(Temporal::NegInfinity) => "'-infinity'".to_owned(),
        Value::Undecodable(undecodable) => {
            return Err(LiteralError::Undecodable {
                reason: format!("{:?}", undecodable.reason),
            });
        }
        // The export's JSON array text is no array input PostgreSQL
        // reads, and ARRAY[...] would type text elements as text[],
        // which an int[] column refuses. A quoted array literal takes
        // the column's own type.
        Value::Array(elements) => {
            quoted(
                &array_text(elements, type_name).map_err(|reason| LiteralError::Undecodable {
                    reason: format!("{reason:?}"),
                })?,
            )
        }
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

/// A string literal that reads the same whatever
/// `standard_conforming_strings` is.
pub(crate) fn quoted(text: &str) -> String {
    escape_literal(text).trim_start().to_owned()
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{ColumnDefault, IntegerKind};
    use tablepro_core::value::SqlDecimal;

    use super::*;

    fn dialect() -> PgDialect {
        PgDialect::new(&ServerInfo::new("PostgreSQL", "18.0", 18, 0, 0))
    }

    fn column(kind: ColumnKind, catalog: Option<&str>) -> ColumnInfo {
        ColumnInfo {
            name: "c".to_owned(),
            column_type: ColumnType {
                name: catalog.unwrap_or("c").to_owned(),
                kind,
                catalog: catalog.map(|text| CatalogType {
                    declaration: SqlTypeExpr::from_catalog_text(text),
                    cast_target: SqlTypeExpr::from_catalog_text(text),
                }),
                dynamic_storage: true,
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

    fn bind(ordinal: usize, value: Value, column: &ColumnInfo) -> Result<Placeholder, BindError> {
        dialect().placeholder(ordinal, value, BindTarget::Column(column))
    }

    fn int(width: IntegerWidth) -> ColumnKind {
        ColumnKind::Integer(IntegerKind { width, signed: true })
    }

    #[test]
    fn a_null_binds_as_the_columns_own_type() {
        let cases = [
            (int(IntegerWidth::W32), ParamType::Int32),
            (int(IntegerWidth::W64), ParamType::Int64),
            (ColumnKind::Bool(BoolStorage::Native), ParamType::Bool),
            (ColumnKind::Date, ParamType::Date),
            (ColumnKind::Uuid, ParamType::Uuid),
            (
                ColumnKind::Decimal {
                    precision: Some(10),
                    scale: Some(2),
                },
                ParamType::Decimal,
            ),
            (
                ColumnKind::Timestamp {
                    fractional_digits: None,
                    zone: TemporalZone::Offset,
                },
                ParamType::TimestampTz,
            ),
        ];
        for (kind, expected) in cases {
            let placeholder = bind(0, Value::Null, &column(kind.clone(), None)).expect("a typed null");
            assert_eq!(placeholder.sql, "$1", "{kind:?}");
            assert_eq!(
                placeholder.param.as_ref().map(BoundParam::param_type),
                Some(&expected),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn server_named_types_cast_to_their_catalogue_type() {
        let mood = column(
            ColumnKind::Enum {
                labels: vec!["happy".to_owned()],
                multiple: false,
            },
            Some("mood"),
        );
        assert_eq!(
            bind(0, Value::Text("happy".to_owned()), &mood).map(|p| p.sql),
            Ok("$1::mood".to_owned())
        );

        let array = column(
            ColumnKind::Array {
                element: Box::new(int(IntegerWidth::W32)),
            },
            Some("integer[]"),
        );
        assert_eq!(
            bind(1, Value::Text("{1,2}".to_owned()), &array).map(|p| p.sql),
            Ok("$2::integer[]".to_owned())
        );

        let fixed = column(
            ColumnKind::Text {
                length: TextLength::Fixed(10),
            },
            Some("character(10)"),
        );
        assert_eq!(
            bind(0, Value::Text("a".to_owned()), &fixed)
                .ok()
                .and_then(|p| p.param.map(|param| param.param_type().clone())),
            Some(ParamType::FixedText)
        );

        let money = column(ColumnKind::Money { scale: None }, Some("money"));
        assert_eq!(
            bind(0, Value::Decimal("1.25".parse().expect("a decimal")), &money).map(|p| p.sql),
            Ok("$1::money".to_owned())
        );
    }

    #[test]
    fn text_into_a_uuid_is_a_bind_error() {
        let uuid = column(ColumnKind::Uuid, None);

        assert!(matches!(
            bind(0, Value::Text("not a uuid".to_owned()), &uuid),
            Err(BindError::ValueTypeMismatch { .. })
        ));
    }

    #[test]
    fn row_addresses_cast_back_to_their_own_types() {
        let dialect = dialect();
        let ctid = dialect
            .placeholder(
                0,
                Value::Text("(0,1)".to_owned()),
                BindTarget::EngineRowId(EngineRowIdPart::PostgresCtid),
            )
            .expect("a ctid");
        let oid = dialect
            .placeholder(
                1,
                Value::Int(16_384),
                BindTarget::EngineRowId(EngineRowIdPart::PostgresTableOid),
            )
            .expect("a tableoid");
        let xmin = dialect
            .placeholder(
                2,
                Value::Text("742".to_owned()),
                BindTarget::EngineRowId(EngineRowIdPart::PostgresXmin),
            )
            .expect("an xmin");

        assert_eq!(ctid.sql, "$1::tid");
        assert_eq!(oid.sql, "$2::oid");
        assert_eq!(xmin.sql, "$3::xid");
        assert_eq!(
            dialect.engine_row_id(EngineRowId::PostgresTableoidCtid),
            Some(
                r#""tableoid"::oid::int8 AS "__tablepro_row_oid", "ctid"::text AS "__tablepro_row_id", "xmin"::text AS "__tablepro_row_xmin""#
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_date_past_chronos_last_year_binds_as_the_servers_text() {
        let date = column(ColumnKind::Date, Some("date"));
        let far = Value::Other(Box::new(tablepro_core::value::OtherValue {
            type_name: "date".to_owned(),
            text: "5874897-12-31".to_owned(),
        }));

        let placeholder = bind(0, far, &date).expect("a far date");

        assert_eq!(placeholder.sql, "$1::date");
        assert_eq!(
            placeholder.param.as_ref().map(BoundParam::param_type),
            Some(&ParamType::ServerText(SqlTypeExpr::from_catalog_text("date")))
        );
        let near = bind(0, Value::Date(Temporal::Infinity), &date).expect("an infinite date");
        assert_eq!(near.sql, "$1", "a date chrono holds lost its binary form");
    }

    #[test]
    fn network_and_bit_values_bind_as_their_text() {
        let inet = column(
            ColumnKind::Network(tablepro_core::column::NetworkFamily::Inet),
            Some("inet"),
        );
        let placeholder = bind(
            0,
            Value::Other(Box::new(tablepro_core::value::OtherValue {
                type_name: "inet".to_owned(),
                text: "10.0.0.1".to_owned(),
            })),
            &inet,
        )
        .expect("an address");
        assert_eq!(placeholder.sql, "$1::inet");
        assert_eq!(
            placeholder.param.as_ref().map(BoundParam::param_type),
            Some(&ParamType::ServerText(SqlTypeExpr::from_catalog_text("inet")))
        );

        let bits = column(
            ColumnKind::BitString {
                length: Some(8),
                varying: false,
            },
            Some("bit"),
        );
        let placeholder =
            bind(0, Value::Bits(tablepro_core::value::BitString::from_u64(5, 8)), &bits).expect("a bit string");
        assert_eq!(placeholder.sql, "$1::varbit", "a cast to bit truncates to one bit");
        assert_eq!(
            placeholder.param.as_ref().map(BoundParam::param_type),
            Some(&ParamType::Bits)
        );
    }

    #[test]
    fn a_backslash_literal_uses_the_escape_form() {
        assert_eq!(literal(&Value::Text("a\\b".to_owned())), Ok("E'a\\\\b'".to_owned()));
        assert_eq!(literal(&Value::Text("it's".to_owned())), Ok("'it''s'".to_owned()));
        assert_eq!(
            literal(&Value::Decimal(SqlDecimal::nan())),
            Ok("'NaN'::numeric".to_owned())
        );
        assert_eq!(
            literal(&Value::Bytes(vec![0xab, 0x01])),
            Ok("decode('ab01', 'hex')".to_owned())
        );
        assert_eq!(literal(&Value::Date(Temporal::Infinity)), Ok("'infinity'".to_owned()));
    }

    fn literal(value: &Value) -> Result<String, LiteralError> {
        super::literal(value, "text")
    }

    #[test]
    fn an_array_is_an_array_literal_postgres_reads() {
        assert_eq!(
            literal(&Value::Array(vec![Value::Int(1), Value::Int(2), Value::Null])),
            Ok("'{1,2,NULL}'".to_owned())
        );
        assert_eq!(
            literal(&Value::Array(vec![
                Value::Text("a,b".to_owned()),
                Value::Text("NULL".to_owned()),
                Value::Text("say \"hi\"".to_owned()),
                Value::Text("it's".to_owned()),
            ])),
            Ok("E'{\"a,b\",\"NULL\",\"say \\\\\"hi\\\\\"\",it''s}'".to_owned())
        );
        assert_eq!(
            literal(&Value::Array(vec![
                Value::Array(vec![Value::Int(1), Value::Int(2)]),
                Value::Array(vec![Value::Int(3), Value::Int(4)]),
            ])),
            Ok("'{{1,2},{3,4}}'".to_owned())
        );
        assert_eq!(literal(&Value::Array(Vec::new())), Ok("'{}'".to_owned()));
        assert_eq!(
            literal(&Value::Array(vec![Value::Bytes(vec![0xab])])),
            Ok("E'{\"\\\\\\\\xab\"}'".to_owned())
        );
    }

    #[test]
    fn an_array_binds_as_text_cast_to_its_column() {
        let tags = column(
            ColumnKind::Array {
                element: Box::new(ColumnKind::Text {
                    length: TextLength::Unbounded,
                }),
            },
            Some("text[]"),
        );
        let bound = |elements: Vec<Value>| {
            let placeholder = bind(0, Value::Array(elements), &tags).expect("an array");
            assert_eq!(placeholder.sql, "$1::text[]");
            placeholder.param.map(|param| param.value().clone())
        };

        assert_eq!(bound(Vec::new()), Some(Value::Text("{}".to_owned())));
        assert_eq!(
            bound(vec![Value::Text("a,b".to_owned()), Value::Null]),
            Some(Value::Text("{\"a,b\",NULL}".to_owned()))
        );
        let unread = Value::Undecodable(Box::new(tablepro_core::value::UndecodedValue {
            type_name: "text".to_owned(),
            reason: tablepro_core::value::UndecodableReason::InvalidEncoding,
        }));
        assert!(matches!(
            bind(0, Value::Array(vec![unread]), &tags),
            Err(BindError::Undecodable { .. })
        ));
    }

    #[test]
    fn a_one_byte_char_above_ascii_goes_as_the_number_it_casts_from() {
        let mut kind = column(
            ColumnKind::Text {
                length: TextLength::Fixed(1),
            },
            Some("\"char\""),
        );
        kind.column_type.catalog = Some(CatalogType {
            declaration: SqlTypeExpr::from_catalog_text("\"char\""),
            cast_target: SqlTypeExpr::from_catalog_text(ONE_BYTE_CHAR),
        });
        let text = |text: &str| Value::Text(text.to_owned());
        let literal = |value: &str| dialect().literal(&text(value), &kind.column_type);

        assert_eq!(literal(""), Ok("''".to_owned()));
        assert_eq!(literal("r"), Ok("'r'".to_owned()));
        assert_eq!(literal("\\351"), Ok("(-23)::pg_catalog.\"char\"".to_owned()));
        assert_eq!(bind(0, text("r"), &kind).map(|p| p.sql), Ok("$1".to_owned()));
        let high = bind(0, text("\\351"), &kind).expect("a byte");
        assert_eq!(high.sql, "$1::pg_catalog.\"char\"");
        assert_eq!(high.param.map(|param| param.value().clone()), Some(Value::Int(-23)));

        let plain = column(
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            Some("text"),
        );
        assert_eq!(
            dialect().literal(&text("\\351"), &plain.column_type),
            Ok("E'\\\\351'".to_owned()),
            "text that looks like a byte is still text"
        );
    }

    #[test]
    fn a_type_with_no_like_is_searched_as_text_and_citext_as_itself() {
        let range = column(ColumnKind::Other, Some("int4range"));
        let mut citext = column(
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            Some("citext"),
        );
        citext.column_type.read_form = ReadForm::ServerText;

        assert_eq!(dialect().text_operand(&range), Some("\"c\"::text".to_owned()));
        assert_eq!(dialect().text_operand(&citext), None);
        assert_eq!(
            bind(0, Value::Text("Red".to_owned()), &citext).map(|p| p.sql),
            Ok("$1::citext".to_owned())
        );
    }

    #[test]
    fn like_and_keyset_spelling() {
        let dialect = dialect();
        assert_eq!(dialect.escape_like_text("50%_!"), "50!%!_!!");
        assert_eq!(
            dialect.row_value_after(
                &["\"a\"".to_owned(), "\"b\"".to_owned()],
                &["$1".to_owned(), "$2".to_owned()],
                KeysetDirection::Before
            ),
            "(\"a\", \"b\") < ($1, $2)"
        );
        assert_eq!(dialect.quote_identifier("a\"b"), "\"a\"\"b\"");
        assert!(dialect.ddl().is_some_and(|ddl| ddl.capabilities().partial_indexes));
    }

    #[test]
    fn history_withholds_statements_that_carry_credentials() {
        for sql in [
            "CREATE ROLE r LOGIN PASSWORD 'p'",
            "ALTER USER u WITH PASSWORD $$x$$",
            "CREATE USER MAPPING FOR u SERVER s OPTIONS (password 'b')",
            "CREATE SUBSCRIPTION s CONNECTION 'password=x' PUBLICATION p",
            "SELECT dblink_connect('password=x')",
            "ALTER SYSTEM SET primary_conninfo = 'password=x'",
            "SELECT 1; CREATE USER u PASSWORD 'p'",
            "DO $$ BEGIN CREATE ROLE app LOGIN PASSWORD 'p'; END $$",
            "DO $$ BEGIN EXECUTE 'CREATE ROLE app LOGIN PASSWORD ''p'''; END $$",
            "DO $$ BEGIN EXECUTE format('CREATE ROLE %I LOGIN PASSWORD %L', 'app', 'p'); END $$",
            "DO 'BEGIN CREATE ROLE r PASSWORD ''p''; END'",
            "CREATE FUNCTION f() RETURNS text AS 'SELECT dblink_connect(''password=x'')' LANGUAGE sql",
            "SELECT pgp_sym_encrypt('data', 'passphrase')",
            "SELECT pgp_sym_decrypt(secret, 'passphrase') FROM t",
            "UPDATE users SET pw = crypt('secret', gen_salt('bf'))",
            "SELECT u.id FROM users u JOIN credentials c ON crypt('secret', c.hash) = c.hash",
            "SELECT id FROM users WHERE EXISTS crypt('secret', hash)",
            "SELECT encrypt('data', 'key', 'aes')",
            "SELECT decrypt(secret, 'key', 'aes') FROM t",
            "SELECT encrypt_iv('data', 'key', 'iv', 'aes')",
            "SELECT decrypt_iv(secret, 'key', 'iv', 'aes') FROM t",
            "SELECT hmac('data', 'key', 'sha256')",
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
            "CREATE INDEX ON crypt (hash)",
            "CREATE TABLE IF NOT EXISTS crypt (hash text)",
            "SELECT encrypt, decrypt, hmac FROM settings",
            "CREATE TABLE hmac (id int)",
            "INSERT INTO encrypt_iv (id) VALUES (1)",
        ] {
            assert_eq!(dialect().history_recording(sql), HistoryRecording::Record, "{sql}");
        }
    }

    #[test]
    fn a_typed_filter_takes_no_backslash_where_plain_strings_escape() {
        use tablepro_core::sql_syntax::ExpressionSyntaxError;
        use tablepro_core::validate_raw_predicate;

        let escaping = dialect().with_string_escapes(true);
        assert_eq!(
            validate_raw_predicate(&escaping, r"path = 'C:\'"),
            Err(ExpressionSyntaxError::SessionDependentBackslash)
        );
        assert_eq!(validate_raw_predicate(&escaping, "path = 'C:/'"), Ok(()));
        assert_eq!(validate_raw_predicate(&dialect(), r"path = 'C:\'"), Ok(()));
    }

    #[test]
    fn an_insert_overrides_a_numbered_column_from_postgresql_10() {
        let nine = PgDialect::new(&ServerInfo::new("PostgreSQL", "9.6.24", 9, 624, 0));
        let ten = PgDialect::new(&ServerInfo::new("PostgreSQL", "10.0", 10, 0, 0));

        assert_eq!(nine.insert_overriding_clause(), None);
        assert_eq!(ten.insert_overriding_clause(), Some("OVERRIDING SYSTEM VALUE"));
        assert_eq!(dialect().insert_overriding_clause(), Some("OVERRIDING SYSTEM VALUE"));
        assert_eq!(dialect().identity_insert("\"t\"", true), None);
    }

    #[test]
    fn cockroachdb_gives_its_plans_as_text_under_the_drivers_ids() {
        use tablepro_core::DatabaseDriver;
        use tablepro_core::plan::ExplainPlanFormat;

        let cockroach = PgDialect::new(&crate::server_product::cockroach_info(
            "CockroachDB CCL v26.4.3 (aarch64-unknown-linux-gnu)",
        ));
        let variants = cockroach.explain_variants().expect("its own plans");
        let own = crate::PgDriver.explain_variants();

        assert!(
            variants
                .iter()
                .all(|variant| variant.format == ExplainPlanFormat::COCKROACH_TEXT)
        );
        let ids = |variants: &[ExplainVariant]| -> Vec<(&str, bool)> {
            variants
                .iter()
                .map(|variant| (variant.id, variant.runs_statement()))
                .collect()
        };
        assert_eq!(ids(variants), ids(own));
        assert!(dialect().explain_variants().is_none());
    }
}
