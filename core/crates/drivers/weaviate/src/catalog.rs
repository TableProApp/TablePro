//! The sidebar's schemas, collections and columns, read from
//! `/v1/schema`. Weaviate has no databases, so the tree lists one group,
//! `default`, of classes.

use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType};
use tablepro_core::meta::{ObjectInfo, ObjectKind, RowCountEstimate, SchemaInfo, TableEstimate};
use tablepro_core::DriverError;

use crate::client::WeaviateClient;
use crate::object::{self, ID_COLUMN, VECTOR_COLUMN, WeaviateClass};

/// The one group the tree lists classes under.
pub(crate) const GROUP: &str = "default";

pub(crate) fn databases() -> Vec<SchemaInfo> {
    vec![SchemaInfo {
        name: GROUP.to_owned(),
        is_default: true,
        is_system: false,
    }]
}

/// Every class as a table under the group.
pub(crate) async fn collections(client: &WeaviateClient) -> Result<Vec<ObjectInfo>, DriverError> {
    let mut objects: Vec<ObjectInfo> = object::schema(client)
        .await?
        .into_iter()
        .map(|class| ObjectInfo {
            schema: Some(GROUP.to_owned()),
            name: class.class,
            kind: ObjectKind::Table,
            parent_table: None,
        })
        .collect();
    objects.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(objects)
}

/// A class's columns: the object `id` first as the key, then each
/// property, then the stored vector, which is read only.
pub(crate) fn columns(class: &WeaviateClass) -> Vec<ColumnInfo> {
    let mut columns = vec![ColumnInfo {
        name: ID_COLUMN.to_owned(),
        column_type: ColumnType::untyped_text("uuid"),
        nullable: false,
        primary_key: true,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }];
    for property in &class.properties {
        columns.push(ColumnInfo {
            name: property.name.clone(),
            column_type: ColumnType::untyped_text(property.type_name()),
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        });
    }
    columns.push(ColumnInfo {
        name: VECTOR_COLUMN.to_owned(),
        column_type: ColumnType::untyped_text("vector"),
        nullable: true,
        primary_key: false,
        is_auto_increment: false,
        // The vector is computed by the vectorizer or set on write by the
        // client, never edited in the grid.
        is_generated: true,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    });
    columns
}

/// A class's object count, read exactly from `Aggregate { meta { count } }`.
pub(crate) async fn estimate(client: &WeaviateClient, class: &str) -> Result<TableEstimate, DriverError> {
    let rows = object::count(client, class).await?;
    Ok(TableEstimate {
        rows: RowCountEstimate::Approximate(rows),
        heap_blocks: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::WeaviateProperty;

    fn class() -> WeaviateClass {
        WeaviateClass {
            class: "Article".to_owned(),
            properties: vec![WeaviateProperty {
                name: "title".to_owned(),
                data_type: vec!["text".to_owned()],
            }],
        }
    }

    #[test]
    fn the_group_is_the_one_default_schema() {
        let schemas = databases();
        assert_eq!(schemas.len(), 1);
        assert!(schemas[0].is_default && !schemas[0].is_system);
    }

    #[test]
    fn columns_are_id_then_properties_then_vector() {
        let columns = columns(&class());
        let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
        assert_eq!(names, [ID_COLUMN, "title", VECTOR_COLUMN]);
        assert!(columns[0].primary_key && !columns[0].nullable);
        assert!(columns.last().unwrap().is_generated);
    }
}
