//! What an opened file's own SQL may not do: change the settings that
//! write host files, or stand in for a built-in the driver and the app
//! call by name.

use tablepro_core::{DriverError, ServerCode, ServerDiagnostics};

use crate::errors::map_error;

// A view, macro, default or trigger runs no SET: it reaches settings only through table functions such as
// enable_logging() and enable_profiling(), which check these names against the lock. Every other setting stays open to
// the app and to the user's own SET. DuckDB refuses the last two in the list.
const LOCKED: [&str; 19] = [
    "enable_logging",
    "enabled_log_types",
    "disabled_log_types",
    "logging_level",
    "logging_mode",
    "logging_sink",
    "logging_storage",
    "log_query_path",
    "enable_profiling",
    "profiling_coverage",
    "profiling_output",
    "profile_output",
    "profiling_mode",
    "tracked_metrics",
    "profiling_renderer_settings",
    "active_grammar_extensions",
    "allow_extension_repositories",
    "allowed_configs",
    "lock_configuration",
];

// DuckDB looks a bare name up in the file's schemas before system.main, operators and the bodies of its own macros
// included, so a file macro under a built-in's name would run in place of every call the driver and the app make.
const PLANTED_NAMES: &str = "SELECT DISTINCT f.database_name, f.schema_name, f.function_name \
     FROM system.main.duckdb_functions() AS f \
     WHERE NOT f.internal AND system.main.lower(f.function_name) IN \
       (SELECT system.main.lower(b.function_name) FROM system.main.duckdb_functions() AS b WHERE b.internal) \
     ORDER BY ALL";

fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

pub(crate) fn lock_settings(connection: &duckdb::Connection) -> Result<(), DriverError> {
    let mut statement = connection
        .prepare("SELECT name FROM system.main.duckdb_settings()")
        .map_err(map_error)?;
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(map_error)?;
    let allowed: Vec<String> = names
        .iter()
        .filter(|name| !LOCKED.iter().any(|locked| locked.eq_ignore_ascii_case(name)))
        .map(|name| literal(name))
        .collect();
    connection
        .execute_batch(&format!(
            "SET allowed_configs = system.main.list_value({}); SET lock_configuration = true",
            allowed.join(", ")
        ))
        .map_err(map_error)
}

// Each as `catalog.schema.name`, limited to the catalogs in `only` when given.
pub(crate) fn planted_names(
    connection: &duckdb::Connection,
    only: Option<&[String]>,
) -> Result<Vec<String>, DriverError> {
    let mut statement = connection.prepare(PLANTED_NAMES).map_err(map_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(map_error)?;
    Ok(rows
        .into_iter()
        .filter(|(catalog, _, _)| only.is_none_or(|only| only.contains(catalog)))
        .map(|(catalog, schema, name)| format!("{catalog}.{schema}.{name}"))
        .collect())
}

pub(crate) fn planted_names_refused(names: &[String]) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(
        Some(ServerCode::DuckDb {
            error_type: "Permission".to_owned(),
        }),
        format!(
            "the database defines macros under the names of DuckDB built-ins, which would run in their place: {}",
            names.join(", ")
        ),
    ))
}

pub(crate) fn refuse_planted_names(connection: &duckdb::Connection) -> Result<(), DriverError> {
    let names = planted_names(connection, None)?;
    match names.is_empty() {
        true => Ok(()),
        false => Err(planted_names_refused(&names)),
    }
}

pub(crate) fn catalog_names(connection: &duckdb::Connection) -> Result<Vec<String>, DriverError> {
    let mut statement = connection
        .prepare("SELECT database_name FROM system.main.duckdb_databases()")
        .map_err(map_error)?;
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(map_error)
}
