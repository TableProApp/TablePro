use std::collections::{HashMap, HashSet};

use super::compare::{compare, left_out};
use super::pair::pair;
use super::restate::{Restatement, TableKey, TargetNames};
use super::{SchemaDiffNote, SchemaDiffOptions, SchemaSide};
use crate::ddl::{ColumnDefinition, DdlDialect, TableChanges, TableDefinition};
use crate::meta::TableRef;

/// How one table compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableDiffStatus {
    OnlyInSource,
    OnlyInTarget,
    /// The two differ. `changes` holds what a sync makes alike and
    /// `notes` what it leaves, and either can be empty.
    Differs,
    Identical,
    /// Nothing is known of the table, so nothing is done to it.
    Unreadable(UnreadableSide),
    /// A table on one side, and on the other something else by that name,
    /// such as a view. Nothing is done to either.
    OtherKind {
        in_source: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnreadableSide {
    Source,
    Target,
    Both,
}

/// One table of the two schemas.
#[derive(Debug, Clone, PartialEq)]
pub struct TableDiff {
    /// The table on each side, `None` on the side without it.
    pub source: Option<TableRef>,
    pub target: Option<TableRef>,
    pub status: TableDiffStatus,
    /// What makes the target's table like the source's.
    pub changes: Option<TableChanges>,
    pub notes: Vec<SchemaDiffNote>,
    /// The source's table as the target would name and place it, and the
    /// target's as it is. Set where the side was read.
    pub(super) wanted: Option<TableDefinition>,
    pub(super) current: Option<TableDefinition>,
}

impl TableDiff {
    /// The table as the target names it, or would.
    pub fn table(&self) -> Option<&TableRef> {
        let wanted = self.wanted.as_ref().map(|definition| &definition.table);
        self.target.as_ref().or(wanted).or(self.source.as_ref())
    }

    /// Whether a sync has something to do for the table.
    pub fn has_changes(&self) -> bool {
        matches!(
            self.status,
            TableDiffStatus::OnlyInSource | TableDiffStatus::OnlyInTarget
        ) || self.changes.is_some()
    }
}

/// Every table of two schemas, in name order. Leave a table out of
/// `tables` and `plan_schema_sync` leaves it alone.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SchemaDiff {
    pub tables: Vec<TableDiff>,
    /// The source's tables the target lacks or has otherwise, as the
    /// target names them, with what each one lacks: `None` for all of it.
    /// A foreign key may need one that was left out of `tables`, or that
    /// could not be read.
    pub(super) behind: Vec<(TableRef, Option<TableChanges>)>,
    /// Whether a table only the target has is known to be missing from
    /// the source, rather than hidden from its login.
    pub(super) source_complete: bool,
    /// The same for a table only the source has.
    pub(super) target_complete: bool,
}

impl SchemaDiff {
    pub fn has_changes(&self) -> bool {
        self.tables.iter().any(TableDiff::has_changes)
    }

    pub fn with_status(&self, status: TableDiffStatus) -> impl Iterator<Item = &TableDiff> {
        self.tables.iter().filter(move |table| table.status == status)
    }
}

/// What it takes to make `target` like `source`. `ddl` is the engine
/// both sides run on: a definition's text means nothing to another one.
pub fn diff_schemas(
    source: SchemaSide<'_>,
    target: SchemaSide<'_>,
    options: &SchemaDiffOptions,
    ddl: &dyn DdlDialect,
) -> SchemaDiff {
    let (source_schema, target_schema) = (source.listed_schema(), target.listed_schema());
    let from = entries(&source, source_schema);
    let to = entries(&target, target_schema);
    let fold = |key: &TableKey| key.folded();
    let fold = options
        .ignore_identifier_case
        .then_some(&fold as &dyn Fn(&TableKey) -> TableKey);
    let keys = |entries: &[Entry<'_>]| entries.iter().map(|entry| entry.key.clone()).collect::<Vec<_>>();
    let pairs = pair(&keys(&from), &keys(&to), fold);

    let restatement = Restatement {
        ddl,
        source_schema,
        target_schema,
        names: from
            .iter()
            .zip(&pairs)
            .filter_map(|(entry, pair)| {
                let target = &to[(*pair)?];
                Some((entry.key.clone(), target_names(entry, target, options)))
            })
            .collect(),
        folded: match options.ignore_identifier_case {
            true => from
                .iter()
                .map(|entry| (entry.key.folded(), entry.key.clone()))
                .collect(),
            false => HashMap::new(),
        },
    };

    let other_kinds = |side: &SchemaSide<'_>, listed: Option<&str>| -> HashSet<TableKey> {
        let keys = side.other_kinds.iter().map(|object| TableKey::of(object, listed));
        keys.map(|key| fold.map_or_else(|| key.clone(), |fold| fold(&key)))
            .collect()
    };
    let (source_others, target_others) = (other_kinds(&source, source_schema), other_kinds(&target, target_schema));
    let taken = |others: &HashSet<TableKey>, key: &TableKey| {
        others.contains(&fold.map_or_else(|| key.clone(), |fold| fold(key)))
    };

    let mut tables: Vec<(TableKey, TableDiff)> = Vec::with_capacity(from.len().max(to.len()));
    let mut behind = Vec::new();
    for (entry, pair) in from.iter().zip(&pairs) {
        let target = pair.map(|at| &to[at]);
        let key = target.map_or(&entry.key, |target| &target.key).clone();
        let mut diff = table_diff(entry, target, options, &restatement);
        if target.is_none() && taken(&target_others, &entry.key) {
            diff.status = TableDiffStatus::OtherKind { in_source: false };
            diff.wanted = None;
            diff.notes.clear();
        }
        if target.is_none() || diff.changes.is_some() {
            behind.push((restatement.target_names(entry.table).table, diff.changes.clone()));
        }
        tables.push((key, diff));
    }
    for (at, entry) in to.iter().enumerate() {
        if !pairs.contains(&Some(at)) {
            let mut diff = only_in_target(entry);
            if diff.status == TableDiffStatus::OnlyInTarget && taken(&source_others, &entry.key) {
                diff.status = TableDiffStatus::OtherKind { in_source: true };
            }
            tables.push((entry.key.clone(), diff));
        }
    }
    tables.sort_by(|(left, _), (right, _)| left.cmp(right));
    SchemaDiff {
        tables: tables.into_iter().map(|(_, table)| table).collect(),
        behind,
        source_complete: source.complete,
        target_complete: target.complete,
    }
}

struct Entry<'a> {
    key: TableKey,
    table: &'a TableRef,
    /// `None` for a table that could not be read.
    definition: Option<&'a TableDefinition>,
}

/// The tables of one side. One listed both as read and as unreadable is
/// the latter.
fn entries<'a>(side: &SchemaSide<'a>, listed: Option<&str>) -> Vec<Entry<'a>> {
    let mut entries: Vec<Entry<'a>> = Vec::with_capacity(side.tables.len() + side.unreadable.len());
    let mut seen = HashSet::new();
    let unreadable = side.unreadable.iter().map(|table| (table, None));
    let read = side.tables.iter().map(|table| (&table.table, Some(table)));
    for (table, definition) in unreadable.chain(read) {
        let key = TableKey::of(table, listed);
        if seen.insert(key.clone()) {
            entries.push(Entry { key, table, definition });
        }
    }
    entries
}

fn target_names(source: &Entry<'_>, target: &Entry<'_>, options: &SchemaDiffOptions) -> TargetNames {
    let names = |entry: &Entry<'_>| -> Vec<String> {
        entry
            .definition
            .iter()
            .flat_map(|definition| &definition.columns)
            .map(|column: &ColumnDefinition| column.name().to_owned())
            .collect()
    };
    let (from, to) = (names(source), names(target));
    let fold = |name: &String| name.to_lowercase();
    let fold = options
        .ignore_identifier_case
        .then_some(&fold as &dyn Fn(&String) -> String);
    let columns = from
        .iter()
        .zip(pair(&from, &to, fold))
        .filter_map(|(name, at)| {
            let target = &to[at?];
            (name != target).then(|| (name.clone(), target.clone()))
        })
        .collect();
    TargetNames {
        table: target.table.clone(),
        columns,
    }
}

fn table_diff(
    source: &Entry<'_>,
    target: Option<&Entry<'_>>,
    options: &SchemaDiffOptions,
    restatement: &Restatement<'_>,
) -> TableDiff {
    let mut diff = TableDiff {
        source: Some(source.table.clone()),
        target: target.map(|target| target.table.clone()),
        status: TableDiffStatus::Identical,
        changes: None,
        notes: Vec::new(),
        wanted: None,
        current: target.and_then(|target| target.definition).cloned(),
    };
    let Some(definition) = source.definition else {
        let both = target.is_some_and(|target| target.definition.is_none());
        diff.status = TableDiffStatus::Unreadable(if both {
            UnreadableSide::Both
        } else {
            UnreadableSide::Source
        });
        return diff;
    };
    let (mut wanted, notes) = restatement.table(definition);
    diff.notes = notes;
    match (target, &diff.current) {
        (None, _) => {
            if let Some(table_options) = wanted.options.as_mut().filter(|_| options.ignore_auto_increment_seed) {
                table_options.next_auto_increment = None;
            }
            diff.notes.extend(left_out(&wanted, options, restatement.ddl));
            diff.status = TableDiffStatus::OnlyInSource;
        }
        (Some(_), None) => diff.status = TableDiffStatus::Unreadable(UnreadableSide::Target),
        (Some(_), Some(current)) => {
            let unread: Vec<String> = diff
                .notes
                .iter()
                .filter_map(|note| match note {
                    SchemaDiffNote::IndexUnreadable(name) => Some(name.clone()),
                    _ => None,
                })
                .collect();
            let (changes, notes) = compare(&wanted, current, &unread, options, restatement.ddl);
            diff.notes.extend(notes);
            diff.changes = (!changes.is_empty()).then_some(changes);
            if diff.changes.is_some() || !diff.notes.is_empty() {
                diff.status = TableDiffStatus::Differs;
            }
        }
    }
    diff.wanted = Some(wanted);
    diff
}

fn only_in_target(entry: &Entry<'_>) -> TableDiff {
    TableDiff {
        source: None,
        target: Some(entry.table.clone()),
        status: match entry.definition {
            Some(_) => TableDiffStatus::OnlyInTarget,
            None => TableDiffStatus::Unreadable(UnreadableSide::Target),
        },
        changes: None,
        notes: Vec::new(),
        wanted: None,
        current: entry.definition.cloned(),
    }
}
