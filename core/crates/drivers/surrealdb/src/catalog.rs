//! The sidebar and the structure tab, from SurrealDB's `INFO FOR` and a
//! sample of records.
//!
//! A namespace holds databases, a database holds tables. `INFO FOR DB`
//! names the tables and `INFO FOR TABLE` their declared fields and
//! indexes; a schemaless table's columns are the union of a sample of its
//! records, the record id first.

use serde_json::Value as Json;
use tablepro_core::DriverError;
use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType};
use tablepro_core::meta::{IndexInfo, IndexKey, ObjectInfo, ObjectKind, SchemaInfo};
use tablepro_net::http::RequestStage;

use crate::endpoint::SurrealEndpoint;
use crate::execute::{as_value, run_sql};
use crate::rows::ID;
use crate::scope::Scope;

/// How many records a schemaless table's columns are read from.
const SAMPLE: usize = 50;

/// The databases of the connection's namespace, the current one marked
/// default.
pub(crate) async fn list_databases(
    endpoint: &SurrealEndpoint,
    scope: &Scope,
    current: Option<&str>,
) -> Result<Vec<SchemaInfo>, DriverError> {
    let info = as_value(&run_sql(endpoint, scope, "INFO FOR NS;", RequestStage::Statement).await?);
    Ok(named(&info, "databases")
        .into_iter()
        .map(|name| SchemaInfo {
            is_default: current == Some(name.as_str()),
            is_system: false,
            name,
        })
        .collect())
}

/// The tables of a database.
pub(crate) async fn list_tables(endpoint: &SurrealEndpoint, scope: &Scope) -> Result<Vec<ObjectInfo>, DriverError> {
    let info = as_value(&run_sql(endpoint, scope, "INFO FOR DB;", RequestStage::Statement).await?);
    Ok(named(&info, "tables")
        .into_iter()
        .map(|name| ObjectInfo::new(scope.database.clone(), name, ObjectKind::Table))
        .collect())
}

/// A table's columns: its declared fields, then the fields a sample of its
/// records holds, the id first.
pub(crate) async fn fetch_columns(
    endpoint: &SurrealEndpoint,
    scope: &Scope,
    table: &str,
) -> Result<Vec<ColumnInfo>, DriverError> {
    let declared = table_info(endpoint, scope, table).await?;
    let declared_fields = named(&declared, "fields");
    let sample = as_value(
        &run_sql(
            endpoint,
            scope,
            &format!("SELECT * FROM {} LIMIT {SAMPLE};", quote(table)),
            RequestStage::Statement,
        )
        .await?,
    );
    let mut names = vec![ID.to_owned()];
    for name in declared_fields.into_iter().chain(sampled_fields(&sample)) {
        if name != ID && !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names.into_iter().map(column).collect())
}

/// A table's indexes, from `INFO FOR TABLE`.
pub(crate) async fn fetch_indexes(
    endpoint: &SurrealEndpoint,
    scope: &Scope,
    table: &str,
) -> Result<Vec<IndexInfo>, DriverError> {
    let info = table_info(endpoint, scope, table).await?;
    Ok(named(&info, "indexes")
        .into_iter()
        .map(|name| IndexInfo {
            keys: vec![IndexKey::Column {
                name: name.clone(),
                descending: false,
            }],
            name,
            schema: None,
            unique: false,
            primary: false,
            predicate: None,
            definition: None,
            constraint: None,
        })
        .collect())
}

async fn table_info(endpoint: &SurrealEndpoint, scope: &Scope, table: &str) -> Result<Json, DriverError> {
    Ok(as_value(
        &run_sql(
            endpoint,
            scope,
            &format!("INFO FOR TABLE {};", quote(table)),
            RequestStage::Statement,
        )
        .await?,
    ))
}

/// The keys of an `INFO FOR` sub-object, such as `tables` or `fields`.
fn named(info: &Json, key: &str) -> Vec<String> {
    let Json::Object(object) = info else {
        return Vec::new();
    };
    let Some(Json::Object(entries)) = object.get(key) else {
        return Vec::new();
    };
    entries.keys().cloned().collect()
}

/// The fields a `SELECT *` sample holds, in first-seen order.
fn sampled_fields(sample: &Json) -> Vec<String> {
    let mut fields = Vec::new();
    let Json::Array(records) = sample else {
        return fields;
    };
    for record in records {
        let Json::Object(object) = record else { continue };
        for key in object.keys() {
            if !fields.iter().any(|known| known == key) {
                fields.push(key.clone());
            }
        }
    }
    fields
}

fn column(name: String) -> ColumnInfo {
    let id = name == ID;
    ColumnInfo {
        column_type: ColumnType::unknown(),
        nullable: !id,
        primary_key: id,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
        name,
    }
}

/// A table name as a SurrealQL identifier.
fn quote(name: &str) -> String {
    let escaped = name.replace('\\', "\\\\").replace('`', "\\`");
    format!("`{escaped}`")
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build answers with json!; key order is irrelevant to the assertions"
    )]

    use serde_json::json;

    use super::*;

    #[test]
    fn info_keys_are_read_from_their_sub_object() {
        let info = json!({ "tables": { "person": "DEFINE TABLE person", "pet": "DEFINE TABLE pet" } });
        let mut tables = named(&info, "tables");
        tables.sort();
        assert_eq!(tables, ["person", "pet"]);
        assert!(named(&info, "fields").is_empty());
    }

    #[test]
    fn a_sample_lists_its_fields_id_first_through_fetch_logic() {
        let sample = json!([{ "id": "person:ann", "name": "Ann" }, { "id": "person:bo", "age": 3 }]);
        assert_eq!(sampled_fields(&sample), ["id", "name", "age"]);
        let id = column("id".to_owned());
        assert!(id.primary_key && !id.nullable);
    }
}
