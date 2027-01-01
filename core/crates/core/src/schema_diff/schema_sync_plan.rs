use thiserror::Error;

use crate::ddl::ddl_plan;
use crate::ddl::{BuildDdlError, ChangeReview, DdlPlan};
use crate::meta::TableRef;
use crate::write_ledger::WriteAtomicity;

/// What one step does to its table. A table can take several steps: its
/// foreign keys are dropped before anything else and added after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncAction {
    DropForeignKeys,
    Drop,
    Alter,
    Create,
    AddForeignKeys,
}

/// One write of a sync, on one table.
#[derive(Debug, Clone, PartialEq)]
pub struct SyncStep {
    /// The table as it is named before the step runs.
    pub table: TableRef,
    pub action: SyncAction,
    pub plan: DdlPlan,
    pub review: ChangeReview,
}

/// Why a sync leaves a table as it is.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SyncRefusal {
    #[error(transparent)]
    Build(#[from] BuildDdlError),
    /// Foreign keys the sync does not drop still point at the table.
    #[error("the table is referenced by foreign keys {}", .0.join(", "))]
    ReferencedBy(Vec<String>),
    /// A foreign key of the table needs another one that is refused, left
    /// out or unreadable.
    #[error("the table needs {}, which the sync leaves as it is", .0.name)]
    DependsOn(TableRef),
    /// The table is new and partitioned, or it and its partitions are
    /// tables apart, where a change to one changes the others.
    #[error("the table is partitioned")]
    Partitioned,
    /// The sync would have to make a foreign key again and cannot write
    /// all it says.
    #[error("foreign key {key} has {clause}, which cannot be written again")]
    ForeignKeyClause { key: String, clause: String },
    /// The source's login may not see every table, so the table may be
    /// there and is not dropped.
    #[error("the source may have the table, where its login cannot see it")]
    MayBeHidden,
}

/// A table that differs and gets no step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedTable {
    pub table: TableRef,
    pub refusal: SyncRefusal,
}

/// The writes that make the target like the source, in the order they
/// have to run, and the tables they leave out.
///
/// Run each step as a write batch of its own. Its plan carries the
/// foreign key mode and the precondition, which text alone loses.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SchemaSyncPlan {
    pub steps: Vec<SyncStep>,
    pub refused: Vec<RefusedTable>,
}

impl SchemaSyncPlan {
    /// Whether the user has to agree first: when a table or a part of
    /// one is lost, or when a failure leaves part of the sync applied.
    /// Each step is a write of its own, so that takes only two of them,
    /// even on an engine that rolls a step back.
    pub fn requires_confirmation(&self, ddl_writes: WriteAtomicity) -> bool {
        self.steps.iter().filter(|step| !step.plan.is_empty()).count() > 1
            || self
                .steps
                .iter()
                .any(|step| step.review.requires_confirmation(ddl_writes))
    }

    /// The whole sync as one script, to read or to run elsewhere.
    ///
    /// Only SQLite suspends foreign keys or guards a drop, and only the
    /// app's own write does that. In a script the checks are turned off
    /// around the statements, and it ends by listing what broke.
    pub fn script(&self) -> String {
        let suspends = self
            .steps
            .iter()
            .any(|step| !step.plan.foreign_keys.is_enforced() || step.plan.precondition.is_some());
        let (before, after): (&[&str], &[&str]) = match suspends {
            true => (
                &["PRAGMA foreign_keys = OFF"],
                &["PRAGMA foreign_key_check", "PRAGMA foreign_keys = ON"],
            ),
            false => (&[], &[]),
        };
        let steps = self.steps.iter().flat_map(|step| step.plan.sql());
        ddl_plan::script(before.iter().copied().chain(steps).chain(after.iter().copied()))
    }
}
