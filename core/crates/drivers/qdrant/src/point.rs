use std::collections::BTreeMap;

use serde_json::Value as Json;
use serde_json::value::RawValue;
use tablepro_core::column::{
    BoolStorage, ColumnDefault, ColumnInfo, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, ReadForm,
    ResultColumn, TextLength,
};
use tablepro_core::value::{JsonText, Value};

/// The key column. Every point has an id, and it is unique.
pub(crate) const ID_COLUMN: &str = "id";

/// Where a point's vectors are shown, as JSON, after its payload fields.
pub(crate) const VECTOR_COLUMN: &str = "vector";

/// A point as the scroll, query and retrieve answers carry it. Its id,
/// payload fields and vectors are kept as their raw JSON text, so a cell
/// shows the server's own digits and key order instead of a reserialized
/// `serde_json::Value`, which rounds a wide number and sorts an object's
/// keys.
pub(crate) struct Point {
    id: Option<Box<RawValue>>,
    payload: BTreeMap<String, Box<RawValue>>,
    vector: Option<Box<RawValue>>,
}

impl Point {
    fn has_vector(&self) -> bool {
        self.vector.is_some()
    }

    fn payload_entries(&self) -> impl Iterator<Item = (&String, &RawValue)> {
        self.payload.iter().map(|(key, value)| (key, &**value))
    }

    fn payload_field(&self, name: &str) -> Option<&RawValue> {
        self.payload.get(name).map(|value| &**value)
    }
}

/// Parse one point, keeping every value as its raw JSON text. A null or
/// absent vector reads as none, matching a point that carries no vector.
fn parse_point(raw: &RawValue) -> Option<Point> {
    let mut fields: BTreeMap<String, Box<RawValue>> = serde_json::from_str(raw.get()).ok()?;
    let payload = fields
        .remove("payload")
        .and_then(|payload| serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(payload.get()).ok())
        .unwrap_or_default();
    let vector = fields
        .remove("vector")
        .filter(|vector| lead(vector).is_some_and(|byte| byte != b'n'));
    Some(Point {
        id: fields.remove("id"),
        payload,
        vector,
    })
}

/// The first meaningful byte of a raw JSON value, which tells null, bool,
/// string, number, array and object apart without decoding it.
fn lead(raw: &RawValue) -> Option<u8> {
    raw.get().bytes().find(|byte| !byte.is_ascii_whitespace())
}

/// The points of a `{ "points": [...] }` answer, or of an answer that is
/// itself an array of points. Only object elements become points.
pub(crate) fn points_of(result: &RawValue) -> Vec<Point> {
    let raws: Vec<Box<RawValue>> = match lead(result) {
        Some(b'[') => serde_json::from_str(result.get()).unwrap_or_default(),
        Some(b'{') => serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(result.get())
            .ok()
            .and_then(|mut map| map.remove("points"))
            .and_then(|points| serde_json::from_str(points.get()).ok())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    raws.iter().filter_map(|raw| parse_point(raw)).collect()
}

/// The `next_page_offset` a scroll answer carries, which is non-null when
/// the collection holds more points past this page.
pub(crate) fn next_page_offset(result: &Json) -> Option<Json> {
    match result.get("next_page_offset") {
        Some(Json::Null) | None => None,
        Some(offset) => Some(offset.clone()),
    }
}

/// The columns a sample of points lays out: `id` first, then every
/// payload field in the order the points first show it, then `vector`
/// where any point carries one.
pub(crate) fn columns(points: &[Point]) -> Vec<ColumnInfo> {
    let mut order: Vec<String> = Vec::new();
    let mut shapes: Vec<Shape> = Vec::new();
    let mut has_vector = false;
    for point in points {
        if point.has_vector() {
            has_vector = true;
        }
        for (key, value) in point.payload_entries() {
            match order.iter().position(|known| known == key) {
                Some(index) => shapes[index] = shapes[index].merge(Shape::of(value)),
                None => {
                    order.push(key.clone());
                    shapes.push(Shape::of(value));
                }
            }
        }
    }
    let mut columns = vec![id_column()];
    columns.extend(
        order
            .iter()
            .zip(&shapes)
            .map(|(name, shape)| payload_column(name, *shape)),
    );
    if has_vector {
        columns.push(vector_column());
    }
    columns
}

/// A point as a row of the columns `columns` lists: the id, each payload
/// field, null where the point has none, and its vectors as JSON.
pub(crate) fn row(point: &Point, columns: &[ColumnInfo]) -> Vec<Value> {
    columns
        .iter()
        .map(|column| {
            if column.name == ID_COLUMN {
                return point.id.as_deref().map_or(Value::Null, id_value);
            }
            if column.name == VECTOR_COLUMN {
                return point.vector.as_deref().map_or(Value::Null, |vector| cell(vector, true));
            }
            match point.payload_field(&column.name) {
                None => Value::Null,
                Some(value) => cell(value, matches!(column.column_type.kind, ColumnKind::Json { .. })),
            }
        })
        .collect()
}

pub(crate) fn result_columns(columns: &[ColumnInfo]) -> Vec<ResultColumn> {
    columns.iter().map(ColumnInfo::result_column).collect()
}

/// A point id as a cell: an integer id stays an integer, a UUID id a
/// UUID, and anything else its text.
fn id_value(id: &RawValue) -> Value {
    match lead(id) {
        None | Some(b'n') => Value::Null,
        Some(b'"') => match serde_json::from_str::<String>(id.get()) {
            Ok(text) => match uuid::Uuid::parse_str(&text) {
                Ok(uuid) => Value::Uuid(uuid),
                Err(_) => Value::Text(text),
            },
            Err(_) => json_cell(id),
        },
        Some(_) => {
            let digits = id.get().trim();
            if let Ok(number) = digits.parse::<u64>() {
                Value::UInt(number)
            } else if let Ok(number) = digits.parse::<i64>() {
                Value::Int(number)
            } else {
                cell(id, false)
            }
        }
    }
}

/// A raw JSON value as a cell. `as_json` forces the JSON form for a
/// column the layout decided is JSON, so a value that reads plainly in
/// one row does not break the column's type in another.
fn cell(value: &RawValue, as_json: bool) -> Value {
    if as_json {
        return json_cell(value);
    }
    match lead(value) {
        None | Some(b'n') => Value::Null,
        Some(b't') => Value::Bool(true),
        Some(b'f') => Value::Bool(false),
        Some(b'"') => match serde_json::from_str::<String>(value.get()) {
            Ok(text) => Value::Text(text),
            Err(_) => json_cell(value),
        },
        Some(b'[' | b'{') => json_cell(value),
        Some(_) => number_cell(value),
    }
}

/// A raw JSON number as a cell, kept an integer where it fits and read as
/// a float otherwise.
fn number_cell(value: &RawValue) -> Value {
    let digits = value.get().trim();
    if let Ok(number) = digits.parse::<i64>() {
        Value::Int(number)
    } else if let Ok(number) = digits.parse::<u64>() {
        Value::UInt(number)
    } else if let Ok(number) = digits.parse::<f64>() {
        Value::Float64(number)
    } else {
        json_cell(value)
    }
}

/// A JSON cell straight from the server's text, so its digits and key
/// order are the ones the server sent.
fn json_cell(value: &RawValue) -> Value {
    let text = value.get().trim();
    match JsonText::parse(text.to_owned()) {
        Ok(json) => Value::Json(json),
        Err(_) => Value::Text(text.to_owned()),
    }
}

/// The type a payload field's values share, as the grid treats it. A
/// field of one scalar type keeps it; a field that mixes types or holds
/// an object or array is JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Empty,
    Int,
    Float,
    Bool,
    Str,
    Json,
}

impl Shape {
    fn of(value: &RawValue) -> Self {
        match lead(value) {
            None | Some(b'n') => Self::Empty,
            Some(b't' | b'f') => Self::Bool,
            Some(b'"') => Self::Str,
            Some(b'[' | b'{') => Self::Json,
            Some(_) if value.get().bytes().any(|byte| matches!(byte, b'.' | b'e' | b'E')) => Self::Float,
            Some(_) => Self::Int,
        }
    }

    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Empty, shape) | (shape, Self::Empty) => shape,
            (left, right) if left == right => left,
            // An int beside a float reads as a number, not as JSON.
            (Self::Int, Self::Float) | (Self::Float, Self::Int) => Self::Float,
            _ => Self::Json,
        }
    }

    fn column_type(self) -> ColumnType {
        let kind = match self {
            Self::Int => ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W64,
                signed: true,
            }),
            Self::Float => ColumnKind::Float(FloatWidth::F64),
            Self::Bool => ColumnKind::Bool(BoolStorage::Native),
            Self::Str => ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            Self::Empty | Self::Json => ColumnKind::Json { binary: false },
        };
        let name = match self {
            Self::Int => "integer",
            Self::Float => "float",
            Self::Bool => "bool",
            Self::Str => "keyword",
            Self::Empty | Self::Json => "json",
        };
        ColumnType {
            name: name.to_owned(),
            kind,
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        }
    }
}

fn id_column() -> ColumnInfo {
    ColumnInfo {
        name: ID_COLUMN.to_owned(),
        column_type: ColumnType::untyped_text("id"),
        nullable: false,
        primary_key: true,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        // Qdrant assigns no id: a new point carries one the user typed.
        default: ColumnDefault::None,
        comment: None,
    }
}

fn payload_column(name: &str, shape: Shape) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        column_type: shape.column_type(),
        nullable: true,
        primary_key: false,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}

fn vector_column() -> ColumnInfo {
    ColumnInfo {
        name: VECTOR_COLUMN.to_owned(),
        column_type: ColumnType {
            name: "vector".to_owned(),
            kind: ColumnKind::Json { binary: false },
            catalog: None,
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

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build answers with json!; key order is irrelevant to the assertions"
    )]

    use super::*;

    fn point(json: &str) -> Point {
        let raw = RawValue::from_string(json.to_owned()).expect("raw json");
        parse_point(&raw).expect("a point")
    }

    #[test]
    fn columns_are_id_then_payload_fields_then_vector() {
        let points = [
            point(r#"{"id": 1, "payload": {"city": "London", "count": 3}, "vector": [0.1, 0.2]}"#),
            point(r#"{"id": 2, "payload": {"count": 4, "active": true}}"#),
        ];

        let columns = columns(&points);

        let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        assert_eq!(names, ["id", "city", "count", "active", "vector"]);
        assert!(columns[0].primary_key && !columns[0].nullable);
        assert_eq!(columns[2].column_type.name, "integer");
        assert_eq!(columns[3].column_type.name, "bool");
    }

    #[test]
    fn a_field_of_two_types_reads_as_json() {
        let points = [
            point(r#"{"id": 1, "payload": {"tag": "a"}}"#),
            point(r#"{"id": 2, "payload": {"tag": 7}}"#),
        ];

        let columns = columns(&points);

        assert!(matches!(columns[1].column_type.kind, ColumnKind::Json { .. }));
    }

    #[test]
    fn a_row_fills_missing_fields_with_null_and_keeps_the_id() {
        let points = [point(r#"{"id": 5, "payload": {"city": "Paris"}}"#)];
        let columns = columns(&points);

        let row = row(&points[0], &columns);

        assert_eq!(row[0], Value::UInt(5));
        assert_eq!(row[1], Value::Text("Paris".to_owned()));
    }

    #[test]
    fn a_uuid_id_reads_as_a_uuid() {
        let points = [point(
            r#"{"id": "550e8400-e29b-41d4-a716-446655440000", "payload": {}}"#,
        )];
        let columns = columns(&points);

        assert!(matches!(row(&points[0], &columns)[0], Value::Uuid(_)));
    }

    #[test]
    fn a_json_cell_keeps_the_servers_digits_and_key_order() {
        // A wide integer past f64, a high-precision float, and keys that
        // are not alphabetical: all must survive to the cell verbatim.
        let field =
            r#"{"zebra": 123456789012345678901234567890, "alpha": 3.141592653589793238462643383279, "beef": 1}"#;
        let json = r#"{"id": 1, "payload": {"doc": "#.to_owned() + field + "}}";
        let points = [point(&json)];

        let columns = columns(&points);
        let doc = columns
            .iter()
            .position(|column| column.name == "doc")
            .expect("a doc column");
        assert!(matches!(columns[doc].column_type.kind, ColumnKind::Json { .. }));

        match &row(&points[0], &columns)[doc] {
            Value::Json(text) => assert_eq!(text.as_str(), field),
            other => panic!("expected a JSON cell, got {other:?}"),
        }
    }

    #[test]
    fn a_scroll_answer_lists_its_points_and_its_next_offset() {
        let raw = RawValue::from_string(r#"{"points": [{"id": 1}, {"id": 2}], "next_page_offset": 2}"#.to_owned())
            .expect("raw json");
        assert_eq!(points_of(&raw).len(), 2);

        let result = serde_json::json!({ "points": [{"id": 1}, {"id": 2}], "next_page_offset": 2 });
        assert_eq!(next_page_offset(&result), Some(serde_json::json!(2)));
        assert_eq!(
            next_page_offset(&serde_json::json!({ "points": [], "next_page_offset": null })),
            None
        );
    }
}
