//! The catalogue reads behind the sidebar, the grid and the structure
//! tab. Every one is a bound query over information_schema, so a table
//! name never becomes SQL, but for `SHOW CREATE`, which takes no
//! parameter: it gets a name the catalogue listed, quoted by the dialect.

use std::collections::HashMap;

use futures_util::TryStreamExt;
use sqlx::mysql::{MySqlConnection, MySqlDatabaseError};
use sqlx::{AssertSqlSafe, Executor as _, Row as _};
use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnKind, SqlExpression, TemporalZone};
use tablepro_core::ddl::{
    CharacterSet, ColumnDefinition, DatabaseChoices, DatabaseDefaults, ForeignKeyDetails, InboundForeignKey,
    OutboundForeignKey, PrimaryKeyConstraint, ReferentialAction, TableDefinition, TableOptions, TableSource,
    UnmodeledAttribute,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{
    EditorRefusal, IndexInfo, IndexKey, ObjectDefinition, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate,
    RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef,
};
use tablepro_core::sql_syntax::{mysql_program_script, terminated};
use tablepro_core::{DriverError, ForeignKeyInfo, UnsupportedFeature, Value};

use crate::catalog::{
    CHARACTER_SETS_SQL, COLLATIONS_SQL, COLUMN_COMPARISONS_SQL, COLUMN_ENGINE_ATTRIBUTES_SQL, CatalogCells,
    ColumnCheck, FULL_COLLATION_NAMES_SQL, FULL_COLLATIONS_SQL, INBOUND_FOREIGN_KEYS_SQL, ListedOptions, ListedSrid,
    MARIADB_COLUMN_CHECKS_SQL, MARIADB_GEOMETRY_SRIDS_SQL, MySqlColumnRow, TableComparisons, character_sets,
    column_checks, column_comparisons, column_definition, column_info, columns_sql, compares_alike, geometry_srids,
    has_mode, hides_index_options, inbound_foreign_keys, index_statement, place_column_checks, printed_columns,
    printed_partitioning, quoted_default, state_foreign_key_rules, table_options, without_backslash_escapes,
};
use crate::decode::decode_row;
use crate::dialect::MySqlDialect;
use crate::errors::map_error;
use crate::flavour::MySqlFlavour;
use crate::mysql_timestamp_mode::MySqlTimestampMode;
use crate::mysql_wire_format::MySqlWireFormat;
use crate::table_engine::{self, TableEngine};

/// Rows of a catalogue query whose parameters are all text or NULL.
pub(crate) async fn catalog_rows(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    sql: &'static str,
    table: &'static str,
    binds: &[Option<&str>],
) -> Result<Vec<CatalogCells>, DriverError> {
    let format = crate::workspace_call::wire_format(flavour);
    let rows: Vec<_> = match flavour.is_starrocks() {
        // StarRocks can't prepare reliably, so a catalogue read goes over the text protocol with its
        // text binds inlined as quoted strings.
        true => connection
            .fetch_all(sqlx::raw_sql(AssertSqlSafe(inline_text_binds(sql, binds))))
            .await
            .map_err(|error| map_error(&error, flavour))?,
        // The text is fixed, so the connection keeps it prepared and a later read only executes it.
        false => {
            let mut query = sqlx::query(sql).persistent(true);
            for bind in binds {
                query = query.bind(bind.map(str::to_owned));
            }
            query
                .fetch(&mut *connection)
                .try_collect()
                .await
                .map_err(|error| map_error(&error, flavour))?
        }
    };
    Ok(rows
        .iter()
        .map(|row| CatalogCells::new(table, decode_row(row, format, MySqlTimestampMode::WorkspaceUtc)))
        .collect())
}

// Replace each `?` with its bind as a StarRocks string literal, NULL for a missing one. The catalogue
// SQL is fixed and holds no literal `?`, so a left-to-right pass is enough.
fn inline_text_binds(sql: &str, binds: &[Option<&str>]) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut binds = binds.iter();
    for character in sql.chars() {
        match character {
            '?' => match binds.next() {
                Some(Some(text)) => out.push_str(&crate::dialect::starrocks_string_literal(text)),
                _ => out.push_str("NULL"),
            },
            _ => out.push(character),
        }
    }
    out
}

fn table_binds(table: &TableRef) -> [Option<&str>; 2] {
    [table.schema.as_deref(), Some(table.name.as_str())]
}

/// The databases MySQL and MariaDB keep for themselves.
pub(crate) const SYSTEM_DATABASES: [&str; 4] = ["information_schema", "mysql", "performance_schema", "sys"];

/// Every database the login can see, the connection's own the default,
/// so one that holds nothing yet is listed too.
pub(crate) async fn list_schemas(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
) -> Result<Vec<SchemaInfo>, DriverError> {
    let rows = catalog_rows(connection, flavour, "SELECT DATABASE()", "DATABASE", &[]).await?;
    let current = match rows.first() {
        Some(row) => row.text(0)?,
        None => None,
    };
    let rows = catalog_rows(
        connection,
        flavour,
        "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA ORDER BY SCHEMA_NAME",
        "SCHEMATA",
        &[],
    )
    .await?;
    let mut databases = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(name) = row.text(0)? else {
            continue;
        };
        databases.push(SchemaInfo {
            is_default: current.as_deref() == Some(name.as_str()),
            is_system: SYSTEM_DATABASES.contains(&name.as_str()),
            name,
        });
    }
    Ok(databases)
}

/// Tables, views and sequences, routines and triggers in one read. Each
/// name is made `utf8mb4_bin`: the catalogue tables collate their names
/// differently from one version to the next, which a UNION can refuse.
/// TRIGGERS is narrowed by `EVENT_OBJECT_SCHEMA`, the one MariaDB reads
/// a single schema's trigger files for; by `TRIGGER_SCHEMA` it reads
/// every schema's.
const OBJECTS_IN_SCHEMA_SQL: &str = "\
SELECT CONVERT(TABLE_SCHEMA USING utf8mb4) COLLATE utf8mb4_bin, CONVERT(TABLE_NAME USING utf8mb4) COLLATE utf8mb4_bin,
       CONVERT(TABLE_TYPE USING utf8mb4) COLLATE utf8mb4_bin, NULL
FROM information_schema.TABLES WHERE TABLE_SCHEMA = COALESCE(?, DATABASE())
UNION ALL
SELECT CONVERT(ROUTINE_SCHEMA USING utf8mb4) COLLATE utf8mb4_bin, CONVERT(ROUTINE_NAME USING utf8mb4) COLLATE utf8mb4_bin,
       CONVERT(ROUTINE_TYPE USING utf8mb4) COLLATE utf8mb4_bin, NULL
FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = COALESCE(?, DATABASE())
UNION ALL
SELECT CONVERT(TRIGGER_SCHEMA USING utf8mb4) COLLATE utf8mb4_bin, CONVERT(TRIGGER_NAME USING utf8mb4) COLLATE utf8mb4_bin,
       'TRIGGER', CONVERT(EVENT_OBJECT_TABLE USING utf8mb4) COLLATE utf8mb4_bin
FROM information_schema.TRIGGERS WHERE EVENT_OBJECT_SCHEMA = COALESCE(?, DATABASE())
ORDER BY 1, 2, 4";
/// The schemas MySQL keeps for itself stay out of "all schemas".
const ALL_OBJECTS_SQL: &str = "\
SELECT CONVERT(TABLE_SCHEMA USING utf8mb4) COLLATE utf8mb4_bin, CONVERT(TABLE_NAME USING utf8mb4) COLLATE utf8mb4_bin,
       CONVERT(TABLE_TYPE USING utf8mb4) COLLATE utf8mb4_bin, NULL
FROM information_schema.TABLES WHERE TABLE_SCHEMA NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys')
UNION ALL
SELECT CONVERT(ROUTINE_SCHEMA USING utf8mb4) COLLATE utf8mb4_bin, CONVERT(ROUTINE_NAME USING utf8mb4) COLLATE utf8mb4_bin,
       CONVERT(ROUTINE_TYPE USING utf8mb4) COLLATE utf8mb4_bin, NULL
FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys')
UNION ALL
SELECT CONVERT(TRIGGER_SCHEMA USING utf8mb4) COLLATE utf8mb4_bin, CONVERT(TRIGGER_NAME USING utf8mb4) COLLATE utf8mb4_bin,
       'TRIGGER', CONVERT(EVENT_OBJECT_TABLE USING utf8mb4) COLLATE utf8mb4_bin
FROM information_schema.TRIGGERS WHERE EVENT_OBJECT_SCHEMA NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys')
ORDER BY 1, 2, 4";

// StarRocks has no stored routines or triggers, and its parser rejects `CONVERT(... USING ...)`, so it reads tables
// and views straight from information_schema.tables.
const STARROCKS_OBJECTS_IN_SCHEMA_SQL: &str = "\
SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE, NULL
FROM information_schema.tables WHERE TABLE_SCHEMA = COALESCE(?, DATABASE())
ORDER BY 1, 2";
const STARROCKS_ALL_OBJECTS_SQL: &str = "\
SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE, NULL
FROM information_schema.tables WHERE TABLE_SCHEMA NOT IN ('information_schema', 'sys', '_statistics_')
ORDER BY 1, 2";

/// The objects query and how many schema placeholders it binds: one for a
/// single schema, none for all schemas.
fn objects_query(flavour: MySqlFlavour, scope: &ObjectScope) -> (&'static str, usize) {
    match (flavour.is_starrocks(), scope) {
        (true, ObjectScope::AllSchemas) => (STARROCKS_ALL_OBJECTS_SQL, 0),
        (true, _) => (STARROCKS_OBJECTS_IN_SCHEMA_SQL, 1),
        (false, ObjectScope::AllSchemas) => (ALL_OBJECTS_SQL, 0),
        (false, _) => (OBJECTS_IN_SCHEMA_SQL, 3),
    }
}

pub(crate) async fn list_objects(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    scope: &ObjectScope,
) -> Result<Vec<ObjectInfo>, DriverError> {
    let (sql, placeholders) = objects_query(flavour, scope);
    let bind = match scope {
        ObjectScope::Schema(name) => Some(name.as_str()),
        _ => None,
    };
    let binds = vec![bind; placeholders];
    let mut objects = Vec::new();
    for row in catalog_rows(connection, flavour, sql, "TABLES", &binds).await? {
        let kind = match row.text(2)?.as_deref() {
            Some("BASE TABLE" | "SYSTEM VERSIONED" | "TEMPORARY") => ObjectKind::Table,
            Some("VIEW" | "SYSTEM VIEW") => ObjectKind::View,
            Some("SEQUENCE") => ObjectKind::Sequence,
            Some("FUNCTION") => ObjectKind::Function,
            Some("PROCEDURE") => ObjectKind::Procedure,
            Some("TRIGGER") => ObjectKind::Trigger,
            _ => continue,
        };
        objects.push(ObjectInfo {
            schema: row.text(0)?,
            name: row.required_text(1)?,
            kind,
            parent_table: row.text(3)?,
        });
    }
    Ok(objects)
}

/// `information_schema` leaves out a table the login has no privilege
/// on, so only a grant on the whole schema shows that none is missing. The
/// rights of an active role are in the answer. What a partial revoke
/// takes back is not, so that counts as not knowing.
pub(crate) async fn lists_every_table(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    scope: &ObjectScope,
) -> Result<bool, DriverError> {
    // StarRocks grants are its own RBAC, which SHOW GRANTS does not print in this form, so the list may miss a
    // table the login cannot read.
    if flavour.is_starrocks() {
        return Ok(false);
    }
    let schema = match scope {
        ObjectScope::DefaultSchema => catalog_rows(connection, flavour, "SELECT DATABASE()", "DATABASE", &[])
            .await?
            .first()
            .map(|row| row.text(0))
            .transpose()?
            .flatten(),
        ObjectScope::Schema(name) => Some(name.clone()),
        ObjectScope::AllSchemas => None,
    };
    let rows = connection
        .fetch_all(sqlx::raw_sql("SHOW GRANTS"))
        .await
        .map_err(|error| map_error(&error, flavour))?;
    let grants = rows
        .iter()
        .map(|row| {
            let cells = decode_row(row, MySqlWireFormat::Text, MySqlTimestampMode::WorkspaceUtc);
            CatalogCells::new("GRANTS", cells).required_text(0)
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Such a server takes `Shop` and `shop` for one database, and a grant may spell it either way.
    let settings = catalog_rows(connection, flavour, "SELECT @@lower_case_table_names", "SESSION", &[]).await?;
    let folds_case = settings.first().map(|row| row.number(0)).transpose()?.flatten() != Some(0);
    Ok(match (schema, folds_case) {
        (Some(schema), true) => {
            let grants: Vec<String> = grants.iter().map(|grant| lower_case_object(grant)).collect();
            shows_every_table(&grants, Some(&schema.to_lowercase()))
        }
        (schema, _) => shows_every_table(&grants, schema.as_deref()),
    })
}

/// `information_schema` lists only the columns a login holds a grant on,
/// where SHOW CREATE TABLE prints them all or is refused.
pub(crate) async fn hides_parts_of(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    table: &TableRef,
) -> Result<bool, DriverError> {
    // StarRocks grants are its own RBAC, not read here, so a table may hide parts the login cannot see.
    if dialect.flavour().is_starrocks() {
        return Ok(true);
    }
    let printed = printed_columns(&show_create(connection, dialect, table).await?);
    let listed = fetch_columns(connection, dialect.flavour(), table).await?.len();
    Ok(listed < printed)
}

fn lower_case_object(grant: &str) -> String {
    match grant
        .split_once(" ON ")
        .map(|(rights, rest)| (rights, rest.split_once(" TO ")))
    {
        Some((rights, Some((object, rest)))) => format!("{rights} ON {} TO {rest}", object.to_lowercase()),
        _ => grant.to_owned(),
    }
}

fn shows_every_table(grants: &[String], schema: Option<&str>) -> bool {
    let schema = schema.map(|name| format!("`{}`.* TO ", name.replace('`', "``")));
    let covers = |grant: &String| {
        let Some((privileges, object)) = grant.strip_prefix("GRANT ").and_then(|grant| grant.split_once(" ON ")) else {
            return false;
        };
        // A `_` or `%` of a name is a wildcard in a grant unless it is escaped.
        let object = object.replace("\\_", "_").replace("\\%", "%");
        let reads = privileges
            .split(", ")
            .any(|privilege| matches!(privilege, "SELECT" | "ALL PRIVILEGES" | "ALL"));
        reads && (object.starts_with("*.* TO ") || schema.as_ref().is_some_and(|schema| object.starts_with(schema)))
    };
    !grants.iter().any(|grant| grant.starts_with("REVOKE ")) && grants.iter().any(covers)
}

/// What the server answers `SHOW CREATE` for an object that is not
/// there: a missing routine (1305), trigger (1360), sequence or database
/// (1146), a trigger's database on MySQL (1049), or a table where a
/// sequence was (4089, MariaDB).
const NOT_THERE: [u16; 5] = [1305, 1360, 1146, 1049, 4089];

/// What a new editor tab runs with: the server's own `sql_mode`, and the
/// collation `SET NAMES utf8mb4` gives, which this session sent too.
const EDITOR_SETTINGS_SQL: &str = "SELECT @@GLOBAL.sql_mode, @@SESSION.collation_connection";
/// The same, and a trigger's table, which its name alone does not say.
const TRIGGER_SETTINGS_SQL: &str = "\
SELECT @@GLOBAL.sql_mode, @@SESSION.collation_connection,
       (SELECT EVENT_OBJECT_TABLE FROM information_schema.TRIGGERS
        WHERE EVENT_OBJECT_SCHEMA = COALESCE(?, DATABASE()) AND TRIGGER_NAME = ?)";

/// The text names neither the object's database nor a trigger's table's,
/// so it runs in a tab moved to the object's database. A routine or a
/// trigger reads its body under the `sql_mode` and connection collation
/// it was made with; when those are not what an editor tab runs with,
/// the text does not open there.
pub(crate) async fn fetch_object_definition(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    object: &ObjectInfo,
) -> Result<Option<ObjectDefinition>, DriverError> {
    let flavour = dialect.flavour();
    let (show, column) = match object.kind {
        ObjectKind::Function => ("FUNCTION", "Create Function"),
        ObjectKind::Procedure => ("PROCEDURE", "Create Procedure"),
        ObjectKind::Sequence => ("SEQUENCE", "Create Table"),
        ObjectKind::Trigger => ("TRIGGER", "SQL Original Statement"),
        _ => {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::ObjectDefinitions,
            });
        }
    };
    let editor = match object.kind {
        // SHOW CREATE SEQUENCE carries no settings.
        ObjectKind::Sequence => None,
        ObjectKind::Trigger => {
            let binds = [object.schema.as_deref(), Some(object.name.as_str())];
            let rows = catalog_rows(connection, flavour, TRIGGER_SETTINGS_SQL, "TRIGGERS", &binds).await?;
            let Some(row) = rows.first() else {
                return Ok(None);
            };
            // Dropped and made again on another table since the list was read.
            if row.text(2)? != object.parent_table {
                return Ok(None);
            }
            Some((row.text(0)?, row.text(1)?))
        }
        _ => {
            let rows = catalog_rows(connection, flavour, EDITOR_SETTINGS_SQL, "SESSION", &[]).await?;
            rows.first()
                .map(|row| Ok::<_, DriverError>((row.text(0)?, row.text(1)?)))
                .transpose()?
        }
    };
    let sql = format!(
        "SHOW CREATE {show} {}",
        dialect.qualify(&TableRef::new(object.schema.clone(), object.name.clone()))
    );
    let row = match connection.fetch_one(sqlx::raw_sql(AssertSqlSafe(sql))).await {
        Ok(row) => row,
        Err(error) if not_there(&error) => return Ok(None),
        Err(error) => return Err(map_error(&error, flavour)),
    };
    // NULL when the login may not read the routine's body.
    let Some(sql) = text_column(&row, column)? else {
        return Ok(None);
    };
    let Some(editor) = editor else {
        return Ok(Some(ObjectDefinition {
            sql: terminated(&sql),
            database: object.schema.clone(),
            refusal: None,
        }));
    };
    let made_under = (
        text_column(&row, "sql_mode")?,
        text_column(&row, "collation_connection")?,
    );
    let (sql, refusal) = match mysql_program_script(&sql) {
        _ if made_under != editor => (terminated(&sql), Some(EditorRefusal::OtherSettings)),
        Some(script) => (script, None),
        None => (terminated(&sql), Some(EditorRefusal::SplitsApart)),
    };
    Ok(Some(ObjectDefinition {
        sql,
        database: object.schema.clone(),
        refusal,
    }))
}

pub(crate) fn text_column(row: &sqlx::mysql::MySqlRow, column: &str) -> Result<Option<String>, DriverError> {
    let decode = |detail: String| DriverError::Decode {
        column: column.to_owned(),
        detail,
    };
    let bytes: Option<&[u8]> = row
        .try_get_unchecked(column)
        .map_err(|error| decode(error.to_string()))?;
    bytes
        .map(|bytes| String::from_utf8(bytes.to_vec()).map_err(|error| decode(error.to_string())))
        .transpose()
}

pub(crate) fn not_there(error: &sqlx::Error) -> bool {
    let sqlx::Error::Database(database) = error else {
        return false;
    };
    database
        .try_downcast_ref::<MySqlDatabaseError>()
        .is_some_and(|mysql| NOT_THERE.contains(&mysql.number()))
}

async fn column_rows(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    table: &TableRef,
) -> Result<Vec<MySqlColumnRow>, DriverError> {
    catalog_rows(
        connection,
        flavour,
        columns_sql(flavour),
        "COLUMNS",
        &table_binds(table),
    )
    .await?
    .iter()
    .map(MySqlColumnRow::from_cells)
    .collect()
}

pub(crate) async fn fetch_columns(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    table: &TableRef,
) -> Result<Vec<ColumnInfo>, DriverError> {
    Ok(column_rows(connection, flavour, table)
        .await?
        .iter()
        .map(|row| column_info(row, flavour))
        .collect())
}

/// MySQL 8.0.13 and later name a functional key part in EXPRESSION;
/// MariaDB has no such column, and no functional key parts.
const MYSQL_INDEXES_SQL: &str = "\
SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME, COLLATION, EXPRESSION
FROM information_schema.STATISTICS
WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ?
ORDER BY INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME, SEQ_IN_INDEX";
const MARIADB_INDEXES_SQL: &str = "\
SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME, COLLATION, NULL AS EXPRESSION
FROM information_schema.STATISTICS
WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ?
ORDER BY INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME, SEQ_IN_INDEX";

pub(crate) async fn fetch_indexes(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    table: &TableRef,
) -> Result<Vec<IndexInfo>, DriverError> {
    let flavour = dialect.flavour();
    let sql = match dialect.has_functional_key_parts() {
        true => MYSQL_INDEXES_SQL,
        false => MARIADB_INDEXES_SQL,
    };
    let rows = catalog_rows(connection, flavour, sql, "STATISTICS", &table_binds(table)).await?;
    let mut indexes: Vec<IndexInfo> = Vec::new();
    for row in rows {
        let name = row.required_text(0)?;
        let descending = row.text(3)?.as_deref() == Some("D");
        let key = match (row.text(2)?, row.text(4)?) {
            (Some(column), _) => IndexKey::Column {
                name: column,
                descending,
            },
            (None, Some(expression)) => IndexKey::Expression {
                sql: expression,
                descending,
            },
            (None, None) => continue,
        };
        match indexes.last_mut().filter(|index| index.name == name) {
            Some(index) => index.keys.push(key),
            None => indexes.push(IndexInfo {
                schema: None,
                unique: row.number(1)? == Some(0),
                primary: name == "PRIMARY",
                name,
                keys: vec![key],
                predicate: None,
                definition: None,
                constraint: None,
            }),
        }
    }
    Ok(indexes)
}

// MariaDB shows a login that may only read no row of REFERENTIAL_CONSTRAINTS, yet the key itself.
const FOREIGN_KEYS_SQL: &str = "\
SELECT k.CONSTRAINT_NAME, k.COLUMN_NAME, k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME,
       k.REFERENCED_COLUMN_NAME, r.DELETE_RULE, r.UPDATE_RULE
FROM information_schema.KEY_COLUMN_USAGE k
LEFT JOIN information_schema.REFERENTIAL_CONSTRAINTS r
  ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME
 AND r.TABLE_NAME = k.TABLE_NAME
WHERE k.TABLE_SCHEMA = COALESCE(?, DATABASE()) AND k.TABLE_NAME = ? AND k.REFERENCED_TABLE_NAME IS NOT NULL
ORDER BY k.CONSTRAINT_NAME, k.ORDINAL_POSITION";

pub(crate) async fn fetch_foreign_keys(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    table: &TableRef,
) -> Result<Vec<ForeignKeyInfo>, DriverError> {
    let mut keys = listed_foreign_keys(connection, dialect.flavour(), table).await?;
    if keys
        .iter()
        .any(|key| key.on_delete.is_none() && key.on_update.is_none())
    {
        let create_statement = match show_create(connection, dialect, table).await {
            Err(DriverError::Server(_)) => String::new(),
            shown => shown?,
        };
        state_foreign_key_rules(&create_statement, &mut keys);
    }
    Ok(keys)
}

async fn listed_foreign_keys(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    table: &TableRef,
) -> Result<Vec<ForeignKeyInfo>, DriverError> {
    let rows = catalog_rows(
        connection,
        flavour,
        FOREIGN_KEYS_SQL,
        "KEY_COLUMN_USAGE",
        &table_binds(table),
    )
    .await?;
    let mut keys: Vec<ForeignKeyInfo> = Vec::new();
    for row in rows {
        let name = row.required_text(0)?;
        let column = row.required_text(1)?;
        let referenced = row.required_text(4)?;
        if let Some(key) = keys.last_mut().filter(|key| key.name == name) {
            key.columns.push(column);
            key.ref_columns.push(referenced);
            continue;
        }
        keys.push(ForeignKeyInfo {
            name,
            columns: vec![column],
            ref_schema: row.text(2)?,
            ref_table: row.required_text(3)?,
            ref_columns: vec![referenced],
            on_delete: row.text(5)?.as_deref().and_then(referential_action),
            on_update: row.text(6)?.as_deref().and_then(referential_action),
            details: ForeignKeyDetails::NONE,
        });
    }
    Ok(keys)
}

pub(crate) async fn fetch_outbound_foreign_keys(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    table: &TableRef,
) -> Result<Vec<OutboundForeignKey>, DriverError> {
    let keys = listed_foreign_keys(connection, flavour, table).await?;
    let mut tables = KeyTables::default();
    let mut outbound = Vec::with_capacity(keys.len());
    for key in keys {
        let parent = TableRef::new(key.ref_schema.clone(), key.ref_table.clone());
        let parent_compares_alike = tables
            .compare(connection, flavour, (table, &key.columns), (&parent, &key.ref_columns))
            .await?;
        outbound.push(OutboundForeignKey {
            key,
            parent_compares_alike,
        });
    }
    Ok(outbound)
}

/// The keys of every database the account can see that point at the
/// table, since a key can cross databases.
pub(crate) async fn fetch_inbound_foreign_keys(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    table: &TableRef,
) -> Result<Vec<InboundForeignKey>, DriverError> {
    let rows = catalog_rows(
        connection,
        flavour,
        INBOUND_FOREIGN_KEYS_SQL,
        "KEY_COLUMN_USAGE",
        &table_binds(table),
    )
    .await?;
    let mut keys = inbound_foreign_keys(&rows)?;
    let mut tables = KeyTables::default();
    for key in &mut keys {
        key.child_compares_alike = tables
            .compare(
                connection,
                flavour,
                (table, &key.referenced_columns),
                (&key.table, &key.columns),
            )
            .await?;
    }
    Ok(keys)
}

/// The columns of the tables a read's keys join, each read once, by
/// table so information_schema opens only that table.
#[derive(Default)]
struct KeyTables(HashMap<TableRef, TableComparisons>);

impl KeyTables {
    /// Whether a value of each column of `from` finds, as text read
    /// under the paired column of `to`, the rows the key matches.
    async fn compare(
        &mut self,
        connection: &mut MySqlConnection,
        flavour: MySqlFlavour,
        from: (&TableRef, &[String]),
        to: (&TableRef, &[String]),
    ) -> Result<bool, DriverError> {
        for table in [from.0, to.0] {
            if !self.0.contains_key(table) {
                let rows = catalog_rows(
                    connection,
                    flavour,
                    COLUMN_COMPARISONS_SQL,
                    "COLUMNS",
                    &table_binds(table),
                )
                .await?;
                self.0.insert(table.clone(), column_comparisons(&rows)?);
            }
        }
        let empty = TableComparisons::new();
        let side = |table: &TableRef| self.0.get(table).unwrap_or(&empty);
        Ok(compares_alike(side(from.0), from.1, side(to.0), to.1))
    }
}

fn referential_action(rule: &str) -> Option<ReferentialAction> {
    ReferentialAction::ALL
        .into_iter()
        .find(|action| action.as_sql().eq_ignore_ascii_case(rule))
}

/// A primary key, or a unique index over NOT NULL columns, names a row.
/// Anything else leaves the grid read-only.
pub(crate) async fn row_identity(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    table: &TableRef,
) -> Result<RowIdentity, DriverError> {
    let indexes = fetch_indexes(connection, dialect, table).await?;
    let columns = fetch_columns(connection, dialect.flavour(), table).await?;
    Ok(identity_of(&indexes, &columns, dialect.flavour()))
}

pub(crate) fn identity_of(indexes: &[IndexInfo], columns: &[ColumnInfo], flavour: MySqlFlavour) -> RowIdentity {
    if let Some(primary) = indexes.iter().find(|index| index.primary && index.can_identify_rows()) {
        return RowIdentity::UniqueKey {
            columns: primary.key_columns(),
        };
    }
    let not_null = |name: &str| columns.iter().any(|column| column.name == name && !column.nullable);
    if let Some(index) = indexes
        .iter()
        .find(|index| index.can_identify_rows() && index.key_columns().iter().all(|name| not_null(name)))
    {
        return RowIdentity::UniqueKey {
            columns: index.key_columns(),
        };
    }
    // StarRocks keeps no index row for a primary-key table, so take the key from the columns' COLUMN_KEY flag.
    // StarRocks only: on MySQL a column grant can hide part of a composite key, leaving one key column listed as
    // PRI, and keying rows on that column alone would address every row. There the missing index row is the guard.
    if !flavour.is_starrocks() {
        return RowIdentity::Unordered;
    }
    let primary_key: Vec<String> = columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.clone())
        .collect();
    match !primary_key.is_empty() && primary_key.iter().all(|name| not_null(name)) {
        true => RowIdentity::UniqueKey { columns: primary_key },
        false => RowIdentity::Unordered,
    }
}

const TABLE_ROWS_SQL: &str = "\
SELECT TABLE_ROWS FROM information_schema.TABLES
WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ?";

pub(crate) async fn table_estimate(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    table: &TableRef,
) -> Result<TableEstimate, DriverError> {
    let rows = catalog_rows(connection, flavour, TABLE_ROWS_SQL, "TABLES", &table_binds(table)).await?;
    let estimate = match rows.first() {
        Some(row) => row.number(0)?,
        None => None,
    };
    Ok(TableEstimate {
        rows: estimate.map_or(RowCountEstimate::Unknown, RowCountEstimate::Approximate),
        heap_blocks: None,
    })
}

const TABLE_INFO_SQL: &str = "\
SELECT TABLE_TYPE, TABLE_COMMENT, DATA_LENGTH, INDEX_LENGTH FROM information_schema.TABLES
WHERE TABLE_SCHEMA = COALESCE(?, DATABASE()) AND TABLE_NAME = ?";

pub(crate) async fn table_info(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    table: &TableRef,
) -> Result<TableInfo, DriverError> {
    let rows = catalog_rows(connection, flavour, TABLE_INFO_SQL, "TABLES", &table_binds(table)).await?;
    let Some(row) = rows.first() else {
        return Ok(TableInfo::default());
    };
    Ok(table_info_of(
        row.text(0)?.as_deref(),
        row.text(1)?,
        row.number(2)?,
        row.number(3)?,
    ))
}

// A view's TABLE_COMMENT is the word VIEW, not a comment, and it stores
// nothing of its own.
fn table_info_of(kind: Option<&str>, comment: Option<String>, data: Option<u64>, index: Option<u64>) -> TableInfo {
    if kind.is_some_and(|kind| kind.ends_with("VIEW")) {
        return TableInfo::default();
    }
    TableInfo {
        data_bytes: data,
        index_bytes: index,
        total_bytes: data.zip(index).and_then(|(data, index)| data.checked_add(index)),
        ..TableInfo::default()
    }
    .with_comment(comment)
}

pub(crate) async fn fetch_table_definition(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    table: &TableRef,
) -> Result<TableDefinition, DriverError> {
    let flavour = dialect.flavour();
    let mut rows = column_rows(connection, flavour, table).await?;
    let engine = table_engine::lookup(connection, flavour, table).await?;
    let mut attributes = engine_attributes(connection, dialect, table).await;
    let create_statement = show_create(connection, dialect, table).await?;
    let checks = match flavour {
        MySqlFlavour::MariaDb => {
            let binds = table_binds(table);
            let geometry = catalog_rows(
                connection,
                flavour,
                MARIADB_GEOMETRY_SRIDS_SQL,
                "GEOMETRY_COLUMNS",
                &binds,
            )
            .await?;
            for (column, srid) in geometry_srids(&geometry)? {
                match srid {
                    ListedSrid::Exact(srid) => {
                        if let Some(row) = rows.iter_mut().find(|row| row.name == column) {
                            row.srs_id = Some(srid);
                        }
                    }
                    ListedSrid::Saturated => attributes.push((column, "REF_SYSTEM_ID".to_owned())),
                }
            }
            let checks = catalog_rows(
                connection,
                flavour,
                MARIADB_COLUMN_CHECKS_SQL,
                "CHECK_CONSTRAINTS",
                &binds,
            )
            .await?;
            let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
            place_column_checks(&create_statement, &names, column_checks(&checks)?)
        }
        // StarRocks keeps no CHECK_CONSTRAINTS the MariaDB way.
        MySqlFlavour::MySql | MySqlFlavour::StarRocks => Vec::new(),
    };
    let mut columns: Vec<ColumnDefinition> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let mut unmodeled: Vec<UnmodeledAttribute> = attributes
                .iter()
                .filter(|(column, _)| *column == row.name)
                .map(|(_, attribute)| UnmodeledAttribute::new(attribute.clone()))
                .collect();
            if engine.is_ndb() {
                unmodeled.push(UnmodeledAttribute::new("ENGINE=ndbcluster"));
            }
            let check = checks.get(index);
            if check == Some(&ColumnCheck::Unplaced) {
                unmodeled.push(UnmodeledAttribute::new("CHECK"));
            }
            let mut definition = column_definition(row, flavour, unmodeled);
            if let Some(ColumnCheck::Clause(clause)) = check {
                definition.attributes.check = Some(SqlExpression::from_catalog_text(clause.as_str()));
            }
            definition
        })
        .collect();
    for definition in &mut columns {
        if let Some(default) = timestamp_default(connection, flavour, &create_statement, definition).await? {
            definition.info.default = default;
        }
    }
    let mut indexes = fetch_indexes(connection, dialect, table).await?;
    state_indexes(connection, dialect, table, &create_statement, &mut indexes).await?;
    let primary_key = indexes
        .iter()
        .find(|index| index.primary)
        .map(|index| PrimaryKeyConstraint {
            name: Some(index.name.clone()),
            columns: index.key_columns(),
        });
    let mut foreign_keys = listed_foreign_keys(connection, flavour, table).await?;
    state_foreign_key_rules(&create_statement, &mut foreign_keys);
    let inbound_foreign_keys = fetch_inbound_foreign_keys(connection, flavour, table).await?;
    let partitioning = printed_partitioning(&create_statement);
    let options = definition_options(&engine, flavour, &create_statement, &columns);
    Ok(TableDefinition {
        table: table.clone(),
        columns,
        primary_key,
        indexes,
        foreign_keys,
        inbound_foreign_keys,
        source: Some(TableSource {
            create_statement,
            dependents: Vec::new(),
        }),
        options,
        partitioning,
        unseen: Vec::new(),
    })
}

/// NDB's table options were never measured, so none are offered.
fn definition_options(
    engine: &TableEngine,
    flavour: MySqlFlavour,
    create_statement: &str,
    columns: &[ColumnDefinition],
) -> Option<TableOptions> {
    if engine.is_ndb() {
        return None;
    }
    let listed = ListedOptions {
        engine: engine.engine.as_deref(),
        collation: engine.collation.as_deref(),
        auto_increment: engine.auto_increment,
        create_statement,
        numbered: columns.iter().any(|column| column.info.is_auto_increment),
    };
    table_options(listed, flavour)
}

/// The character sets and collations the server offers. Collations come
/// from where the server spells the names tables carry.
pub(crate) async fn fetch_character_sets(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
) -> Result<Vec<CharacterSet>, DriverError> {
    let sets = catalog_rows(connection, flavour, CHARACTER_SETS_SQL, "CHARACTER_SETS", &[]).await?;
    let full_names = catalog_rows(connection, flavour, FULL_COLLATION_NAMES_SQL, "COLUMNS", &[]).await?;
    let listed_apart = full_names
        .first()
        .map(|row| row.number(0))
        .transpose()?
        .flatten()
        .is_some_and(|count| count > 0);
    let collations = match listed_apart {
        true => {
            catalog_rows(
                connection,
                flavour,
                FULL_COLLATIONS_SQL,
                "COLLATION_CHARACTER_SET_APPLICABILITY",
                &[],
            )
            .await?
        }
        false => catalog_rows(connection, flavour, COLLATIONS_SQL, "COLLATIONS", &[]).await?,
    };
    character_sets(&sets, &collations)
}

/// What CREATE DATABASE falls back to when it names neither option.
const SERVER_DEFAULTS_SQL: &str = "SELECT @@character_set_server, @@collation_server";

/// The character sets, each with its collations, and the pair a new
/// database takes when it names neither.
pub(crate) async fn fetch_database_choices(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
) -> Result<DatabaseChoices, DriverError> {
    let character_sets = fetch_character_sets(connection, flavour).await?;
    let rows = catalog_rows(connection, flavour, SERVER_DEFAULTS_SQL, "SESSION", &[]).await?;
    let (character_set, collation) = match rows.first() {
        Some(row) => (row.text(0)?, row.text(1)?),
        None => (None, None),
    };
    Ok(DatabaseChoices {
        character_sets,
        defaults: DatabaseDefaults {
            character_set,
            collation,
            ..DatabaseDefaults::default()
        },
        ..DatabaseChoices::default()
    })
}

/// A TIMESTAMP's constant default as wall time in the server's zone,
/// which is where a schema change runs (`server_zone`), so restating it
/// keeps the instant. This session reads in UTC, so SHOW CREATE TABLE
/// prints it in UTC. A zero default names no instant and stays as is.
async fn timestamp_default(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    create_statement: &str,
    definition: &ColumnDefinition,
) -> Result<Option<ColumnDefault>, DriverError> {
    let info = &definition.info;
    let is_instant = matches!(
        info.column_type.kind,
        ColumnKind::Timestamp {
            zone: TemporalZone::Offset,
            ..
        }
    );
    if !is_instant || info.default.is_none() {
        return Ok(None);
    }
    let Some(utc) = quoted_default(create_statement, &info.name) else {
        return Ok(None);
    };
    if utc.starts_with("0000-00-00") {
        return Ok(Some(ColumnDefault::Literal(Value::Text(utc))));
    }
    let digits = utc.split_once('.').map_or(0, |(_, fraction)| fraction.len());
    let row = sqlx::query("SELECT CAST(CONVERT_TZ(?, '+00:00', @@GLOBAL.time_zone) AS CHAR)")
        .persistent(false)
        .bind(utc)
        .fetch_one(&mut *connection)
        .await
        .map_err(|error| map_error(&error, flavour))?;
    let wall: Option<&[u8]> = row.try_get_unchecked(0).map_err(|error| DriverError::Decode {
        column: info.name.clone(),
        detail: error.to_string(),
    })?;
    Ok(wall.map(|wall| {
        let wall = String::from_utf8_lossy(wall);
        ColumnDefault::Literal(Value::Text(with_fraction_digits(&wall, digits)))
    }))
}

/// CONVERT_TZ answers with six fractional digits whatever it was given,
/// and the default reads back as the server printed it only with the
/// digits the column declares.
fn with_fraction_digits(text: &str, digits: usize) -> String {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    match fraction.get(..digits).filter(|kept| !kept.is_empty()) {
        Some(kept) => format!("{whole}.{kept}"),
        None => whole.to_owned(),
    }
}

/// Engine attributes on columns, from MySQL 8.0.21 on. An older server
/// has no such table, which is the same as having no attributes.
async fn engine_attributes(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    table: &TableRef,
) -> Vec<(String, String)> {
    let flavour = dialect.flavour();
    if !dialect.mysql_at_least((8, 0, 21)) {
        return Vec::new();
    }
    let rows = match catalog_rows(
        connection,
        flavour,
        COLUMN_ENGINE_ATTRIBUTES_SQL,
        "COLUMNS_EXTENSIONS",
        &table_binds(table),
    )
    .await
    {
        Ok(rows) => rows,
        Err(error) => {
            tracing::debug!(%error, "COLUMNS_EXTENSIONS could not be read");
            return Vec::new();
        }
    };
    let mut attributes = Vec::new();
    for row in rows {
        let Ok(Some(column)) = row.text(0) else {
            continue;
        };
        for (index, name) in [(1, "ENGINE_ATTRIBUTE"), (2, "SECONDARY_ENGINE_ATTRIBUTE")] {
            if row.text(index).ok().flatten().is_some() {
                attributes.push((column.clone(), name.to_owned()));
            }
        }
    }
    attributes
}

/// The table's own DDL as the server prints it. SHOW cannot take a
/// parameter, so the name goes in quoted by the dialect.
async fn state_indexes(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    table: &TableRef,
    create_statement: &str,
    indexes: &mut [IndexInfo],
) -> Result<(), DriverError> {
    let (printed_in, editors_read_in) = sql_modes(connection, dialect).await?;
    if hides_index_options(&printed_in) {
        return Ok(());
    }
    let qualified = dialect.qualify(table);
    let escapes = !has_mode(&editors_read_in, "NO_BACKSLASH_ESCAPES");
    for index in indexes.iter_mut().filter(|index| !index.primary) {
        index.definition =
            index_statement(create_statement, &qualified, &index.name).and_then(|statement| match escapes {
                true => Some(statement),
                false => without_backslash_escapes(&statement),
            });
    }
    Ok(())
}

// The mode this session printed SHOW CREATE TABLE in, and the one an editor session starts in.
async fn sql_modes(connection: &mut MySqlConnection, dialect: &MySqlDialect) -> Result<(String, String), DriverError> {
    let row = connection
        .fetch_one(sqlx::raw_sql("SELECT @@SESSION.sql_mode, @@GLOBAL.sql_mode"))
        .await
        .map_err(|error| map_error(&error, dialect.flavour()))?;
    let text = |index: usize| -> Result<String, DriverError> {
        let bytes: &[u8] = row.try_get_unchecked(index).map_err(|error| DriverError::Decode {
            column: "sql_mode".to_owned(),
            detail: error.to_string(),
        })?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    };
    Ok((text(0)?, text(1)?))
}

async fn show_create(
    connection: &mut MySqlConnection,
    dialect: &MySqlDialect,
    table: &TableRef,
) -> Result<String, DriverError> {
    let sql = format!("SHOW CREATE TABLE {}", dialect.qualify(table));
    let row = connection
        .fetch_one(sqlx::raw_sql(AssertSqlSafe(sql)))
        .await
        .map_err(|error| map_error(&error, dialect.flavour()))?;
    let bytes: &[u8] = row.try_get_unchecked(1).map_err(|error| DriverError::Decode {
        column: "Create Table".to_owned(),
        detail: error.to_string(),
    })?;
    String::from_utf8(bytes.to_vec()).map_err(|error| DriverError::Decode {
        column: "Create Table".to_owned(),
        detail: error.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{ColumnDefault, ColumnType};

    use super::*;

    #[test]
    fn starrocks_objects_query_skips_mysql_only_syntax() {
        for scope in [
            ObjectScope::DefaultSchema,
            ObjectScope::Schema("s".to_owned()),
            ObjectScope::AllSchemas,
        ] {
            let (sql, _) = objects_query(MySqlFlavour::StarRocks, &scope);
            assert!(
                !sql.contains("CONVERT"),
                "StarRocks object SQL still uses CONVERT(... USING ...)"
            );
            assert!(!sql.contains("ROUTINES"), "StarRocks has no stored routines");
            assert!(!sql.contains("TRIGGERS"), "StarRocks has no triggers");
        }
        assert_eq!(
            objects_query(MySqlFlavour::StarRocks, &ObjectScope::Schema("s".to_owned())).1,
            1
        );
        assert_eq!(
            objects_query(MySqlFlavour::MySql, &ObjectScope::Schema("s".to_owned())).1,
            3
        );
        assert_eq!(objects_query(MySqlFlavour::MySql, &ObjectScope::AllSchemas).1, 0);
    }

    #[test]
    fn only_a_grant_on_the_whole_schema_shows_every_table() {
        let shows = |grants: &[&str]| {
            let grants: Vec<String> = grants.iter().map(|grant| (*grant).to_owned()).collect();
            shows_every_table(&grants, Some("my_shop"))
        };
        for grant in [
            "GRANT ALL PRIVILEGES ON *.* TO `root`@`%` WITH GRANT OPTION",
            "GRANT INSERT, SELECT ON *.* TO `ann`@`%`",
            "GRANT SELECT ON `my\\_shop`.* TO `ann`@`%`",
            "GRANT SELECT, UPDATE ON `my_shop`.* TO `ann`@`%`",
        ] {
            assert!(shows(&["GRANT USAGE ON *.* TO `ann`@`%`", grant]), "{grant}");
        }
        for grants in [
            &["GRANT USAGE ON *.* TO `ann`@`%`", "GRANT `reader`@`%` TO `ann`@`%`"][..],
            &["GRANT SELECT ON `my_shop`.`orders` TO `ann`@`%`"],
            &["GRANT SELECT (`id`) ON `my_shop`.`orders` TO `ann`@`%`"],
            &["GRANT SELECT ON `other`.* TO `ann`@`%`"],
            &["GRANT INSERT ON *.* TO `ann`@`%`"],
            &[
                "GRANT SELECT ON *.* TO `ann`@`%`",
                "REVOKE SELECT ON `my_shop`.* FROM `ann`@`%`",
            ],
        ] {
            assert!(!shows(grants), "{grants:?}");
        }
    }

    #[test]
    fn only_the_granted_object_is_folded() {
        let folded = |grant: &str| lower_case_object(grant);

        assert_eq!(
            folded("GRANT SELECT ON `Shop`.* TO `Ann`@`%`"),
            "GRANT SELECT ON `shop`.* TO `Ann`@`%`"
        );
        assert_eq!(
            folded("GRANT `Reader`@`%` TO `Ann`@`%`"),
            "GRANT `Reader`@`%` TO `Ann`@`%`"
        );
    }

    #[test]
    fn a_converted_default_keeps_the_digits_the_column_declares() {
        assert_eq!(
            with_fraction_digits("2000-01-01 07:00:00.000000", 0),
            "2000-01-01 07:00:00"
        );
        assert_eq!(
            with_fraction_digits("2000-01-01 07:00:00.250000", 3),
            "2000-01-01 07:00:00.250"
        );
        assert_eq!(with_fraction_digits("2000-01-01 07:00:00", 0), "2000-01-01 07:00:00");
    }

    fn column(name: &str, nullable: bool) -> ColumnInfo {
        ColumnInfo {
            name: name.to_owned(),
            column_type: ColumnType::unknown(),
            nullable,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    fn index(name: &str, unique: bool, columns: &[&str]) -> IndexInfo {
        IndexInfo {
            schema: None,
            name: name.to_owned(),
            keys: columns
                .iter()
                .map(|column| IndexKey::Column {
                    name: (*column).to_owned(),
                    descending: false,
                })
                .collect(),
            unique,
            primary: name == "PRIMARY",
            predicate: None,
            definition: None,
            constraint: None,
        }
    }

    #[test]
    fn identity_prefers_the_primary_key_then_a_not_null_unique_index() {
        let columns = [column("id", false), column("email", false), column("nick", true)];

        let with_primary = [index("email_unique", true, &["email"]), index("PRIMARY", true, &["id"])];
        assert_eq!(
            identity_of(&with_primary, &columns, MySqlFlavour::MySql),
            RowIdentity::UniqueKey {
                columns: vec!["id".to_owned()]
            }
        );

        let unique_only = [
            index("nick_unique", true, &["nick"]),
            index("email_unique", true, &["email"]),
        ];
        assert_eq!(
            identity_of(&unique_only, &columns, MySqlFlavour::MySql),
            RowIdentity::UniqueKey {
                columns: vec!["email".to_owned()]
            }
        );

        let nullable_only = [index("nick_unique", true, &["nick"]), index("plain", false, &["id"])];
        assert_eq!(
            identity_of(&nullable_only, &columns, MySqlFlavour::MySql),
            RowIdentity::Unordered
        );
    }

    #[test]
    fn only_starrocks_keys_rows_by_the_column_flag_when_no_index_names_them() {
        // A column grant can hide a key column's index row while still marking the column PRI. Keying on the
        // visible part alone would address every matching row, so off StarRocks the missing index is the guard.
        let mut region = column("region", false);
        region.primary_key = true;
        let mut id = column("id", false);
        id.primary_key = true;
        let columns = [region, id, column("v", true)];
        for flavour in [MySqlFlavour::MySql, MySqlFlavour::MariaDb] {
            assert_eq!(
                identity_of(&[], &columns, flavour),
                RowIdentity::Unordered,
                "{flavour:?}"
            );
        }
        assert_eq!(
            identity_of(&[], &columns, MySqlFlavour::StarRocks),
            RowIdentity::UniqueKey {
                columns: vec!["region".to_owned(), "id".to_owned()],
            }
        );
    }

    #[test]
    fn referential_rules_map_to_actions() {
        assert_eq!(referential_action("SET NULL"), Some(ReferentialAction::SetNull));
        assert_eq!(referential_action("NO ACTION"), Some(ReferentialAction::NoAction));
        assert_eq!(referential_action("RESTRICT"), Some(ReferentialAction::Restrict));
        assert_eq!(referential_action("SOMETHING NEW"), None);
    }

    #[test]
    fn a_table_sums_data_and_indexes_and_a_view_reports_nothing() {
        assert_eq!(
            table_info_of(Some("BASE TABLE"), Some("orders".to_owned()), Some(16384), Some(32768)),
            TableInfo {
                comment: Some("orders".to_owned()),
                data_bytes: Some(16384),
                index_bytes: Some(32768),
                total_bytes: Some(49152),
            }
        );
        assert_eq!(
            table_info_of(Some("BASE TABLE"), Some(String::new()), Some(16384), None),
            TableInfo {
                data_bytes: Some(16384),
                ..TableInfo::default()
            }
        );
        assert_eq!(
            table_info_of(Some("VIEW"), Some("VIEW".to_owned()), None, None),
            TableInfo::default()
        );
    }
}
