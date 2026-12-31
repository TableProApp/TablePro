use tablepro_core::ColumnInfo;
use tablepro_core::column::{
    BoolStorage, ColumnDefault, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, ReadForm, SqlExpression,
    TextLength,
};

use crate::api::Field;

/// The name of the field every document is keyed by.
pub(crate) const ID: &str = "id";

/// The column type for one of Typesense's field types. An array, a
/// geo type, an object or an `auto` field holds a value the grid shows
/// and edits as JSON; the scalar types map to their own kind.
pub(crate) fn column_type(field_type: &str) -> ColumnType {
    let kind = match field_type {
        "string" | "string*" => ColumnKind::Text {
            length: TextLength::Unbounded,
        },
        "int32" => ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W32,
            signed: true,
        }),
        "int64" => ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        }),
        "float" => ColumnKind::Float(FloatWidth::F64),
        "bool" => ColumnKind::Bool(BoolStorage::Native),
        _ => ColumnKind::Json { binary: false },
    };
    ColumnType {
        name: field_type.to_owned(),
        kind,
        catalog: None,
        dynamic_storage: false,
        read_form: ReadForm::Native,
    }
}

/// A schema field as a column of the collection's grid.
pub(crate) fn field_column(field: &Field) -> ColumnInfo {
    ColumnInfo {
        name: field.name.clone(),
        column_type: column_type(&field.field_type),
        nullable: field.optional,
        primary_key: false,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: field.facet.then(|| "facet".to_owned()),
    }
}

/// The `id` column. Every document has one and it is unique; a new
/// document left without one is assigned a string id by the server, so
/// the grid leaves it out of an insert unless the user types it.
pub(crate) fn id_column() -> ColumnInfo {
    ColumnInfo {
        name: ID.to_owned(),
        column_type: column_type("string"),
        nullable: false,
        primary_key: true,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::Expression(SqlExpression::from_catalog_text("auto")),
        comment: None,
    }
}

/// Every column of a collection: the key first, then the schema's fields
/// in their declared order, dropping any second `id` the schema repeats.
pub(crate) fn columns(fields: &[Field]) -> Vec<ColumnInfo> {
    let mut columns = vec![id_column()];
    columns.extend(fields.iter().filter(|field| field.name != ID).map(field_column));
    columns
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, field_type: &str, optional: bool) -> Field {
        Field {
            name: name.to_owned(),
            field_type: field_type.to_owned(),
            optional,
            facet: false,
        }
    }

    #[test]
    fn scalars_map_to_their_kind_and_the_rest_to_json() {
        assert!(matches!(column_type("int32").kind, ColumnKind::Integer(_)));
        assert!(matches!(column_type("int64").kind, ColumnKind::Integer(_)));
        assert!(matches!(column_type("float").kind, ColumnKind::Float(_)));
        assert!(matches!(column_type("bool").kind, ColumnKind::Bool(_)));
        assert!(matches!(column_type("string").kind, ColumnKind::Text { .. }));
        assert!(matches!(column_type("string[]").kind, ColumnKind::Json { .. }));
        assert!(matches!(column_type("geopoint").kind, ColumnKind::Json { .. }));
        assert!(matches!(column_type("object").kind, ColumnKind::Json { .. }));
        assert!(matches!(column_type("auto").kind, ColumnKind::Json { .. }));
    }

    #[test]
    fn the_key_leads_and_is_unique() {
        let schema = [
            field("id", "string", false),
            field("title", "string", false),
            field("tags", "string[]", true),
        ];
        let columns = columns(&schema);

        assert_eq!(columns.len(), 3);
        assert_eq!(columns[0].name, ID);
        assert!(columns[0].primary_key && !columns[0].nullable);
        assert!(columns[0].default.needs_server_evaluation());
        assert_eq!(columns[1].name, "title");
        assert!(!columns[1].nullable);
        assert!(columns[2].nullable);
    }
}
