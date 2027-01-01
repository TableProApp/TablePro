use thiserror::Error;

use crate::ddl::ddl_plan;
use crate::ddl::{BuildDdlError, ChangeReview, DdlDialect, DdlPlan, sync_statements};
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
    /// Whether the step drops a table that another one points at.
    pub drops_a_parent: bool,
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
    /// one is lost, or when a statement that fails leaves the ones
    /// before it applied.
    pub fn requires_confirmation(&self, ddl_writes: WriteAtomicity) -> bool {
        let statements: usize = self.steps.iter().map(|step| step.plan.len()).sum();
        (ddl_writes == WriteAtomicity::StatementByStatement && statements > 1)
            || self
                .steps
                .iter()
                .any(|step| step.action == SyncAction::Drop || step.review.requires_confirmation(ddl_writes))
    }

    /// The whole sync as one script, to read or to run elsewhere.
    ///
    /// Only SQLite's plans suspend foreign keys or guard a drop, and the
    /// script does both by itself.
    pub fn script(&self, ddl: &dyn DdlDialect) -> String {
        ddl_plan::script(
            sync_statements(&self.steps, ddl.script_guard())
                .iter()
                .map(String::as_str),
        )
    }
}
