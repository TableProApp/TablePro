use clickhouse::query::Query;
use clickhouse::sql::Identifier;
use tablepro_core::ddl::DatabaseChoices;
use tablepro_core::meta::{ObjectDefinition, ObjectInfo, ObjectKind, ObjectScope, SchemaInfo};
use tablepro_core::sql_syntax::terminated;
use tablepro_core::{DriverError, UnsupportedFeature};

use crate::call_client::CallClient;
use crate::errors::{code, server_code};
use crate::result_reader::{CatalogRow, read_table};

/// The databases the server keeps for itself.
///
/// A slice, since serde writes a fixed-size array as a tuple, which the
/// server refuses for an `Array` parameter.
pub(crate) const SYSTEM_DATABASES: &[&str] = &["system", "INFORMATION_SCHEMA", "information_schema"];

/// Clusters of more than one server. A stock single server lists
/// `default` with its one host and has no Keeper, so ON CLUSTER would
/// fail there.
const CLUSTERS_SQL: &str = "SELECT cluster FROM system.clusters GROUP BY cluster HAVING count() > 1 ORDER BY cluster";

/// The clusters a new database or a truncate can run on. A login that
/// may not read `system.clusters` sees none, and runs on this server.
pub(crate) async fn fetch_database_choices(calls: &CallClient) -> Result<DatabaseChoices, DriverError> {
    let clusters = match read_table(calls.raw(CLUSTERS_SQL)?, None).await {
        Ok(result) => result
            .rows
            .iter()
            .map(|row| CatalogRow(row).text(0))
            .collect::<Result<Vec<_>, _>>()?,
        Err(error) if server_code(&error) == Some(code::ACCESS_DENIED) => Vec::new(),
        Err(error) => return Err(error),
    };
    Ok(DatabaseChoices {
        clusters,
        ..DatabaseChoices::default()
    })
}

/// Every database, with the session's own as the default.
pub(crate) async fn list_schemas(calls: &CallClient) -> Result<Vec<SchemaInfo>, DriverError> {
    let sql = "SELECT name, name = currentDatabase() FROM system.databases ORDER BY name";
    let result = read_table(calls.raw(sql)?, None).await?;
    result
        .rows
        .iter()
        .map(|row| {
            let row = CatalogRow(row);
            let name = row.text(0)?;
            Ok(SchemaInfo {
                is_system: SYSTEM_DATABASES.contains(&name.as_str()),
                is_default: row.flag(1)?,
                name,
            })
        })
        .collect()
}

/// Tables, views and dictionaries from `system.tables`, and the SQL
/// functions users defined. A function belongs to the server rather
/// than to a database, so it is listed with no schema, and only where
/// the scope is not one named database.
pub(crate) async fn list_objects(
    calls: &CallClient,
    scope: &ObjectScope,
    default_database: &str,
) -> Result<Vec<ObjectInfo>, DriverError> {
    let base = "SELECT database, name, engine FROM system.tables WHERE is_temporary = 0";
    let query = match scope {
        ObjectScope::DefaultSchema => calls
            .raw(&format!("{base} AND database = {{db:String}} ORDER BY name"))?
            .param("db", default_database),
        ObjectScope::Schema(database) => calls
            .raw(&format!("{base} AND database = {{db:String}} ORDER BY name"))?
            .param("db", database.as_str()),
        ObjectScope::AllSchemas => calls
            .raw(&format!(
                "{base} AND database NOT IN {{system:Array(String)}} ORDER BY database, name"
            ))?
            .param("system", SYSTEM_DATABASES),
    };
    let mut objects = Vec::new();
    for row in &read_table(query, None).await?.rows {
        let row = CatalogRow(row);
        objects.push(ObjectInfo::new(
            Some(row.text(0)?),
            row.text(1)?,
            kind_of_engine(&row.text(2)?),
        ));
    }
    if !matches!(scope, ObjectScope::Schema(_)) {
        let sql = "SELECT name FROM system.functions WHERE origin = 'SQLUserDefined' ORDER BY name";
        for row in &read_table(calls.raw(sql)?, None).await?.rows {
            objects.push(ObjectInfo::new(None, CatalogRow(row).text(0)?, ObjectKind::Function));
        }
    }
    Ok(objects)
}

/// `system.tables` leaves out a table the login holds no grant on. A
/// release without CHECK GRANT refuses the question.
pub(crate) async fn lists_every_table(
    calls: &CallClient,
    scope: &ObjectScope,
    default_database: &str,
) -> Result<bool, DriverError> {
    let database = match scope {
        ObjectScope::DefaultSchema => default_database,
        ObjectScope::Schema(database) => database.as_str(),
        ObjectScope::AllSchemas => return granted(calls.raw("CHECK GRANT SHOW TABLES ON *.*")?).await,
    };
    granted(
        calls
            .template("CHECK GRANT SHOW TABLES ON ?.*")?
            .bind(Identifier(database)),
    )
    .await
}

async fn granted(query: Query) -> Result<bool, DriverError> {
    let answer = read_table(query, None).await?;
    answer.rows.first().map_or(Ok(false), |row| CatalogRow(row).flag(0))
}

/// User-defined functions belong to no database, so the text runs in any tab.
pub(crate) async fn fetch_object_definition(
    calls: &CallClient,
    object: &ObjectInfo,
) -> Result<Option<ObjectDefinition>, DriverError> {
    if object.kind != ObjectKind::Function {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::ObjectDefinitions,
        });
    }
    let query = calls
        .raw("SELECT create_query FROM system.functions WHERE origin = 'SQLUserDefined' AND name = {name:String}")?
        .param("name", object.name.as_str());
    let Some(row) = read_table(query, None).await?.rows.into_iter().next() else {
        return Ok(None);
    };
    Ok(Some(ObjectDefinition {
        sql: terminated(&CatalogRow(&row).text(0)?),
        database: None,
        refusal: None,
    }))
}

fn kind_of_engine(engine: &str) -> ObjectKind {
    match engine {
        "View" | "LiveView" | "WindowView" => ObjectKind::View,
        "MaterializedView" => ObjectKind::MaterializedView,
        "Dictionary" => ObjectKind::Dictionary,
        _ => ObjectKind::Table,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_name_the_object_kind() {
        assert_eq!(kind_of_engine("MergeTree"), ObjectKind::Table);
        assert_eq!(kind_of_engine("ReplacingMergeTree"), ObjectKind::Table);
        assert_eq!(kind_of_engine("View"), ObjectKind::View);
        assert_eq!(kind_of_engine("MaterializedView"), ObjectKind::MaterializedView);
        assert_eq!(kind_of_engine("Dictionary"), ObjectKind::Dictionary);
    }
}
