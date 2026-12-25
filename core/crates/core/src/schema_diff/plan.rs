use std::collections::{BTreeMap, BTreeSet};

use crate::ddl::{
    BuildDdlError, ChangeReview, DdlDialect, DdlPlan, DestructiveChange, DropTableOptions, TableDefinition, TableDraft,
};
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::TableRef;

use super::diff::{SchemaDiff, TableDiff, TableDiffStatus, schema_opt};

/// Sync action that a step attempted to plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableSyncAction {
    Create,
    Alter,
    Drop,
}

/// One ordered table operation in a schema sync plan, or a refusal from the engine dialect.
#[derive(Debug, Clone, PartialEq)]
pub enum TableSyncStep {
    Create {
        table_name: String,
        plan: DdlPlan,
    },
    Alter {
        table_name: String,
        plan: DdlPlan,
    },
    Drop {
        table_name: String,
        plan: DdlPlan,
    },
    Refused {
        table_name: String,
        action: TableSyncAction,
        error: BuildDdlError,
    },
}

impl TableSyncStep {
    pub fn table_name(&self) -> &str {
        match self {
            Self::Create { table_name, .. }
            | Self::Alter { table_name, .. }
            | Self::Drop { table_name, .. }
            | Self::Refused { table_name, .. } => table_name,
        }
    }

    pub fn plan(&self) -> Option<&DdlPlan> {
        match self {
            Self::Create { plan, .. } | Self::Alter { plan, .. } | Self::Drop { plan, .. } => Some(plan),
            Self::Refused { .. } => None,
        }
    }
}

/// A destructive alteration reported by `ChangeReview` alongside its table name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDestructiveChange {
    pub table_name: String,
    pub change: DestructiveChange,
}

/// Ordered DDL sync plan derived from a `SchemaDiff`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SchemaSyncPlan {
    pub steps: Vec<TableSyncStep>,
    /// Combined SQL script for all non-refused steps, in execution order.
    pub sql: String,
    /// True when any step drops a table or any alter step reports a destructive change.
    pub requires_confirmation: bool,
    pub destructive: Vec<TableDestructiveChange>,
}

impl SchemaSyncPlan {
    pub fn statements(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter_map(TableSyncStep::plan)
            .flat_map(DdlPlan::sql)
            .collect()
    }

    pub fn has_refusals(&self) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step, TableSyncStep::Refused { .. }))
    }

    pub fn has_drops(&self) -> bool {
        self.steps.iter().any(|step| matches!(step, TableSyncStep::Drop { .. }))
    }
}

/// Build an ordered sync plan that moves `target_tables` toward `source_tables`.
///
/// Drops are ordered children-first, creates are ordered parents-first (breaking
/// foreign key cycles deterministically), and alters run in table-name order.
/// Unreadable and identical tables are skipped.
pub fn plan_schema_sync(
    diff: &SchemaDiff,
    source_tables: &[TableDefinition],
    target_tables: &[TableDefinition],
    ddl: &dyn DdlDialect,
    target_schema: &str,
) -> SchemaSyncPlan {
    let mut steps = Vec::new();
    let mut destructive = Vec::new();

    plan_drops(diff, target_tables, ddl, target_schema, &mut steps);
    plan_creates(diff, source_tables, ddl, target_schema, &mut steps);
    plan_alters(diff, target_tables, ddl, target_schema, &mut steps, &mut destructive);

    let has_drop = steps.iter().any(|step| matches!(step, TableSyncStep::Drop { .. }));
    let requires_confirmation = has_drop || !destructive.is_empty();
    let sql = join_script(steps.iter().filter_map(TableSyncStep::plan).flat_map(DdlPlan::sql));

    SchemaSyncPlan {
        steps,
        sql,
        requires_confirmation,
        destructive,
    }
}

fn plan_drops(
    diff: &SchemaDiff,
    target_tables: &[TableDefinition],
    ddl: &dyn DdlDialect,
    target_schema: &str,
    steps: &mut Vec<TableSyncStep>,
) {
    let drop_names: Vec<String> = diff
        .tables
        .iter()
        .filter(|table| table.status == TableDiffStatus::OnlyInTarget)
        .map(|table| table.table_name.clone())
        .collect();
    let ordered = order_by_fk(&drop_names, target_tables, target_schema, false);
    let preferred = schema_opt(target_schema);

    for table_name in ordered {
        let table_ref = match find_table(target_tables, &table_name, preferred) {
            Some(target) => target_ref(target_schema, &target.table),
            None => TableRef::new(preferred.map(str::to_owned), table_name.clone()),
        };
        match ddl.plan_drop_table(&table_ref, DropTableOptions::default()) {
            Ok(plan) => steps.push(TableSyncStep::Drop { table_name, plan }),
            Err(error) => steps.push(TableSyncStep::Refused {
                table_name,
                action: TableSyncAction::Drop,
                error,
            }),
        }
    }
}

fn plan_creates(
    diff: &SchemaDiff,
    source_tables: &[TableDefinition],
    ddl: &dyn DdlDialect,
    target_schema: &str,
    steps: &mut Vec<TableSyncStep>,
) {
    let create_names: Vec<String> = diff
        .tables
        .iter()
        .filter(|table| table.status == TableDiffStatus::OnlyInSource)
        .map(|table| table.table_name.clone())
        .collect();
    let ordered = order_by_fk(&create_names, source_tables, target_schema, true);
    let preferred = schema_opt(target_schema);

    for table_name in ordered {
        let Some(source) = find_table(source_tables, &table_name, preferred) else {
            steps.push(TableSyncStep::Refused {
                table_name,
                action: TableSyncAction::Create,
                error: BuildDdlError::NoTableSource,
            });
            continue;
        };
        let draft = normalize_draft_for_target(source, target_schema);
        match ddl.plan_create_table(&draft) {
            Ok(plan) => steps.push(TableSyncStep::Create { table_name, plan }),
            Err(error) => steps.push(TableSyncStep::Refused {
                table_name,
                action: TableSyncAction::Create,
                error,
            }),
        }
    }
}

fn plan_alters(
    diff: &SchemaDiff,
    target_tables: &[TableDefinition],
    ddl: &dyn DdlDialect,
    target_schema: &str,
    steps: &mut Vec<TableSyncStep>,
    destructive: &mut Vec<TableDestructiveChange>,
) {
    let mut alters: Vec<&TableDiff> = diff
        .tables
        .iter()
        .filter(|table| table.status == TableDiffStatus::Differs)
        .collect();
    alters.sort_by(|left, right| left.table_name.cmp(&right.table_name));
    let preferred = schema_opt(target_schema);

    for entry in alters {
        let Some(changes) = entry.changes.as_ref() else {
            continue;
        };
        let Some(target) = find_table(target_tables, &entry.table_name, preferred) else {
            steps.push(TableSyncStep::Refused {
                table_name: entry.table_name.clone(),
                action: TableSyncAction::Alter,
                error: BuildDdlError::NoTableSource,
            });
            continue;
        };
        let retargeted;
        let original = if !target_schema.is_empty() && target.table.schema.as_deref() != Some(target_schema) {
            retargeted = TableDefinition {
                table: target_ref(target_schema, &target.table),
                ..target.clone()
            };
            &retargeted
        } else {
            target
        };
        match ddl.plan_alter_table(original, changes) {
            Ok(plan) => {
                let review = ChangeReview::review(changes, &plan);
                destructive.extend(review.destructive.into_iter().map(|change| TableDestructiveChange {
                    table_name: entry.table_name.clone(),
                    change,
                }));
                steps.push(TableSyncStep::Alter {
                    table_name: entry.table_name.clone(),
                    plan,
                });
            }
            Err(error) => steps.push(TableSyncStep::Refused {
                table_name: entry.table_name.clone(),
                action: TableSyncAction::Alter,
                error,
            }),
        }
    }
}

fn order_by_fk(names: &[String], tables: &[TableDefinition], target_schema: &str, parents_first: bool) -> Vec<String> {
    let candidates: BTreeSet<String> = names.iter().cloned().collect();
    let preferred = schema_opt(target_schema);
    let mut in_degree: BTreeMap<String, usize> = candidates.iter().map(|name| (name.clone(), 0)).collect();
    let mut dependents: BTreeMap<String, BTreeSet<String>> =
        candidates.iter().map(|name| (name.clone(), BTreeSet::new())).collect();

    for child in &candidates {
        let Some(table) = find_table(tables, child, preferred) else {
            continue;
        };
        let parents: BTreeSet<&str> = table
            .foreign_keys
            .iter()
            .filter(|fk| is_local_ref(fk, table, target_schema))
            .map(|fk| fk.ref_table.as_str())
            .filter(|parent| *parent != child.as_str() && candidates.contains(*parent))
            .collect();
        for parent in parents {
            let (before, after) = if parents_first {
                (parent, child.as_str())
            } else {
                (child.as_str(), parent)
            };
            if let Some(next_nodes) = dependents.get_mut(before)
                && next_nodes.insert(after.to_owned())
                && let Some(degree) = in_degree.get_mut(after)
            {
                *degree += 1;
            }
        }
    }

    let mut ready: BTreeSet<String> = in_degree
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(name, _)| name.clone())
        .collect();
    let mut remaining = candidates;
    let mut ordered = Vec::with_capacity(remaining.len());

    while !remaining.is_empty() {
        let Some(next) = ready.pop_first().or_else(|| remaining.iter().next().cloned()) else {
            break;
        };
        if !remaining.remove(&next) {
            continue;
        }
        ordered.push(next.clone());
        let Some(next_nodes) = dependents.get(&next) else {
            continue;
        };
        for dep in next_nodes {
            if !remaining.contains(dep) {
                continue;
            }
            if let Some(degree) = in_degree.get_mut(dep) {
                *degree = degree.saturating_sub(1);
                if *degree == 0 {
                    ready.insert(dep.clone());
                }
            }
        }
    }

    ordered
}

fn normalize_draft_for_target(source: &TableDefinition, target_schema: &str) -> TableDraft {
    let mut draft = TableDraft::from_definition(source);
    draft.table = target_ref(target_schema, &source.table);
    if !target_schema.is_empty() {
        let source_schema = source.table.schema.as_deref().and_then(schema_opt);
        for key in &mut draft.foreign_keys {
            let ref_schema = key.ref_schema.as_deref().and_then(schema_opt);
            if ref_schema.is_none() || (source_schema.is_some() && ref_schema == source_schema) {
                key.ref_schema = Some(target_schema.to_owned());
            }
        }
    }
    draft
}

fn is_local_ref(fk: &ForeignKeyInfo, table: &TableDefinition, target_schema: &str) -> bool {
    match fk.ref_schema.as_deref().and_then(schema_opt) {
        None => true,
        Some(schema) => {
            Some(schema) == schema_opt(target_schema)
                || Some(schema) == table.table.schema.as_deref().and_then(schema_opt)
        }
    }
}

fn find_table<'a>(
    tables: &'a [TableDefinition],
    table_name: &str,
    preferred_schema: Option<&str>,
) -> Option<&'a TableDefinition> {
    tables
        .iter()
        .find(|table| {
            table.table.name == table_name
                && preferred_schema
                    .is_none_or(|schema| table.table.schema.as_deref().and_then(schema_opt) == Some(schema))
        })
        .or_else(|| tables.iter().find(|table| table.table.name == table_name))
}

fn target_ref(target_schema: &str, fallback: &TableRef) -> TableRef {
    let schema = match schema_opt(target_schema) {
        Some(schema) => Some(schema.to_owned()),
        None => fallback.schema.clone(),
    };
    TableRef::new(schema, fallback.name.clone())
}

fn join_script<'a>(statements: impl IntoIterator<Item = &'a str>) -> String {
    statements
        .into_iter()
        .map(|statement| format!("{statement};"))
        .collect::<Vec<_>>()
        .join("\n\n")
}
