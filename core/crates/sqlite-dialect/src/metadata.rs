//! Reading the catalogue on a connection.
//!
//! `catalog` owns the SQL and what the rows mean. This runs it.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet, hash_map};

use tablepro_core::column::ColumnInfo;
use tablepro_core::ddl::{
    ColumnDefinition, ForeignKeyDeferral, ForeignKeyDetails, GeneratedColumn, InboundForeignKey, OutboundForeignKey,
    PrimaryKeyConstraint, ReferentialAction, SchemaObjectKind, TableDefinition, TableSource,
};
use tablepro_core::meta::{
    EngineRowId, IndexInfo, IndexKey, ObjectDefinition, ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate,
    RowIdentity, SchemaInfo, TableEstimate, TableInfo, TableRef, TableStorage,
};
use tablepro_core::sql_syntax::{SqlGrammar, qualify_created_name, terminated};
use tablepro_core::{
    ByteLimit, CatalogBudget, DriverError, ForeignKeyInfo, ServerCode, ServerDiagnostics, UnsupportedFeature,
};

use crate::catalog::{
    self, InboundKeyColumn, ListedKeyColumn, MAIN_SCHEMA, SchemaRow, SqliteColumnRow, TableFacts, foreign_key_names,
    generated_expressions, inbound_foreign_keys, select_dependents,
};
use crate::catalog_reader::{CatalogQuery, CatalogReader, first, integer, optional_text, text, unexpected_null};
use crate::ddl::{
    DeclaredComparisons, declared_descending_key, declared_foreign_key_names, declared_foreign_keys,
    foreign_key_list_bytes,
};
use crate::index_sql::read_index_sql;
use crate::result_code::SQLITE_ERROR;
use crate::stored_text::{first_statement, parse_fits, stored_sql};

/// What `pragma_table_list` and `pragma_table_xinfo` say about one
/// table, read together.
struct TableShape {
    kind: String,
    facts: TableFacts,
    columns: Vec<SqliteColumnRow>,
}

impl TableShape {
    fn visible_columns(&self) -> impl Iterator<Item = &SqliteColumnRow> {
        self.columns.iter().filter(|column| column.is_visible())
    }

    /// The primary key's columns, in key order.
    fn primary_key(&self) -> Vec<String> {
        let mut keyed: Vec<&SqliteColumnRow> = self.columns.iter().filter(|column| column.pk > 0).collect();
        keyed.sort_by_key(|column| column.pk);
        keyed.into_iter().map(|column| column.name.clone()).collect()
    }
}

pub async fn list_schemas(reader: &mut dyn CatalogReader) -> Result<Vec<SchemaInfo>, DriverError> {
    Ok(schema_names(reader)
        .await?
        .into_iter()
        .map(|name| SchemaInfo {
            is_default: name == MAIN_SCHEMA,
            is_system: false,
            name,
        })
        .collect())
}

pub async fn list_objects(reader: &mut dyn CatalogReader, scope: &ObjectScope) -> Result<Vec<ObjectInfo>, DriverError> {
    let schemas = match scope {
        ObjectScope::DefaultSchema => vec![MAIN_SCHEMA.to_owned()],
        ObjectScope::Schema(schema) => vec![schema.clone()],
        ObjectScope::AllSchemas => schema_names(reader).await?,
    };
    let mut budget = CatalogBudget::default();
    let mut objects = Vec::new();
    let is_d1 = reader.is_d1();
    for schema in schemas {
        reader
            .read(
                CatalogQuery::new(catalog::objects_sql(&quote(&schema), is_d1)),
                &mut |row| {
                    let name = budget.keep(text(row, "name")?)?;
                    let schema = budget.keep_optional(qualifier(&schema))?;
                    objects.push(match row.text("type")? {
                        Some("trigger") => ObjectInfo::trigger(schema, name, budget.keep(text(row, "tbl_name")?)?),
                        Some("view") => ObjectInfo::new(schema, name, ObjectKind::View),
                        _ => ObjectInfo::new(schema, name, ObjectKind::Table),
                    });
                    Ok(())
                },
            )
            .await?;
    }
    Ok(objects)
}

/// SQLite keeps a trigger's text as it was written, less the schema
/// before its name. The text gets it back: an attached or temporary
/// trigger needs it to be made where it is, and a main one so a session's
/// temporary table of its table's name cannot take it.
pub async fn fetch_object_definition(
    reader: &mut dyn CatalogReader,
    object: &ObjectInfo,
) -> Result<Option<ObjectDefinition>, DriverError> {
    let (ObjectKind::Trigger, Some(table)) = (object.kind, object.parent_table.as_deref()) else {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::ObjectDefinitions,
        });
    };
    let schema = object.schema.as_deref().filter(|schema| !schema.is_empty());
    let query = CatalogQuery::new(catalog::trigger_sql(&quote(schema.unwrap_or(MAIN_SCHEMA))))
        .text(&object.name)
        .text(table);
    let sql = first(reader, query, stored_sql).await?;
    let schema = quote(schema.unwrap_or(MAIN_SCHEMA));
    Ok(sql.flatten().map(|sql| ObjectDefinition {
        sql: terminated(&qualify_created_name(&sql, SqlGrammar::Sqlite, &schema)),
        database: None,
        refusal: None,
    }))
}

pub async fn fetch_columns(reader: &mut dyn CatalogReader, table: &TableRef) -> Result<Vec<ColumnInfo>, DriverError> {
    let shape = table_shape(reader, table, &mut CatalogBudget::default()).await?;
    Ok(shape
        .visible_columns()
        .map(|column| column.column_info(&shape.facts))
        .collect())
}

pub async fn fetch_indexes(reader: &mut dyn CatalogReader, table: &TableRef) -> Result<Vec<IndexInfo>, DriverError> {
    let mut budget = CatalogBudget::default();
    let shape = table_shape(reader, table, &mut budget).await?;
    indexes(reader, table, &shape, &mut budget).await
}

pub async fn fetch_foreign_keys(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
) -> Result<Vec<ForeignKeyInfo>, DriverError> {
    let mut budget = CatalogBudget::default();
    let create = create_statement(reader, table, &mut budget).await?;
    let keys = foreign_key_rows(reader, table, create.as_deref(), &mut budget).await?;
    resolve_foreign_keys(reader, table, keys, create.as_deref(), &mut budget).await
}

pub async fn fetch_outbound_foreign_keys(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
) -> Result<Vec<OutboundForeignKey>, DriverError> {
    let mut budget = CatalogBudget::default();
    let create = create_statement(reader, table, &mut budget).await?;
    let keys = foreign_key_rows(reader, table, create.as_deref(), &mut budget).await?;
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let keys = resolve_foreign_keys(reader, table, keys, create.as_deref(), &mut budget).await?;
    let child = create.as_deref().map(DeclaredComparisons::read);
    release(&mut budget, create);
    let mut parents: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, key) in keys.iter().enumerate() {
        match parents.entry(key.ref_table.to_ascii_lowercase()) {
            hash_map::Entry::Occupied(entry) => entry.into_mut().push(index),
            hash_map::Entry::Vacant(entry) => {
                budget.charge_text(entry.key())?;
                entry.insert(vec![index]);
            }
        }
    }
    let mut alike = vec![true; keys.len()];
    // Each parent's CREATE TABLE is read and parsed once, however many keys point at it.
    for indices in parents.values() {
        let Some(first) = indices.first().and_then(|index| keys.get(*index)) else {
            continue;
        };
        let parent_sql = create_statement(
            reader,
            &TableRef::new(table.schema.clone(), first.ref_table.clone()),
            &mut budget,
        )
        .await?;
        let parent = parent_sql.as_deref().map(DeclaredComparisons::read);
        release(&mut budget, parent_sql);
        for index in indices {
            if let (Some(key), Some(alike)) = (keys.get(*index), alike.get_mut(*index)) {
                *alike = compares_alike(
                    child.as_ref(),
                    parent.as_ref(),
                    key.columns.iter().zip(&key.ref_columns),
                );
            }
        }
    }
    Ok(keys
        .into_iter()
        .zip(alike)
        .map(|(key, parent_compares_alike)| OutboundForeignKey {
            key,
            parent_compares_alike,
        })
        .collect())
}

/// The table's foreign keys by pragma id, each with whether it points
/// at the parent's primary key without naming its columns.
async fn foreign_key_rows(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    create_statement: Option<&str>,
    budget: &mut CatalogBudget,
) -> Result<BTreeMap<i64, (ForeignKeyInfo, bool)>, DriverError> {
    budget.fits(create_statement.map_or(0, foreign_key_list_bytes))?;
    let schema = schema_of(table);
    let query = CatalogQuery::new(catalog::FOREIGN_KEY_LIST_SQL)
        .text(&table.name)
        .text(schema);
    let mut keys: BTreeMap<i64, (ForeignKeyInfo, Vec<ListedKeyColumn>)> = BTreeMap::new();
    reader
        .read(query, &mut |row| {
            let id = integer(row, "id")?;
            let (_, columns) = match keys.entry(id) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert((
                    ForeignKeyInfo {
                        name: String::new(),
                        columns: Vec::new(),
                        ref_schema: budget.keep_optional(table.schema.clone())?,
                        ref_table: budget.keep(text(row, "table")?)?,
                        ref_columns: Vec::new(),
                        on_delete: referential_action(&text(row, "on_delete")?),
                        on_update: referential_action(&text(row, "on_update")?),
                        details: ForeignKeyDetails::NONE,
                    },
                    Vec::new(),
                )),
            };
            // A column can carry REFERENCES many times over, so its declared name comes back once per key.
            columns.push((
                integer(row, "seq")?,
                budget.keep(text(row, "from")?)?,
                budget.keep_optional(optional_text(row, "to")?)?,
            ));
            Ok(())
        })
        .await?;
    Ok(keys
        .into_iter()
        .map(|(id, (mut key, mut columns))| {
            columns.sort_by_key(|(seq, _, _)| *seq);
            let mut to_primary = false;
            for (_, from, to) in columns {
                key.columns.push(from);
                match to {
                    Some(to) => key.ref_columns.push(to),
                    None => to_primary = true,
                }
            }
            (id, (key, to_primary))
        })
        .collect())
}

/// Name the keys from the table's CREATE TABLE, and spell each parent
/// and its columns as the parent declares them: the pragma repeats the
/// REFERENCES clause as written, and every other read here, the grid's
/// filter among them, names them as declared. A key that names no
/// parent columns takes the parent's primary key. A parent that is gone,
/// as one dropped while foreign keys were off, keeps the clause's
/// spelling, and a key of it naming no columns is left with none rather
/// than failing the read of every key of the table.
async fn resolve_foreign_keys(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    keys: BTreeMap<i64, (ForeignKeyInfo, bool)>,
    create_statement: Option<&str>,
    budget: &mut CatalogBudget,
) -> Result<Vec<ForeignKeyInfo>, DriverError> {
    let (declared, deferred) = create_statement
        .and_then(declared_foreign_keys)
        .filter(|(names, _)| names.len() == keys.len())
        .unzip();
    let given = declared.clone().unwrap_or_default();
    let names = foreign_key_names(&table.name, declared, keys.len(), budget)?;
    let deferred = deferred.unwrap_or_default();
    let mut resolved: Vec<(ForeignKeyInfo, bool)> = keys
        .into_values()
        .zip(names)
        .enumerate()
        .map(|(id, ((mut key, to_primary), name))| {
            key.details.unnamed = given.get(id).cloned().flatten().as_ref() != Some(&name);
            if deferred.get(id).copied().unwrap_or(false) {
                key.details.deferral = ForeignKeyDeferral::InitiallyDeferred;
            }
            key.name = name;
            (key, to_primary)
        })
        .collect();
    // SQLite folds ASCII letters alone when it compares names.
    let mut parents: Vec<(String, Vec<usize>)> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (index, (key, _)) in resolved.iter().enumerate() {
        match by_name.entry(key.ref_table.to_ascii_lowercase()) {
            hash_map::Entry::Occupied(entry) => {
                if let Some((_, indices)) = parents.get_mut(*entry.get()) {
                    indices.push(index);
                }
            }
            hash_map::Entry::Vacant(entry) => {
                budget.charge_text(entry.key())?;
                entry.insert(parents.len());
                parents.push((key.ref_table.clone(), vec![index]));
            }
        }
    }
    for (written, indices) in parents {
        let parent = TableRef::new(table.schema.clone(), written);
        let Some(found) = declared_table(reader, &parent, budget).await? else {
            continue;
        };
        let primary_key = found.primary_key();
        for index in indices {
            let Some((key, to_primary)) = resolved.get_mut(index) else {
                continue;
            };
            key.ref_table = budget.keep(found.name.clone())?;
            key.ref_columns = match to_primary {
                // Each key naming no columns holds its own copy of the parent's whole primary key.
                true => {
                    budget.charge_texts(&primary_key)?;
                    primary_key.clone()
                }
                false => key.ref_columns.iter().map(|column| found.spelling(column)).collect(),
            };
        }
        release_columns(budget, &found.columns);
    }
    Ok(resolved.into_iter().map(|(key, _)| key).collect())
}

/// A table's declared name and columns.
struct DeclaredTable {
    name: String,
    columns: Vec<SqliteColumnRow>,
}

impl DeclaredTable {
    fn primary_key(&self) -> Vec<String> {
        let mut keyed: Vec<&SqliteColumnRow> = self.columns.iter().filter(|column| column.pk > 0).collect();
        keyed.sort_by_key(|column| column.pk);
        keyed.into_iter().map(|column| column.name.clone()).collect()
    }

    /// `written` as the table declares it. SQLite folds ASCII letters
    /// alone when it compares names, so this does too.
    fn spelling(&self, written: &str) -> String {
        declared_spelling(written, self.columns.iter().map(|column| column.name.as_str()))
    }
}

fn declared_spelling<'a>(written: &str, mut declared: impl Iterator<Item = &'a str>) -> String {
    declared
        .find(|name| name.eq_ignore_ascii_case(written))
        .unwrap_or(written)
        .to_owned()
}

/// `None` when no table of that name is in the schema.
async fn declared_table(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    budget: &mut CatalogBudget,
) -> Result<Option<DeclaredTable>, DriverError> {
    let schema = schema_of(table);
    let Some(name) = declared_table_name(reader, &table.name, schema).await? else {
        return Ok(None);
    };
    let columns = column_rows(reader, &name, schema, budget).await?;
    Ok(Some(DeclaredTable { name, columns }))
}

pub(crate) async fn declared_table_name(
    reader: &mut dyn CatalogReader,
    table: &str,
    schema: &str,
) -> Result<Option<String>, DriverError> {
    let query = CatalogQuery::new(catalog::DECLARED_TABLE_NAME_SQL)
        .text(table)
        .text(schema);
    first(reader, query, |row| text(row, "name")).await
}

async fn column_rows(
    reader: &mut dyn CatalogReader,
    table: &str,
    schema: &str,
    budget: &mut CatalogBudget,
) -> Result<Vec<SqliteColumnRow>, DriverError> {
    let query = CatalogQuery::new(catalog::TABLE_XINFO_SQL).text(table).text(schema);
    let mut columns = Vec::new();
    reader
        .read(query, &mut |row| {
            let column = SqliteColumnRow::from_row(row)?;
            budget.charge_text(&column.name)?;
            budget.charge_text(&column.declared_type)?;
            budget.charge_texts(&column.default)?;
            columns.push(column);
            Ok(())
        })
        .await?;
    Ok(columns)
}

fn release_columns(budget: &mut CatalogBudget, columns: &[SqliteColumnRow]) {
    for column in columns {
        budget.release_text(&column.name);
        budget.release_text(&column.declared_type);
        if let Some(default) = &column.default {
            budget.release_text(default);
        }
    }
}

pub async fn fetch_inbound_foreign_keys(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
) -> Result<Vec<InboundForeignKey>, DriverError> {
    let mut budget = CatalogBudget::default();
    let shape = table_shape(reader, table, &mut budget).await?;
    inbound_keys(reader, table, &shape, &mut budget).await
}

/// The keys of the schema's other tables that point at `table`, its
/// columns spelled as `shape` declares them, since a child's REFERENCES
/// clause can spell them otherwise.
async fn inbound_keys(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    shape: &TableShape,
    budget: &mut CatalogBudget,
) -> Result<Vec<InboundForeignKey>, DriverError> {
    let parent_sql = create_statement(reader, table, budget).await?;
    let parent = Parent {
        table,
        shape,
        declared: parent_sql.as_deref().map(DeclaredComparisons::read),
        primary_key: shape.primary_key(),
    };
    release(budget, parent_sql);
    let mut keys = small_children_keys(reader, &parent, budget).await?;
    let schema_sql = quote(schema_of(table));
    let mut large = Vec::new();
    let query = CatalogQuery::new(catalog::large_tables_sql(&schema_sql, reader.is_d1()))
        .text(&table.name)
        .text(schema_of(table))
        .integer(catalog_bytes());
    reader
        .read(query, &mut |row| {
            large.push((integer(row, "rowid")?, budget.keep(text(row, "name")?)?));
            Ok(())
        })
        .await?;
    // One child at a time: its CREATE TABLE is let go before the next is read.
    for (rowid, child) in large {
        let query = CatalogQuery::new(catalog::schema_row_sql(&schema_sql)).integer(rowid);
        let row = first(reader, query, |row| Ok((text(row, "name")?, stored_sql(row)?))).await?;
        // A row another connection gave to another table since is not this child's.
        let sql = budget.keep_optional(row.filter(|(name, _)| *name == child).and_then(|(_, sql)| sql))?;
        if !sql.as_deref().is_some_and(|sql| names_table(sql, &table.name)) {
            release(budget, sql);
            budget.release_text(&child);
            continue;
        }
        budget.fits(sql.as_deref().map_or(0, foreign_key_list_bytes))?;
        let (columns, count) = key_columns_into(reader, &child, table, budget).await?;
        match columns.is_empty() {
            true => {
                release(budget, sql);
                budget.release_text(&child);
            }
            false => keys.extend(parent.keys_of(child, columns, sql, count, budget)?),
        }
    }
    keys.sort_by(|left, right| left.table.name.cmp(&right.table.name));
    Ok(keys)
}

async fn small_children_keys(
    reader: &mut dyn CatalogReader,
    parent: &Parent<'_>,
    budget: &mut CatalogBudget,
) -> Result<Vec<InboundForeignKey>, DriverError> {
    let schema_sql = quote(schema_of(parent.table));
    let query = CatalogQuery::new(catalog::small_children_keys_sql(&schema_sql, reader.is_d1()))
        .text(&parent.table.name)
        .text(schema_of(parent.table))
        .integer(catalog_bytes());
    let mut keys = Vec::new();
    let mut child: Option<ChildRows> = None;
    reader
        .read(query, &mut |row| {
            let name = row.text("child")?.ok_or_else(|| unexpected_null("child"))?;
            if child.as_ref().is_none_or(|read| read.name != name) {
                if let Some(done) = child.take() {
                    keys.extend(done.keys(parent, budget)?);
                }
                child = Some(ChildRows::new(budget.keep(name.to_owned())?));
            }
            let Some(read) = &mut child else {
                return Ok(());
            };
            let id = integer(row, "id")?;
            read.ids.insert(id);
            if integer(row, "points_here")? == 0 {
                return Ok(());
            }
            if read.sql.is_none() {
                read.sql = budget.keep_optional(optional_text(row, "sql")?.map(first_statement))?;
            }
            read.columns.push(InboundKeyColumn {
                id,
                seq: integer(row, "seq")?,
                from: budget.keep(text(row, "from")?)?,
                to: budget.keep_optional(optional_text(row, "to")?)?,
            });
            Ok(())
        })
        .await?;
    if let Some(done) = child {
        keys.extend(done.keys(parent, budget)?);
    }
    Ok(keys)
}

// One child's rows of the small tables' key list, as they pass.
struct ChildRows {
    name: String,
    sql: Option<String>,
    ids: HashSet<i64>,
    columns: Vec<InboundKeyColumn>,
}

impl ChildRows {
    fn new(name: String) -> Self {
        Self {
            name,
            sql: None,
            ids: HashSet::new(),
            columns: Vec::new(),
        }
    }

    fn keys(self, parent: &Parent<'_>, budget: &mut CatalogBudget) -> Result<Vec<InboundForeignKey>, DriverError> {
        if self.columns.is_empty() {
            budget.release_text(&self.name);
            release(budget, self.sql);
            return Ok(Vec::new());
        }
        parent.keys_of(self.name, self.columns, self.sql, self.ids.len(), budget)
    }
}

// Linear time, since the file chooses both texts. SQLite folds ASCII letters alone, and a quoted name doubles its
// quote character.
fn names_table(sql: &str, table: &str) -> bool {
    let sql = sql.to_ascii_lowercase();
    let table = table.to_ascii_lowercase();
    sql.contains(&table)
        || ['"', '`', '\''].into_iter().any(|quote| {
            let doubled: String = [quote, quote].iter().collect();
            table.contains(quote) && sql.contains(&table.replace(quote, &doubled))
        })
}

// The count is of every key of the child, wherever it points, since the ids number them all.
async fn key_columns_into(
    reader: &mut dyn CatalogReader,
    child: &str,
    parent: &TableRef,
    budget: &mut CatalogBudget,
) -> Result<(Vec<InboundKeyColumn>, usize), DriverError> {
    let query = CatalogQuery::new(catalog::FOREIGN_KEY_LIST_SQL)
        .text(child)
        .text(schema_of(parent));
    let mut ids = HashSet::new();
    let mut columns = Vec::new();
    reader
        .read(query, &mut |row| {
            let id = integer(row, "id")?;
            ids.insert(id);
            if !row
                .text("table")?
                .is_some_and(|target| target.eq_ignore_ascii_case(&parent.name))
            {
                return Ok(());
            }
            columns.push(InboundKeyColumn {
                id,
                seq: integer(row, "seq")?,
                from: budget.keep(text(row, "from")?)?,
                to: budget.keep_optional(optional_text(row, "to")?)?,
            });
            Ok(())
        })
        .await?;
    Ok((columns, ids.len()))
}

struct Parent<'a> {
    table: &'a TableRef,
    shape: &'a TableShape,
    declared: Option<Option<DeclaredComparisons>>,
    primary_key: Vec<String>,
}

impl Parent<'_> {
    fn keys_of(
        &self,
        child: String,
        columns: Vec<InboundKeyColumn>,
        sql: Option<String>,
        count: usize,
        budget: &mut CatalogBudget,
    ) -> Result<Vec<InboundForeignKey>, DriverError> {
        let names = foreign_key_names(
            &child,
            sql.as_deref().and_then(declared_foreign_key_names),
            count,
            budget,
        )?;
        let declared = sql.as_deref().map(DeclaredComparisons::read);
        release(budget, sql);
        let mut keys = inbound_foreign_keys(
            self.table.schema.as_deref(),
            &child,
            columns,
            &names,
            &self.primary_key,
            budget,
        )?;
        for name in &names {
            budget.release_text(name);
        }
        budget.release_text(&child);
        for key in &mut keys {
            for column in &mut key.referenced_columns {
                *column = declared_spelling(column, self.shape.columns.iter().map(|declared| declared.name.as_str()));
            }
            key.child_compares_alike = compares_alike(
                declared.as_ref(),
                self.declared.as_ref(),
                key.columns.iter().zip(&key.referenced_columns),
            );
        }
        Ok(keys)
    }
}

/// SQLite compares a key under the parent columns' affinity and
/// collation, so `=` on a column declared otherwise finds other rows
/// than the key matches. A definition that does not read says nothing
/// either way, so the key is not followed. A missing table is followed,
/// to say that it is missing.
fn compares_alike<'a>(
    child: Option<&Option<DeclaredComparisons>>,
    parent: Option<&Option<DeclaredComparisons>>,
    pairs: impl IntoIterator<Item = (&'a String, &'a String)>,
) -> bool {
    let (Some(child), Some(parent)) = (child, parent) else {
        return true;
    };
    pairs.into_iter().all(|(child_column, parent_column)| {
        match (
            child.as_ref().and_then(|declared| declared.of(child_column)),
            parent.as_ref().and_then(|declared| declared.of(parent_column)),
        ) {
            (Some(child), Some(parent)) => child.alike(parent),
            _ => false,
        }
    })
}

/// How a row can be named again: the primary key, else a unique index
/// over NOT NULL columns covering every row, else the rowid.
pub async fn row_identity(reader: &mut dyn CatalogReader, table: &TableRef) -> Result<RowIdentity, DriverError> {
    let mut budget = CatalogBudget::default();
    let shape = table_shape(reader, table, &mut budget).await?;
    // A view has no rowid and no key, and a virtual table's rowid is
    // whatever its module makes of it.
    if shape.kind != "table" {
        return Ok(RowIdentity::Unordered);
    }
    let primary_key = shape.primary_key();
    if !primary_key.is_empty() {
        return Ok(RowIdentity::UniqueKey { columns: primary_key });
    }
    let not_null: Vec<&str> = shape
        .columns
        .iter()
        .filter(|column| column.not_null)
        .map(|column| column.name.as_str())
        .collect();
    let unique = indexes(reader, table, &shape, &mut budget)
        .await?
        .into_iter()
        .find(|index| {
            index.can_identify_rows()
                && index
                    .key_columns()
                    .iter()
                    .all(|column| not_null.iter().any(|name| name.eq_ignore_ascii_case(column)))
        });
    if let Some(index) = unique {
        return Ok(RowIdentity::UniqueKey {
            columns: index.key_columns(),
        });
    }
    // A column of that name hides the rowid behind it.
    let shadowed = shape
        .columns
        .iter()
        .any(|column| column.name.eq_ignore_ascii_case("rowid"));
    if shape.facts.without_rowid || shadowed {
        return Ok(RowIdentity::Unordered);
    }
    Ok(RowIdentity::EngineRowId(EngineRowId::SqliteRowid))
}

/// The row count ANALYZE last saw, where it ran.
pub async fn table_estimate(reader: &mut dyn CatalogReader, table: &TableRef) -> Result<TableEstimate, DriverError> {
    let schema = quote(schema_of(table));
    let unknown = TableEstimate {
        rows: RowCountEstimate::Unknown,
        heap_blocks: None,
    };
    if !has_table(reader, &schema, "sqlite_stat1").await? {
        return Ok(unknown);
    }
    let query = CatalogQuery::new(catalog::statistics_sql(&schema)).text(&table.name);
    let stat = first(reader, query, |row| optional_text(row, "stat")).await?.flatten();
    let rows = stat
        .as_deref()
        .and_then(|stat| stat.split_whitespace().next())
        .and_then(|first| first.parse::<u64>().ok());
    Ok(match rows {
        Some(rows) => TableEstimate {
            rows: RowCountEstimate::Approximate(rows),
            heap_blocks: None,
        },
        None => unknown,
    })
}

/// A table that is not there keeps nothing a column's type depends on.
pub async fn table_storage(reader: &mut dyn CatalogReader, table: &TableRef) -> Result<TableStorage, DriverError> {
    let schema = table.schema.as_deref().filter(|schema| !schema.is_empty());
    let query = match reader.is_d1() {
        true => CatalogQuery::new(catalog::TABLE_LIST_SQL)
            .text(&table.name)
            .text(MAIN_SCHEMA),
        false => CatalogQuery::new(catalog::TABLE_STORAGE_SQL)
            .text(&table.name)
            .optional_text(schema),
    };
    let strict = first(reader, query, |row| integer(row, "strict")).await?;
    Ok(TableStorage {
        strict: strict.is_some_and(|strict| strict != 0),
        row_store: false,
    })
}

/// The bytes `dbstat` counts for the table and its indexes. SQLite keeps
/// no comment.
pub async fn table_info(reader: &mut dyn CatalogReader, table: &TableRef) -> Result<TableInfo, DriverError> {
    let schema = schema_of(table);
    let query = CatalogQuery::new(catalog::table_pages_sql(&quote(schema)))
        .text(schema)
        .text(&table.name);
    let mut bytes = Vec::new();
    let read = reader
        .read(query, &mut |row| {
            bytes.push((text(row, "type")?, integer(row, "bytes")?));
            Ok(())
        })
        .await;
    match read {
        Ok(()) => Ok(catalog::table_sizes(&bytes)),
        Err(error) if cannot_count_pages(&error) => Ok(TableInfo::default()),
        Err(error) => Err(error),
    }
}

// dbstat is missing from a system SQLite built without SQLITE_ENABLE_DBSTAT_VTAB, and a table or view the user named
// dbstat hides it and lacks its columns. An interrupt, a lock or an I/O error still fails the read.
fn cannot_count_pages(error: &DriverError) -> bool {
    matches!(error, DriverError::Server(diagnostics)
        if diagnostics.message.contains("no such table: dbstat") || diagnostics.message.contains("no such column: d."))
}

pub async fn fetch_table_definition(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
) -> Result<TableDefinition, DriverError> {
    let mut budget = CatalogBudget::default();
    let shape = table_shape(reader, table, &mut budget).await?;
    let schema_sql = quote(schema_of(table));
    let create_statement = create_statement(reader, table, &mut budget).await?;

    let expressions = match (
        &create_statement,
        shape.columns.iter().any(|c| c.generated_storage().is_some()),
    ) {
        (Some(create), true) => generated_expressions(create, &mut budget)?,
        _ => Default::default(),
    };
    let columns = shape
        .visible_columns()
        .map(|column| {
            let mut attributes = column.attributes(&shape.facts);
            attributes.generated = column
                .generated_storage()
                .zip(expressions.get(&column.name).cloned())
                .map(|(storage, expression)| GeneratedColumn { expression, storage });
            ColumnDefinition::new(column.column_info(&shape.facts), attributes)
        })
        .collect();
    let key_columns = shape.primary_key();
    let primary_key = (!key_columns.is_empty()).then_some(PrimaryKeyConstraint {
        name: None,
        columns: key_columns,
    });
    let indexes = indexes(reader, table, &shape, &mut budget).await?;
    let foreign_keys = foreign_key_rows(reader, table, create_statement.as_deref(), &mut budget).await?;
    let foreign_keys =
        resolve_foreign_keys(reader, table, foreign_keys, create_statement.as_deref(), &mut budget).await?;

    let inbound = inbound_keys(reader, table, &shape, &mut budget).await?;

    let source = match create_statement {
        Some(create_statement) => Some(TableSource {
            create_statement,
            dependents: dependents(reader, &schema_sql, &table.name, &mut budget).await?,
        }),
        None => None,
    };

    Ok(TableDefinition {
        table: table.clone(),
        columns,
        primary_key,
        indexes,
        foreign_keys,
        inbound_foreign_keys: inbound,
        source,
        options: None,
        partitioning: None,
        unseen: Vec::new(),
    })
}

/// The CREATE statement SQLite stored for the table.
async fn create_statement(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    budget: &mut CatalogBudget,
) -> Result<Option<String>, DriverError> {
    let schema_sql = quote(schema_of(table));
    let query = CatalogQuery::new(catalog::object_sql(&schema_sql)).text(&table.name);
    let sql = first(reader, query, stored_sql).await?.flatten();
    budget.keep_optional(sql)
}

fn release(budget: &mut CatalogBudget, text: Option<String>) {
    if let Some(text) = text {
        budget.release_text(&text);
    }
}

async fn dependents(
    reader: &mut dyn CatalogReader,
    schema_sql: &str,
    table: &str,
    budget: &mut CatalogBudget,
) -> Result<Vec<tablepro_core::ddl::SchemaObjectSource>, DriverError> {
    let mut schema_rows = Vec::new();
    reader
        .read(CatalogQuery::new(catalog::dependents_sql(schema_sql)), &mut |row| {
            let kind = match row.text("type")? {
                Some("index") => SchemaObjectKind::Index,
                Some("trigger") => SchemaObjectKind::Trigger,
                _ => SchemaObjectKind::View,
            };
            schema_rows.push(SchemaRow {
                kind,
                name: budget.keep(text(row, "name")?)?,
                table: budget.keep(text(row, "tbl_name")?)?,
                sql: budget.keep(stored_sql(row)?.unwrap_or_default())?,
            });
            Ok(())
        })
        .await?;
    Ok(select_dependents(table, schema_rows))
}

async fn indexes(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    shape: &TableShape,
    budget: &mut CatalogBudget,
) -> Result<Vec<IndexInfo>, DriverError> {
    let schema = schema_of(table);
    let mut listed = Vec::new();
    let query = CatalogQuery::new(catalog::INDEX_LIST_SQL)
        .text(&table.name)
        .text(schema);
    reader
        .read(query, &mut |row| {
            listed.push((
                budget.keep(text(row, "name")?)?,
                integer(row, "unique")? != 0,
                integer(row, "partial")? != 0,
                row.text("origin")? == Some("pk"),
            ));
            Ok(())
        })
        .await?;
    let mut indexes = Vec::with_capacity(listed.len() + 1);
    for (name, unique, partial, primary) in listed {
        indexes.push(index(reader, schema, name, unique, partial, primary, budget).await?);
    }
    // An INTEGER PRIMARY KEY is the rowid itself and has no index of its
    // own, but the structure tab still shows the key.
    let key_columns = shape.primary_key();
    if !indexes.iter().any(|index| index.primary) && !key_columns.is_empty() {
        indexes.push(IndexInfo {
            schema: None,
            name: "PRIMARY".to_owned(),
            keys: key_columns
                .into_iter()
                .map(|name| IndexKey::Column {
                    name,
                    descending: false,
                })
                .collect(),
            unique: true,
            primary: true,
            predicate: None,
            definition: None,
            constraint: None,
        });
    }
    Ok(indexes)
}

async fn index(
    reader: &mut dyn CatalogReader,
    schema: &str,
    name: String,
    unique: bool,
    partial: bool,
    primary: bool,
    budget: &mut CatalogBudget,
) -> Result<IndexInfo, DriverError> {
    let query = CatalogQuery::new(catalog::index_sql(&quote(schema))).text(&name);
    let stored_sql = budget.keep_optional(first(reader, query, stored_sql).await?.flatten())?;
    let mut listed = Vec::new();
    let query = CatalogQuery::new(catalog::INDEX_XINFO_SQL).text(&name).text(schema);
    reader
        .read(query, &mut |row| {
            let column = budget.keep_optional(optional_text(row, "name")?)?;
            listed.push((integer(row, "cid")?, integer(row, "desc")? != 0, column));
            Ok(())
        })
        .await?;
    let parsed = match stored_sql.as_deref() {
        Some(sql) if partial || listed.iter().any(|(cid, _, _)| *cid == -2) => {
            parse_fits(budget, sql)?;
            read_index_sql(sql)
        }
        _ => None,
    };
    let mut keys = Vec::with_capacity(listed.len());
    for (position, (cid, descending, column)) in listed.into_iter().enumerate() {
        keys.push(match (cid, column) {
            (-2, _) => IndexKey::Expression {
                sql: budget.keep(
                    parsed
                        .as_ref()
                        .and_then(|parsed| parsed.keys.get(position).cloned())
                        .unwrap_or_default(),
                )?,
                descending,
            },
            (-1, _) => IndexKey::Column {
                name: "rowid".to_owned(),
                descending,
            },
            (_, column) => IndexKey::Column {
                name: column.unwrap_or_default(),
                descending,
            },
        });
    }
    let predicate = match partial {
        false => None,
        true => parsed.and_then(|parsed| parsed.predicate),
    };
    let definition = match stored_sql {
        Some(sql) => {
            let definition = budget.keep(in_schema(&sql, schema))?;
            budget.release_text(&sql);
            Some(definition)
        }
        None => None,
    };
    Ok(IndexInfo {
        schema: None,
        name,
        keys,
        unique,
        primary,
        predicate,
        definition,
        constraint: None,
    })
}

async fn table_shape(
    reader: &mut dyn CatalogReader,
    table: &TableRef,
    budget: &mut CatalogBudget,
) -> Result<TableShape, DriverError> {
    let schema = schema_of(table);
    let query = CatalogQuery::new(catalog::TABLE_LIST_SQL)
        .text(&table.name)
        .text(schema);
    let listed = first(reader, query, |row| {
        Ok((
            text(row, "type")?,
            integer(row, "wr")? != 0,
            integer(row, "strict")? != 0,
        ))
    })
    .await?;
    let Some((kind, without_rowid, strict)) = listed else {
        return Err(no_such_table(schema, &table.name));
    };

    let columns = column_rows(reader, &table.name, schema, budget).await?;
    let single_column_key = columns.iter().filter(|column| column.pk > 0).count() == 1;
    let mut facts = TableFacts {
        strict,
        without_rowid,
        single_column_key,
        descending_key: false,
    };
    if let Some(candidate) = columns.iter().find(|column| column.is_rowid_candidate(&facts)) {
        let sql = create_statement(reader, table, budget).await?;
        facts.descending_key = sql
            .as_deref()
            .is_some_and(|sql| declared_descending_key(sql, &candidate.name));
        release(budget, sql);
    }
    Ok(TableShape { kind, facts, columns })
}

pub(crate) async fn has_table(
    reader: &mut dyn CatalogReader,
    schema_sql: &str,
    name: &str,
) -> Result<bool, DriverError> {
    let query = CatalogQuery::new(catalog::has_table_sql(schema_sql)).text(name);
    let found = first(reader, query, |row| integer(row, "found")).await?;
    Ok(found.is_some_and(|found| found > 0))
}

async fn schema_names(reader: &mut dyn CatalogReader) -> Result<Vec<String>, DriverError> {
    // D1 refuses the list, and has no ATTACH to add to it.
    if reader.is_d1() {
        return Ok(vec![MAIN_SCHEMA.to_owned()]);
    }
    let mut names = Vec::new();
    reader
        .read(CatalogQuery::new(catalog::DATABASE_LIST_SQL), &mut |row| {
            names.push(text(row, "name")?);
            Ok(())
        })
        .await?;
    Ok(names)
}

fn catalog_bytes() -> i64 {
    i64::try_from(ByteLimit::CATALOG_DEFAULT.get()).unwrap_or(i64::MAX)
}

pub(crate) fn schema_of(table: &TableRef) -> &str {
    table
        .schema
        .as_deref()
        .filter(|schema| !schema.is_empty())
        .unwrap_or(MAIN_SCHEMA)
}

/// `main` is where an unqualified name already resolves, so its objects
/// carry no schema.
fn qualifier(schema: &str) -> Option<String> {
    (schema != MAIN_SCHEMA).then(|| schema.to_owned())
}

// SQLite stores the name bare, and a TEMP table of the same name would catch an unqualified statement.
fn in_schema(sql: &str, schema: &str) -> String {
    let head = ["CREATE UNIQUE INDEX ", "CREATE INDEX "]
        .into_iter()
        .find(|head| sql.starts_with(head));
    match head {
        Some(head) => format!("{head}{}.{}", quote(schema), &sql[head.len()..]),
        None => sql.to_owned(),
    }
}

pub(crate) fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn referential_action(keyword: &str) -> Option<ReferentialAction> {
    ReferentialAction::ALL
        .into_iter()
        .find(|action| action.as_sql().eq_ignore_ascii_case(keyword.trim()))
}

fn no_such_table(schema: &str, name: &str) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(
        Some(ServerCode::Sqlite {
            primary: SQLITE_ERROR,
            extended: SQLITE_ERROR,
        }),
        format!("no such table: {schema}.{name}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_named_in_any_case_and_quote_style() {
        let sql = "CREATE TABLE c (a REFERENCES \"WE\"\"IRD\", b REFERENCES 'it''s', d REFERENCES `x``y`)";

        assert!(names_table(sql, "we\"ird"));
        assert!(names_table(sql, "IT's"));
        assert!(names_table(sql, "x`y"));
        assert!(!names_table(sql, "other"));
        assert!(!names_table(&"a".repeat(1 << 20), &format!("{}b", "a".repeat(1 << 14))));
    }
}
