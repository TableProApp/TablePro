use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{RefusedTable, SchemaDiff, SchemaSyncPlan, SyncAction, SyncRefusal, SyncStep, TableDiff, TableDiffStatus};
use crate::ddl::{
    ChangeReview, DdlDialect, DdlPlan, DropTableOptions, InboundForeignKey, TableChanges, TableDefinition,
    TablePartitioning,
};
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, TableRef};
use crate::stable_topological::stable_topological;

/// The writes that make the target like the source, for the tables the
/// diff still holds.
///
/// Where foreign keys can be added to a table that exists, they go
/// first and come last, so no order of the tables matters in between:
/// two new tables may point at each other, and a key both ends of which
/// change type is made again. SQLite takes a key to a table that is not
/// there yet, and changes one only by a rebuild, so there the tables
/// keep their keys and are written whole.
///
/// A table the engine refuses gets no step at all, and neither does one
/// that needs it.
pub fn plan_schema_sync(diff: &SchemaDiff, ddl: &dyn DdlDialect) -> SchemaSyncPlan {
    let mut refused: BTreeMap<usize, SyncRefusal> = BTreeMap::new();
    // Each round refuses at least one table more, so this ends.
    loop {
        let round = Round::new(diff, ddl, &refused).plan();
        if round.refused.is_empty() {
            return SchemaSyncPlan {
                steps: round.steps,
                refused: refused
                    .into_iter()
                    .filter_map(|(at, refusal)| {
                        Some(RefusedTable {
                            table: diff.tables[at].table()?.clone(),
                            refusal,
                        })
                    })
                    .collect(),
            };
        }
        refused.extend(round.refused);
    }
}

/// One try at the whole plan, without the tables refused so far.
struct Round<'a> {
    diff: &'a SchemaDiff,
    ddl: &'a dyn DdlDialect,
    /// Foreign keys are dropped and added apart from the tables.
    keys_apart: bool,
    creates: Vec<usize>,
    alters: Vec<usize>,
    drops: Vec<usize>,
    left_out: &'a BTreeMap<usize, SyncRefusal>,
    /// The target's tables, and the tables as the target names them.
    current: HashMap<&'a TableRef, usize>,
    wanted: HashMap<&'a TableRef, usize>,
    /// The keys of existing tables dropped first and added last.
    released: BTreeMap<usize, Vec<ForeignKeyInfo>>,
    added: BTreeMap<usize, Vec<ForeignKeyInfo>>,
    /// The foreign keys the steps so far dropped, by their table, and the
    /// ones they added, by the table they point at.
    gone: Vec<(TableRef, String)>,
    come: Vec<(TableRef, InboundForeignKey)>,
    steps: Vec<SyncStep>,
    refused: BTreeMap<usize, SyncRefusal>,
}

impl<'a> Round<'a> {
    fn new(diff: &'a SchemaDiff, ddl: &'a dyn DdlDialect, left_out: &'a BTreeMap<usize, SyncRefusal>) -> Self {
        let capabilities = ddl.capabilities();
        let chosen = |test: &dyn Fn(&TableDiff) -> bool| -> Vec<usize> {
            (0..diff.tables.len())
                .filter(|at| !left_out.contains_key(at) && test(&diff.tables[*at]))
                .collect()
        };
        let by_name = |definition: &dyn Fn(&'a TableDiff) -> Option<&'a TableDefinition>| {
            diff.tables
                .iter()
                .enumerate()
                .filter_map(|(at, table)| Some((&definition(table)?.table, at)))
                .collect()
        };
        Self {
            diff,
            ddl,
            keys_apart: capabilities.add_foreign_key
                && capabilities.drop_foreign_key
                && !ddl.declares_missing_parents(),
            creates: chosen(&|table| table.status == TableDiffStatus::OnlyInSource),
            alters: chosen(&|table| table.changes.is_some()),
            drops: chosen(&|table| table.status == TableDiffStatus::OnlyInTarget),
            left_out,
            current: by_name(&|table| table.current.as_ref()),
            wanted: by_name(&|table| table.wanted.as_ref()),
            released: BTreeMap::new(),
            added: BTreeMap::new(),
            gone: Vec::new(),
            come: Vec::new(),
            steps: Vec::new(),
            refused: BTreeMap::new(),
        }
    }

    fn plan(mut self) -> Self {
        self.refuse_unwritable();
        if !self.refused.is_empty() {
            // What needs them is refused in the next round.
            return self;
        }
        self.refuse_dependents();
        if self.keys_apart {
            self.set_keys_apart();
        }
        let drops = self.drop_order();
        self.refuse_referenced(&drops);
        self.release_keys();
        if self.keys_apart {
            self.drop_tables(&drops);
            self.alter_tables();
        } else {
            // A rebuild drops the last key to a table before it goes.
            self.alter_tables();
            self.drop_tables(&drops);
        }
        self.create_tables();
        self.add_keys();
        self
    }

    /// Refuse what a definition cannot say in full: partitions, and a
    /// foreign key with a clause this build does not model. And the drop
    /// or the creation of a table the other side may have all the same.
    fn refuse_unwritable(&mut self) {
        if !self.diff.source_complete {
            self.refused
                .extend(self.drops.iter().map(|at| (*at, SyncRefusal::MayBeHidden)));
        }
        if !self.diff.target_complete {
            self.refused
                .extend(self.creates.iter().map(|at| (*at, SyncRefusal::MayExist)));
        }
        for &at in self.creates.iter().chain(&self.alters).chain(&self.drops) {
            if self.refused.contains_key(&at) {
                continue;
            }
            let table = &self.diff.tables[at];
            let new = table.status == TableDiffStatus::OnlyInSource;
            let partitioned = [&table.wanted, &table.current]
                .into_iter()
                .flatten()
                .filter_map(|table| table.partitioning.as_ref())
                .any(|partitioning| new || partitioning.spans_tables());
            if partitioned {
                self.refused.insert(at, SyncRefusal::Partitioned);
                continue;
            }
            let added = self.added_keys(at);
            let made_again = self
                .changes(at)
                .into_iter()
                .flat_map(|changes| &changes.dropped_foreign_keys)
                .filter(|dropped| added.iter().any(|key| key.name == dropped.name));
            if let Some(refusal) = added.iter().chain(made_again).find_map(unwritable) {
                self.refused.insert(at, refusal);
            }
        }
    }

    /// The foreign keys the source has and the target's table does not.
    fn added_keys(&self, at: usize) -> &'a [ForeignKeyInfo] {
        let table = &self.diff.tables[at];
        match (&table.changes, &table.wanted) {
            (Some(changes), _) => &changes.added_foreign_keys,
            (None, Some(wanted)) if table.status == TableDiffStatus::OnlyInSource => &wanted.foreign_keys,
            _ => &[],
        }
    }

    /// A foreign key the sync adds needs its table to be there, and as
    /// the source has it.
    fn refuse_dependents(&mut self) {
        for at in self.creates.iter().chain(&self.alters).copied() {
            let Some(table) = self.wanted_table(at) else {
                continue;
            };
            let needed = self.added_keys(at).iter().find_map(|key| self.missing(at, table, key));
            if let Some(parent) = needed {
                self.refused.insert(at, SyncRefusal::DependsOn(parent));
            }
        }
    }

    /// The table `key` points at, when it will not have what the key needs.
    fn missing(&self, at: usize, table: &TableDefinition, key: &ForeignKeyInfo) -> Option<TableRef> {
        let parent = referenced(table, key);
        let synced = self
            .wanted
            .get(&parent)
            .is_some_and(|known| *known == at || !self.left_out.contains_key(known));
        if synced {
            return None;
        }
        let (_, changes) = self.diff.behind.iter().find(|(behind, _)| *behind == parent)?;
        let lacks = changes.as_ref().is_none_or(|changes| brings(changes, &key.ref_columns));
        lacks.then_some(parent)
    }

    fn set_keys_apart(&mut self) {
        for &at in &self.alters {
            if let Some(changes) = &self.diff.tables[at].changes {
                self.released.insert(at, changes.dropped_foreign_keys.clone());
                self.added.insert(at, changes.added_foreign_keys.clone());
            }
        }
        for &at in &self.creates {
            if let Some(table) = self.wanted_table(at) {
                self.added.insert(at, table.foreign_keys.clone());
            }
        }
        // A key holds the type of its columns and the index it points at
        // in place, so one that stays is made again around the change.
        let diff = self.diff;
        for (at, table) in diff.tables.iter().enumerate() {
            let Some(current) = table.current.as_ref().filter(|_| !self.drops.contains(&at)) else {
                continue;
            };
            // A refused table keeps its keys, and a partitioned one shares
            // them with its partitions.
            let kept = self.left_out.contains_key(&at)
                || current
                    .partitioning
                    .as_ref()
                    .is_some_and(TablePartitioning::spans_tables);
            for key in &current.foreign_keys {
                if self.released.get(&at).is_some_and(|released| released.contains(key)) {
                    continue;
                }
                let own = self.changes(at).is_some_and(|changes| touches(changes, &key.columns));
                let parent = self.current.get(&referenced(current, key)).copied().filter(|parent| {
                    self.changes(*parent).is_some_and(|changes| {
                        touches(changes, &key.ref_columns)
                            || changes.primary_key.is_some()
                            || diff.tables[*parent]
                                .current
                                .as_ref()
                                .is_some_and(|table| loses_index(table, changes, &key.ref_columns))
                    })
                });
                let refusal = unwritable(key);
                match (parent, refusal) {
                    (Some(parent), refusal) if kept || refusal.is_some() => {
                        self.refused
                            .insert(parent, SyncRefusal::ReferencedBy(vec![key.name.clone()]));
                    }
                    (None, Some(refusal)) if own => {
                        self.refused.insert(at, refusal);
                    }
                    (parent, _) if own || parent.is_some() => {
                        self.released.entry(at).or_default().push(key.clone());
                        self.added.entry(at).or_default().push(key.clone());
                    }
                    _ => {}
                }
            }
        }
        self.refuse_held_indexes();
    }

    /// Refuse to drop an index a foreign key of a table outside the diff
    /// points at. The sync cannot make that key again.
    fn refuse_held_indexes(&mut self) {
        for &at in &self.alters {
            let (Some(current), Some(changes)) = (&self.diff.tables[at].current, self.changes(at)) else {
                continue;
            };
            let keys: Vec<String> = current
                .inbound_foreign_keys
                .iter()
                .filter(|key| !self.current.contains_key(&key.table))
                .filter(|key| loses_index(current, changes, &key.referenced_columns))
                .map(|key| key.name.clone())
                .collect();
            if !keys.is_empty() {
                self.refused.insert(at, SyncRefusal::ReferencedBy(keys));
            }
        }
    }

    /// The tables to drop, each before the ones it references. Keys that
    /// go round in a circle are dropped first.
    fn drop_order(&mut self) -> Vec<usize> {
        let position: HashMap<usize, usize> = self.drops.iter().enumerate().map(|(at, table)| (*table, at)).collect();
        // Every (table, the key, the table it references) among them.
        let mut keys: Vec<(usize, ForeignKeyInfo, usize)> = Vec::new();
        for (at, &table) in self.drops.iter().enumerate() {
            let Some(current) = &self.diff.tables[table].current else {
                continue;
            };
            for key in &current.foreign_keys {
                let parent = self.current.get(&referenced(current, key));
                if let Some(&parent) = parent
                    .and_then(|parent| position.get(parent))
                    .filter(|parent| **parent != at)
                {
                    keys.push((at, key.clone(), parent));
                }
            }
        }
        let children = |keys: &[(usize, ForeignKeyInfo, usize)]| {
            let mut children = vec![BTreeSet::new(); position.len()];
            for (child, _, parent) in keys {
                children[*parent].insert(*child);
            }
            children
                .into_iter()
                .map(|children| children.into_iter().collect())
                .collect::<Vec<Vec<usize>>>()
        };
        let (mut order, stuck) = stable_topological(&children(&keys));
        if !stuck.is_empty() {
            let (circular, kept): (Vec<_>, Vec<_>) = keys
                .into_iter()
                .partition(|(child, _, parent)| stuck.contains(child) && stuck.contains(parent));
            for (child, key, _) in circular {
                self.released.entry(self.drops[child]).or_default().push(key);
            }
            order = stable_topological(&children(&kept)).0;
        }
        order.into_iter().map(|at| self.drops[at]).collect()
    }

    /// Refuse to drop a table something else still points at: a table of
    /// another schema, one that could not be read, or one left out.
    fn refuse_referenced(&mut self, drops: &[usize]) {
        for &at in drops {
            let Some(dropped) = &self.diff.tables[at].current else {
                continue;
            };
            let mut keys: Vec<String> = Vec::new();
            for (child, table) in self.diff.tables.iter().enumerate() {
                let Some(current) = &table.current else {
                    continue;
                };
                let held = |key: &&ForeignKeyInfo| {
                    self.current.get(&referenced(current, key)) == Some(&at) && !self.drops_key(child, key)
                };
                keys.extend(current.foreign_keys.iter().filter(held).map(|key| key.name.clone()));
            }
            // The tables above speak for themselves.
            let elsewhere = dropped
                .inbound_foreign_keys
                .iter()
                .filter(|key| key.table != dropped.table && !self.current.contains_key(&key.table))
                .map(|key| key.name.clone());
            keys.extend(elsewhere);
            if !keys.is_empty() {
                self.refused.insert(at, SyncRefusal::ReferencedBy(keys));
            }
        }
    }

    /// Whether `key` of `child` is gone once the child is changed.
    fn drops_key(&self, child: usize, key: &ForeignKeyInfo) -> bool {
        self.drops.contains(&child)
            || self.released.get(&child).is_some_and(|keys| keys.contains(key))
            || self
                .changes(child)
                .is_some_and(|changes| changes.dropped_foreign_keys.contains(key))
    }

    fn release_keys(&mut self) {
        for (at, keys) in self.released.clone() {
            let Some(current) = self.diff.tables[at].current.as_ref().filter(|_| !keys.is_empty()) else {
                continue;
            };
            let changes = TableChanges {
                dropped_foreign_keys: keys,
                ..TableChanges::default()
            };
            self.alter(at, SyncAction::DropForeignKeys, current, &changes);
        }
    }

    fn drop_tables(&mut self, drops: &[usize]) {
        for &at in drops {
            let Some(current) = self.diff.tables[at].current.as_ref() else {
                continue;
            };
            match self.ddl.plan_drop_table(&current.table, DropTableOptions::default()) {
                Ok(plan) => {
                    let review = ChangeReview::drop_table(&current.table, &plan);
                    self.push(&current.table, SyncAction::Drop, plan, review);
                    self.record_keys(current, &current.foreign_keys, &[]);
                }
                Err(error) => {
                    self.refused.insert(at, error.into());
                }
            }
        }
    }

    fn alter_tables(&mut self) {
        for at in self.parents_first(&self.alters) {
            let table = &self.diff.tables[at];
            let (Some(current), Some(changes)) = (&table.current, &table.changes) else {
                continue;
            };
            if !self.keys_apart {
                self.alter(at, SyncAction::Alter, current, changes);
                continue;
            }
            let changes = TableChanges {
                dropped_foreign_keys: Vec::new(),
                added_foreign_keys: Vec::new(),
                ..changes.clone()
            };
            self.alter(at, SyncAction::Alter, current, &changes);
        }
    }

    fn create_tables(&mut self) {
        for at in self.parents_first(&self.creates) {
            let Some(wanted) = self.wanted_table(at) else {
                continue;
            };
            let plan = match self.keys_apart {
                true => self.ddl.plan_copy_table(&without_keys(wanted)),
                false => self.ddl.plan_copy_table(wanted),
            };
            match plan {
                Ok(plan) => {
                    let review = ChangeReview::create(&plan);
                    self.push(&wanted.table, SyncAction::Create, plan, review);
                }
                Err(error) => {
                    self.refused.insert(at, error.into());
                }
            }
        }
    }

    fn add_keys(&mut self) {
        for (at, keys) in std::mem::take(&mut self.added) {
            let table = &self.diff.tables[at];
            let Some(original) = table
                .wanted
                .as_ref()
                .or(table.current.as_ref())
                .filter(|_| !keys.is_empty())
            else {
                continue;
            };
            let changes = TableChanges {
                added_foreign_keys: keys,
                ..TableChanges::default()
            };
            self.alter(at, SyncAction::AddForeignKeys, &without_keys(original), &changes);
        }
    }

    fn alter(&mut self, at: usize, action: SyncAction, original: &TableDefinition, changes: &TableChanges) {
        if changes.is_empty() {
            return;
        }
        let plan = self.ddl.plan_copy_changes(&self.as_it_stands(original), changes);
        match plan {
            Ok(plan) => {
                let review = ChangeReview::review(changes, &plan);
                self.push(&original.table, action, plan, review);
                self.record_keys(original, &changes.dropped_foreign_keys, &changes.added_foreign_keys);
            }
            Err(error) => {
                self.refused.insert(at, error.into());
            }
        }
    }

    fn push(&mut self, table: &TableRef, action: SyncAction, plan: DdlPlan, review: ChangeReview) {
        self.steps.push(SyncStep {
            table: table.clone(),
            action,
            plan,
            review,
        });
    }

    /// The table as the steps so far leave its foreign keys, and the ones
    /// that point at it. The engine refuses a change they hold back, and
    /// a SQLite rebuild checks they are still the ones it was given.
    fn as_it_stands(&self, table: &TableDefinition) -> TableDefinition {
        let gone = |child: &TableRef, key: &str| self.gone.iter().any(|(table, name)| table == child && name == key);
        let mut table = table.clone();
        table.foreign_keys.retain(|key| !gone(&table.table, &key.name));
        table
            .inbound_foreign_keys
            .retain(|inbound| !gone(&inbound.table, &inbound.name));
        let come = self.come.iter().filter(|(parent, _)| *parent == table.table);
        table
            .inbound_foreign_keys
            .extend(come.map(|(_, inbound)| inbound.clone()));
        table
    }

    fn record_keys(&mut self, table: &TableDefinition, dropped: &[ForeignKeyInfo], added: &[ForeignKeyInfo]) {
        self.gone
            .extend(dropped.iter().map(|key| (table.table.clone(), key.name.clone())));
        self.come.extend(added.iter().map(|key| {
            let inbound = InboundForeignKey {
                name: key.name.clone(),
                table: table.table.clone(),
                columns: key.columns.clone(),
                referenced_columns: key.ref_columns.clone(),
                child_compares_alike: true,
            };
            (referenced(table, key), inbound)
        }));
    }

    /// `tables` with each one after the tables its keys point at, as the
    /// source has them.
    fn parents_first(&self, tables: &[usize]) -> Vec<usize> {
        let position: HashMap<usize, usize> = tables.iter().enumerate().map(|(at, table)| (*table, at)).collect();
        let parents: Vec<Vec<usize>> = tables
            .iter()
            .enumerate()
            .map(|(at, &table)| {
                let wanted = self.wanted_table(table);
                let parents: BTreeSet<usize> = wanted
                    .iter()
                    .flat_map(|wanted| wanted.foreign_keys.iter().map(|key| referenced(wanted, key)))
                    .filter_map(|parent| position.get(self.wanted.get(&parent)?).copied())
                    .filter(|parent| *parent != at)
                    .collect();
                parents.into_iter().collect()
            })
            .collect();
        stable_topological(&parents)
            .0
            .into_iter()
            .map(|at| tables[at])
            .collect()
    }

    fn changes(&self, at: usize) -> Option<&'a TableChanges> {
        self.diff.tables[at]
            .changes
            .as_ref()
            .filter(|_| !self.left_out.contains_key(&at))
    }

    fn wanted_table(&self, at: usize) -> Option<&'a TableDefinition> {
        self.diff.tables[at].wanted.as_ref()
    }
}

/// The table a key points at. One that names no schema stays in its own.
fn referenced(table: &TableDefinition, key: &ForeignKeyInfo) -> TableRef {
    let schema = key.ref_schema.clone().filter(|schema| !schema.is_empty());
    TableRef::new(schema.or_else(|| table.table.schema.clone()), key.ref_table.clone())
}

/// Whether the changes retype or drop one of `columns`.
fn touches(changes: &TableChanges, columns: &[String]) -> bool {
    let named = |name: &str| columns.iter().any(|column| column == name);
    changes.altered_columns.iter().any(|alteration| {
        (alteration.changed.column_type || alteration.changed.collation) && named(alteration.original.name())
    }) || changes.dropped_columns.iter().any(|column| named(column.name()))
}

/// Whether a foreign key to `columns` needs the changes made first.
fn brings(changes: &TableChanges, columns: &[String]) -> bool {
    touches(changes, columns)
        || changes.primary_key.is_some()
        || changes
            .added_columns
            .iter()
            .any(|column| columns.contains(&column.name))
        || changes.added_indexes.iter().any(|index| identifies(index, columns))
}

/// Whether a foreign key to `columns` can point at the index.
fn identifies(index: &IndexInfo, columns: &[String]) -> bool {
    let keys = index.key_columns();
    index.unique && keys.len() == columns.len() && columns.iter().all(|column| keys.contains(column))
}

/// Whether the changes drop the index a foreign key to `columns` of
/// `table` rests on. MySQL takes any index that starts with them, and is
/// content with another such index.
fn loses_index(table: &TableDefinition, changes: &TableChanges, columns: &[String]) -> bool {
    let leads = |index: &IndexInfo| {
        let keys = index.key_columns();
        keys.get(..columns.len())
            .is_some_and(|keys| columns.iter().all(|column| keys.contains(column)))
    };
    let kept = |index: &&IndexInfo| !changes.dropped_indexes.contains(index);
    changes
        .dropped_indexes
        .iter()
        .any(|index| identifies(index, columns) || (leads(index) && !table.indexes.iter().filter(kept).any(leads)))
}

fn unwritable(key: &ForeignKeyInfo) -> Option<SyncRefusal> {
    Some(SyncRefusal::ForeignKeyClause {
        key: key.name.clone(),
        clause: key.details.unmodeled.clone()?,
    })
}

fn without_keys(table: &TableDefinition) -> TableDefinition {
    TableDefinition {
        foreign_keys: Vec::new(),
        ..table.clone()
    }
}
