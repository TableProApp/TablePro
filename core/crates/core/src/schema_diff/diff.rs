use std::collections::{BTreeSet, HashMap};

use crate::ddl::{
    DraftColumn, DraftTableOptions, PrimaryKeyChange, PrimaryKeyConstraint, ReferentialAction, TableChanges,
    TableDefinition, TableDraft, diff_table,
};
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, IndexKey, TableRef};

/// Schema names used when matching tables and normalizing foreign keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchemaDiffOptions {
    pub source_schema: String,
    pub target_schema: String,
}

impl SchemaDiffOptions {
    pub fn new(source_schema: impl Into<String>, target_schema: impl Into<String>) -> Self {
        Self {
            source_schema: source_schema.into(),
            target_schema: target_schema.into(),
        }
    }
}

/// Outcome of comparing one table between source and target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableDiffStatus {
    OnlyInSource,
    OnlyInTarget,
    Differs,
    Identical,
    Unreadable,
}

/// Comparison result for one table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableDiff {
    pub table_name: String,
    pub status: TableDiffStatus,
    pub changes: Option<TableChanges>,
    /// Non-blocking findings such as matched index or foreign key name differences.
    pub notes: Vec<String>,
}

/// Ordered comparison result for a pair of schemas.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SchemaDiff {
    pub tables: Vec<TableDiff>,
}

impl SchemaDiff {
    /// Whether at least one table needs a create, alter, or drop.
    pub fn has_changes(&self) -> bool {
        self.tables.iter().any(|table| {
            matches!(
                table.status,
                TableDiffStatus::OnlyInSource | TableDiffStatus::OnlyInTarget | TableDiffStatus::Differs
            )
        })
    }

    pub fn only_in_source(&self) -> Vec<&TableDiff> {
        self.with_status(TableDiffStatus::OnlyInSource)
    }

    pub fn only_in_target(&self) -> Vec<&TableDiff> {
        self.with_status(TableDiffStatus::OnlyInTarget)
    }

    pub fn differing(&self) -> Vec<&TableDiff> {
        self.with_status(TableDiffStatus::Differs)
    }

    pub fn identical(&self) -> Vec<&TableDiff> {
        self.with_status(TableDiffStatus::Identical)
    }

    pub fn unreadable(&self) -> Vec<&TableDiff> {
        self.with_status(TableDiffStatus::Unreadable)
    }

    fn with_status(&self, status: TableDiffStatus) -> Vec<&TableDiff> {
        self.tables.iter().filter(|table| table.status == status).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct MatchKey {
    name: String,
    schema: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum NormalizedIndexKey {
    Column { name: String, descending: bool },
    Expression { sql: String, descending: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct IndexSignature {
    keys: Vec<NormalizedIndexKey>,
    unique: bool,
    predicate: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FkSignature {
    columns: Vec<String>,
    ref_schema: Option<String>,
    ref_table: String,
    ref_columns: Vec<String>,
    on_delete: Option<ReferentialAction>,
    on_update: Option<ReferentialAction>,
}

/// Compare source and target table definitions so the diff describes how to
/// bring the target schema in line with the source schema.
///
/// Tables listed in `unreadable_source` or `unreadable_target` are reported as
/// `TableDiffStatus::Unreadable` and are never flagged for creation or drop.
pub fn diff_schemas(
    source: &[TableDefinition],
    target: &[TableDefinition],
    unreadable_source: &[String],
    unreadable_target: &[String],
    options: &SchemaDiffOptions,
) -> SchemaDiff {
    let source_schema = schema_opt(&options.source_schema);
    let target_schema = schema_opt(&options.target_schema);
    let remap = crossing(options);

    let unreadable_src: BTreeSet<MatchKey> = unreadable_source
        .iter()
        .map(|raw| unreadable_key(raw, source_schema, remap))
        .collect();
    let unreadable_tgt: BTreeSet<MatchKey> = unreadable_target
        .iter()
        .map(|raw| unreadable_key(raw, target_schema, None))
        .collect();

    let source_by_key = index_tables(source, source_schema, remap);
    let target_by_key = index_tables(target, target_schema, None);

    let mut all_keys: BTreeSet<MatchKey> = BTreeSet::new();
    all_keys.extend(unreadable_src.iter().cloned());
    all_keys.extend(unreadable_tgt.iter().cloned());
    all_keys.extend(source_by_key.keys().cloned());
    all_keys.extend(target_by_key.keys().cloned());

    let mut tables = Vec::with_capacity(all_keys.len());
    for key in all_keys {
        let src_unreadable = unreadable_src.contains(&key);
        let tgt_unreadable = unreadable_tgt.contains(&key);
        if src_unreadable || tgt_unreadable {
            let note = match (src_unreadable, tgt_unreadable) {
                (true, true) => "Table could not be read on source or target.",
                (true, false) => "Table could not be read on source.",
                (false, true) => "Table could not be read on target.",
                (false, false) => continue,
            };
            tables.push(TableDiff {
                table_name: key.name,
                status: TableDiffStatus::Unreadable,
                changes: None,
                notes: vec![note.to_owned()],
            });
            continue;
        }
        match (source_by_key.get(&key), target_by_key.get(&key)) {
            (Some(_), None) => tables.push(TableDiff {
                table_name: key.name,
                status: TableDiffStatus::OnlyInSource,
                changes: None,
                notes: Vec::new(),
            }),
            (None, Some(_)) => tables.push(TableDiff {
                table_name: key.name,
                status: TableDiffStatus::OnlyInTarget,
                changes: None,
                notes: Vec::new(),
            }),
            (Some(src), Some(tgt)) => tables.push(compare_table(src, tgt, options)),
            (None, None) => {}
        }
    }

    SchemaDiff { tables }
}

fn compare_table(source: &TableDefinition, target: &TableDefinition, options: &SchemaDiffOptions) -> TableDiff {
    let mut normalized_target = target.clone();
    let target_own_schema = effective_schema(&target.table, schema_opt(&options.target_schema));
    for key in &mut normalized_target.foreign_keys {
        normalize_fk_schema(key, target_own_schema, options, false);
    }

    let source_own_schema = effective_schema(&source.table, schema_opt(&options.source_schema));
    let mut normalized_source_fks = source.foreign_keys.clone();
    for key in &mut normalized_source_fks {
        normalize_fk_schema(key, source_own_schema, options, true);
    }

    let mut notes = Vec::new();
    let columns = align_columns(&source.columns, &normalized_target);
    let mut indexes: Vec<IndexInfo> = normalized_target
        .indexes
        .iter()
        .filter(|index| index.primary)
        .cloned()
        .collect();
    indexes.extend(align_indexes(&source.indexes, &normalized_target.indexes, &mut notes));
    let foreign_keys = align_foreign_keys(&normalized_source_fks, &normalized_target.foreign_keys, &mut notes);

    // `next_auto_increment` tracks live rows rather than schema structure.
    let options_draft = source.options.as_ref().map(|opts| DraftTableOptions {
        next_auto_increment: normalized_target
            .options
            .as_ref()
            .and_then(|target_opts| target_opts.next_auto_increment),
        ..DraftTableOptions::from_options(opts)
    });

    let draft = TableDraft {
        table: normalized_target.table.clone(),
        columns,
        indexes,
        foreign_keys,
        options: options_draft,
    };

    let mut changes = diff_table(&normalized_target, &draft);
    // `diff_table` compares primary keys as sets, so re-check column order explicitly.
    changes.primary_key = primary_key_override(source, &normalized_target);

    if changes.is_empty() {
        TableDiff {
            table_name: source.table.name.clone(),
            status: TableDiffStatus::Identical,
            changes: None,
            notes,
        }
    } else {
        TableDiff {
            table_name: source.table.name.clone(),
            status: TableDiffStatus::Differs,
            changes: Some(changes),
            notes,
        }
    }
}

fn align_columns(source_columns: &[crate::ddl::ColumnDefinition], target: &TableDefinition) -> Vec<DraftColumn> {
    source_columns
        .iter()
        .map(|source_column| {
            let mut draft = DraftColumn::from_definition(source_column.clone());
            draft.original = target.column(source_column.name()).cloned();
            draft
        })
        .collect()
}

fn align_indexes(
    source_indexes: &[IndexInfo],
    target_indexes: &[IndexInfo],
    notes: &mut Vec<String>,
) -> Vec<IndexInfo> {
    let mut remaining: Vec<&IndexInfo> = target_indexes.iter().filter(|index| !index.primary).collect();
    let mut aligned = Vec::new();

    for source_index in source_indexes.iter().filter(|index| !index.primary) {
        let signature = index_signature(source_index);
        if let Some(position) = remaining.iter().position(|target| index_signature(target) == signature) {
            let matched = remaining.remove(position);
            // Reuse the target entry so `diff_table` does not emit a drop and add for
            // differing names or `definition` formatting.
            if source_index.name != matched.name {
                notes.push(format!(
                    "Index {} matches {} on the target; names differ.",
                    source_index.name, matched.name
                ));
            }
            aligned.push(matched.clone());
        } else {
            aligned.push(source_index.clone());
        }
    }

    aligned
}

fn align_foreign_keys(
    source_keys: &[ForeignKeyInfo],
    target_keys: &[ForeignKeyInfo],
    notes: &mut Vec<String>,
) -> Vec<ForeignKeyInfo> {
    let mut remaining: Vec<&ForeignKeyInfo> = target_keys.iter().collect();
    let mut aligned = Vec::new();

    for source_key in source_keys {
        let signature = fk_signature(source_key);
        if let Some(position) = remaining.iter().position(|target| fk_signature(target) == signature) {
            let matched = remaining.remove(position);
            // Reuse the target entry so `diff_table` does not recreate an equivalent key
            // solely because constraint names differ.
            if source_key.name != matched.name {
                notes.push(format!(
                    "Foreign key {} matches {} on the target; names differ.",
                    source_key.name, matched.name
                ));
            }
            aligned.push(matched.clone());
        } else {
            aligned.push(source_key.clone());
        }
    }

    aligned
}

fn primary_key_override(source: &TableDefinition, target: &TableDefinition) -> Option<PrimaryKeyChange> {
    let source_key = ordered_primary_key(source);
    let target_key = ordered_primary_key(target);
    if source_key == target_key {
        return None;
    }
    Some(PrimaryKeyChange {
        from: effective_primary_key_constraint(target),
        to: source_key.into_iter().map(str::to_owned).collect(),
    })
}

fn ordered_primary_key(table: &TableDefinition) -> Vec<&str> {
    if let Some(constraint) = &table.primary_key {
        return constraint.columns.iter().map(String::as_str).collect();
    }
    table
        .columns
        .iter()
        .filter(|column| column.info.primary_key)
        .map(crate::ddl::ColumnDefinition::name)
        .collect()
}

fn effective_primary_key_constraint(table: &TableDefinition) -> Option<PrimaryKeyConstraint> {
    table.primary_key.clone().or_else(|| {
        let columns: Vec<String> = table
            .columns
            .iter()
            .filter(|column| column.info.primary_key)
            .map(|column| column.name().to_owned())
            .collect();
        (!columns.is_empty()).then_some(PrimaryKeyConstraint { name: None, columns })
    })
}

fn index_signature(index: &IndexInfo) -> IndexSignature {
    let keys = index
        .keys
        .iter()
        .map(|key| match key {
            IndexKey::Column { name, descending } => NormalizedIndexKey::Column {
                name: name.clone(),
                descending: *descending,
            },
            IndexKey::Expression { sql, descending } => NormalizedIndexKey::Expression {
                sql: normalize_sql_fragment(sql),
                descending: *descending,
            },
        })
        .collect();
    let predicate = index
        .predicate
        .as_deref()
        .map(normalize_sql_fragment)
        .filter(|text| !text.is_empty());
    IndexSignature {
        keys,
        unique: index.unique,
        predicate,
    }
}

fn fk_signature(key: &ForeignKeyInfo) -> FkSignature {
    FkSignature {
        columns: key.columns.clone(),
        ref_schema: key.ref_schema.as_deref().and_then(schema_opt).map(str::to_owned),
        ref_table: key.ref_table.clone(),
        ref_columns: key.ref_columns.clone(),
        on_delete: key.on_delete,
        on_update: key.on_update,
    }
}

fn normalize_fk_schema(
    key: &mut ForeignKeyInfo,
    own_schema: Option<&str>,
    options: &SchemaDiffOptions,
    is_source: bool,
) {
    let target_schema = schema_opt(&options.target_schema);
    let current = key.ref_schema.as_deref().and_then(schema_opt).or(own_schema);
    if is_source
        && let Some((src, dst)) = crossing(options)
        && current == Some(src)
    {
        key.ref_schema = Some(dst.to_owned());
        return;
    }
    if current.is_some() {
        key.ref_schema = current.map(str::to_owned);
    } else if target_schema.is_some() {
        key.ref_schema = target_schema.map(str::to_owned);
    }
}

fn normalize_sql_fragment(text: &str) -> String {
    let trimmed = text.trim();
    let mut out = String::with_capacity(trimmed.len());
    let mut quote: Option<char> = None;
    let mut pending_space = false;

    for ch in trimmed.chars() {
        if let Some(open) = quote {
            out.push(ch);
            if ch == open {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '\'' | '"' | '`') {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            quote = Some(ch);
            out.push(ch);
            continue;
        }
        if ch.is_ascii_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(ch);
    }
    out
}

fn index_tables<'a>(
    tables: &'a [TableDefinition],
    listed_schema: Option<&str>,
    remap: Option<(&str, &str)>,
) -> HashMap<MatchKey, &'a TableDefinition> {
    let mut map = HashMap::with_capacity(tables.len());
    for table in tables {
        let key = table_match_key(&table.table, listed_schema, remap);
        map.entry(key).or_insert(table);
    }
    map
}

fn table_match_key(table: &TableRef, listed_schema: Option<&str>, remap: Option<(&str, &str)>) -> MatchKey {
    let schema = effective_schema(table, listed_schema);
    MatchKey {
        name: table.name.clone(),
        schema: remap_schema(schema, remap),
    }
}

fn unreadable_key(raw: &str, listed_schema: Option<&str>, remap: Option<(&str, &str)>) -> MatchKey {
    let (schema, name) = match raw.split_once('.') {
        Some((schema, table)) => (schema_opt(schema).or(listed_schema), table),
        None => (listed_schema, raw),
    };
    MatchKey {
        name: name.to_owned(),
        schema: remap_schema(schema, remap),
    }
}

fn effective_schema<'a>(table: &'a TableRef, listed_schema: Option<&'a str>) -> Option<&'a str> {
    table.schema.as_deref().and_then(schema_opt).or(listed_schema)
}

fn remap_schema(schema: Option<&str>, remap: Option<(&str, &str)>) -> Option<String> {
    match (schema, remap) {
        (Some(current), Some((src, dst))) if current == src => Some(dst.to_owned()),
        (other, _) => other.map(str::to_owned),
    }
}

fn crossing(options: &SchemaDiffOptions) -> Option<(&str, &str)> {
    let src = schema_opt(&options.source_schema)?;
    let dst = schema_opt(&options.target_schema)?;
    (src != dst).then_some((src, dst))
}

pub(super) fn schema_opt(name: &str) -> Option<&str> {
    (!name.is_empty()).then_some(name)
}
