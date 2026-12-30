use crate::column::{ColumnKind, ColumnType};
use crate::value::Value;

use super::parse_filter_text;

/// The array a grid copy and the result store write as JSON, whose items
/// are each element's text (`value_text`). Each is read back by the
/// element's kind: a number stays a number and a binary value its bytes.
///
/// An item of another JSON type is refused. No copy writes one, and a
/// number would lose its digits on the way through JSON.
pub fn array_from_json(text: &str, column: &ColumnType) -> Option<Value> {
    items(&serde_json::from_str(text).ok()?, &element_of(column))
}

fn items(json: &serde_json::Value, element: &ColumnType) -> Option<Value> {
    let serde_json::Value::Array(list) = json else {
        return None;
    };
    list.iter()
        .map(|item| match item {
            serde_json::Value::Null => Some(Value::Null),
            serde_json::Value::String(text) => {
                Some(parse_filter_text(text, element).unwrap_or_else(|_| Value::Text(text.clone())))
            }
            // An inner dimension, which a declared kind such as PostgreSQL's int4[][] does not name again.
            serde_json::Value::Array(_) => items(item, &element_of(element)),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .map(Value::Array)
}

fn element_of(column: &ColumnType) -> ColumnType {
    match &column.kind {
        ColumnKind::Array { element } => ColumnType {
            kind: (**element).clone(),
            ..column.clone()
        },
        _ => column.clone(),
    }
}
