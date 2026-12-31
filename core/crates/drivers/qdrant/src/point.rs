use serde_json::Value as Json;
use tablepro_core::column::{
    BoolStorage, ColumnDefault, ColumnInfo, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, ReadForm,
    ResultColumn, TextLength,
};
use tablepro_core::value::{JsonText, Value};

/// The key column. Every point has an id, and it is unique.
pub(crate) const ID_COLUMN: &str = "id";

/// Where a point's vectors are shown, as JSON, after its payload fields.
pub(crate) const VECTOR_COLUMN: &str = "vector";

/// A point as the scroll, query and retrieve answers carry it, a JSON
/// object of its id, its payload fields and its vectors.
pub(crate) type Point = Json;

/// The points of a `{ "points": [...] }` answer, or of an answer that is
/// itself an array of points.
pub(crate) fn points_of(result: &Json) -> Vec<Point> {
    let array = match result {
        Json::Object(_) => result.get("points").and_then(Json::as_array),
        Json::Array(array) => Some(array),
        _ => None,
    };
    array
        .map(|points| points.iter().filter(|point| point.is_object()).cloned().collect())
        .unwrap_or_default()
}

/// A point's payload as its field entries, in the order the object holds
/// them, or nothing where the point carries none.
fn payload(point: &Point) -> impl Iterator<Item = (&String, &Json)> {
    point
        .get("payload")
        .and_then(|value| match value {
            Json::Object(fields) => Some(fields),
            _ => None,
        })
        .into_iter()
        .flat_map(|fields| fields.iter())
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
        if point.get("vector").is_some_and(|vector| !vector.is_null()) {
            has_vector = true;
        }
        for (key, value) in payload(point) {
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
                return point.get("id").map_or(Value::Null, id_value);
            }
            if column.name == VECTOR_COLUMN {
                return point.get("vector").map_or(Value::Null, |vector| cell(vector, true));
            }
            match payload(point).find(|(name, _)| *name == &column.name) {
                None => Value::Null,
                Some((_, value)) => cell(value, matches!(column.column_type.kind, ColumnKind::Json { .. })),
            }
        })
        .collect()
}

pub(crate) fn result_columns(columns: &[ColumnInfo]) -> Vec<ResultColumn> {
    columns.iter().map(ColumnInfo::result_column).collect()
}

/// A point id as a cell: an integer id stays an integer, a UUID id a
/// UUID, and anything else its text.
fn id_value(id: &Json) -> Value {
    match id {
        Json::Number(number) if number.is_u64() => number.as_u64().map_or(Value::Null, Value::UInt),
        Json::Number(number) if number.is_i64() => number.as_i64().map_or(Value::Null, Value::Int),
        Json::String(text) => match uuid::Uuid::parse_str(text) {
            Ok(uuid) => Value::Uuid(uuid),
            Err(_) => Value::Text(text.clone()),
        },
        other => cell(other, false),
    }
}

/// A JSON value as a cell. `as_json` forces the Extended-JSON form for a
/// column the layout decided is JSON, so a value that reads plainly in
/// one row does not break the column's type in another.
fn cell(value: &Json, as_json: bool) -> Value {
    if as_json {
        return json_cell(value);
    }
    match value {
        Json::Null => Value::Null,
        Json::Bool(flag) => Value::Bool(*flag),
        Json::Number(number) if number.is_i64() => number.as_i64().map_or(Value::Null, Value::Int),
        Json::Number(number) if number.is_u64() => number.as_u64().map_or(Value::Null, Value::UInt),
        Json::Number(number) => number.as_f64().map_or(Value::Null, Value::Float64),
        Json::String(text) => Value::Text(text.clone()),
        Json::Array(_) | Json::Object(_) => json_cell(value),
    }
}

fn json_cell(value: &Json) -> Value {
    match JsonText::parse(value.to_string()) {
        Ok(text) => Value::Json(text),
        Err(_) => Value::Text(value.to_string()),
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
    fn of(value: &Json) -> Self {
        match value {
            Json::Null => Self::Empty,
            Json::Bool(_) => Self::Bool,
            Json::Number(number) if number.is_f64() => Self::Float,
            Json::Number(_) => Self::Int,
            Json::String(_) => Self::Str,
            Json::Array(_) | Json::Object(_) => Self::Json,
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
        serde_json::from_str(json).expect("a point")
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
    fn a_scroll_answer_lists_its_points_and_its_next_offset() {
        let result = serde_json::json!({ "points": [{"id": 1}, {"id": 2}], "next_page_offset": 2 });

        assert_eq!(points_of(&result).len(), 2);
        assert_eq!(next_page_offset(&result), Some(serde_json::json!(2)));
        assert_eq!(
            next_page_offset(&serde_json::json!({ "points": [], "next_page_offset": null })),
            None
        );
    }
}
