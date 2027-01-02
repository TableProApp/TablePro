//! Turning a collection's schema into the catalog the sidebar, the grid
//! and the structure tab read. Typesense has one flat namespace, so the
//! driver shows a single default schema and every collection as a table
//! in it.

use tablepro_core::ColumnInfo;
use tablepro_core::ddl::{ColumnAttributes, ColumnDefinition, PrimaryKeyConstraint, TableDefinition};
use tablepro_core::meta::{
    ObjectInfo, ObjectKind, RowCountEstimate, RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
};

use crate::api::Collection;
use crate::field_types::{self, ID};

/// The one schema the sidebar opens, which every collection sits in.
pub(crate) const DEFAULT_SCHEMA: &str = "default";

pub(crate) fn schemas() -> Vec<SchemaInfo> {
    vec![SchemaInfo {
        name: DEFAULT_SCHEMA.to_owned(),
        is_default: true,
        is_system: false,
    }]
}

pub(crate) fn objects(collections: &[Collection]) -> Vec<ObjectInfo> {
    collections
        .iter()
        .map(|collection| {
            ObjectInfo::new(
                Some(DEFAULT_SCHEMA.to_owned()),
                collection.name.clone(),
                ObjectKind::Table,
            )
        })
        .collect()
}

pub(crate) fn columns(collection: &Collection) -> Vec<ColumnInfo> {
    field_types::columns(&collection.fields)
}

pub(crate) fn row_identity() -> RowIdentity {
    RowIdentity::UniqueKey {
        columns: vec![ID.to_owned()],
    }
}

pub(crate) fn estimate(collection: &Collection) -> TableEstimate {
    TableEstimate {
        rows: RowCountEstimate::Exact(collection.num_documents),
        heap_blocks: None,
    }
}

/// The collection's default sorting field is the one piece of prose it
/// keeps, so it stands in for a table comment.
pub(crate) fn table_info(collection: &Collection) -> TableInfo {
    TableInfo {
        comment: collection
            .default_sorting_field
            .as_deref()
            .filter(|field| !field.is_empty())
            .map(|field| format!("Default sorting field: {field}")),
        data_bytes: None,
        index_bytes: None,
        total_bytes: None,
    }
}

pub(crate) fn table_definition(table: TableRef, collection: &Collection) -> TableDefinition {
    TableDefinition {
        table,
        columns: columns(collection)
            .into_iter()
            .map(|info| ColumnDefinition::new(info, ColumnAttributes::default()))
            .collect(),
        primary_key: Some(PrimaryKeyConstraint {
            name: None,
            columns: vec![ID.to_owned()],
        }),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        inbound_foreign_keys: Vec::new(),
        source: None,
        options: None,
        partitioning: None,
        unseen: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Field;

    fn collection() -> Collection {
        Collection {
            name: "books".to_owned(),
            num_documents: 42,
            fields: vec![Field {
                name: "title".to_owned(),
                field_type: "string".to_owned(),
                optional: false,
                facet: false,
            }],
            default_sorting_field: Some("ranking".to_owned()),
        }
    }

    #[test]
    fn a_collection_is_a_table_in_the_default_schema() {
        let objects = objects(std::slice::from_ref(&collection()));

        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].schema.as_deref(), Some(DEFAULT_SCHEMA));
        assert_eq!(objects[0].kind, ObjectKind::Table);
    }

    #[test]
    fn the_estimate_is_the_exact_document_count() {
        assert_eq!(estimate(&collection()).rows, RowCountEstimate::Exact(42));
    }

    #[test]
    fn the_definition_keys_on_id() {
        let definition = table_definition(TableRef::new(Some(DEFAULT_SCHEMA.to_owned()), "books"), &collection());

        assert_eq!(definition.columns.len(), 2);
        assert_eq!(definition.primary_key.map(|key| key.columns), Some(vec![ID.to_owned()]));
    }
}
