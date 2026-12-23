use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use tablepro_core::ddl::{CatalogBatchOp, TruncateTableOptions, order_catalog_batch};
use tablepro_core::meta::TableRef;

/// Kind of table change held until Save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PendingCatalogKind {
    Truncate,
    Drop,
}

/// A table truncate or drop waiting for Save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingCatalogOp {
    Truncate {
        table: TableRef,
        options: TruncateTableOptions,
    },
    Drop {
        table: TableRef,
    },
}

impl PendingCatalogOp {
    pub fn table(&self) -> &TableRef {
        match self {
            Self::Truncate { table, .. } | Self::Drop { table } => table,
        }
    }

    pub fn kind(&self) -> PendingCatalogKind {
        match self {
            Self::Truncate { .. } => PendingCatalogKind::Truncate,
            Self::Drop { .. } => PendingCatalogKind::Drop,
        }
    }

    /// Convert to a core batch operation. Drops leave cascade off to match
    /// Linux's single-table drop options.
    pub fn to_batch_op(&self) -> CatalogBatchOp {
        match self {
            Self::Truncate { table, options } => CatalogBatchOp::TruncateTable {
                table: table.clone(),
                options: options.clone(),
            },
            Self::Drop { table } => CatalogBatchOp::DropTable {
                table: table.clone(),
                cascade: false,
            },
        }
    }
}

/// Result of running staged catalog changes against the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingCatalogOutcome {
    Done,
    Failed,
    Unknown { landed: u32 },
}

/// Staged table truncates and drops held until Save, at most one per table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingCatalogChanges {
    staged: Vec<PendingCatalogOp>,
    saving: bool,
    unknown_landed: Option<u32>,
}

impl PendingCatalogChanges {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stage_truncate(&mut self, table: TableRef, options: TruncateTableOptions) {
        let _ = self.stage(PendingCatalogOp::Truncate { table, options });
    }

    pub fn stage_drop(&mut self, table: TableRef) {
        let _ = self.stage(PendingCatalogOp::Drop { table });
    }

    pub fn unstage(&mut self, table: &TableRef) -> Option<PendingCatalogOp> {
        let index = self.staged.iter().position(|op| op.table() == table)?;
        Some(self.staged.remove(index))
    }

    pub fn clear(&mut self) {
        let _ = self.clear_inner();
    }

    pub fn pending_for(&self, table: &TableRef) -> Option<PendingCatalogKind> {
        self.staged
            .iter()
            .find(|op| op.table() == table)
            .map(PendingCatalogOp::kind)
    }

    /// Staged operations in the order they were staged.
    pub fn ops(&self) -> Vec<PendingCatalogOp> {
        self.staged.clone()
    }

    pub fn is_empty(&self) -> bool {
        self.staged.is_empty()
    }

    pub fn len(&self) -> usize {
        self.staged.len()
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn set_saving(&mut self, saving: bool) {
        let _ = self.set_saving_inner(saving);
    }

    pub fn unknown_landed(&self) -> Option<u32> {
        self.unknown_landed
    }

    pub fn set_unknown(&mut self, landed: Option<u32>) {
        let _ = self.set_unknown_inner(landed);
    }

    /// Remove the first `count` operations in batch execution order
    /// (truncates before drops, keeping staged order within each rank).
    pub fn forget_landed(&mut self, count: u32) -> Vec<PendingCatalogOp> {
        let count = usize::try_from(count)
            .unwrap_or(self.staged.len())
            .min(self.staged.len());
        if count == 0 {
            return Vec::new();
        }
        let ranks: Vec<u8> = self.staged.iter().map(|op| op.to_batch_op().batch_rank()).collect();
        let Some((order, _)) = order_catalog_batch(ranks, |rank| Some(*rank)) else {
            return Vec::new();
        };
        let landed_indices: Vec<usize> = order
            .into_iter()
            .take(count)
            .filter_map(|index| usize::try_from(index).ok())
            .collect();
        let mut slots: Vec<Option<PendingCatalogOp>> = self.staged.drain(..).map(Some).collect();
        let forgotten = landed_indices
            .into_iter()
            .filter_map(|index| slots.get_mut(index).and_then(Option::take))
            .collect();
        self.staged = slots.into_iter().flatten().collect();
        forgotten
    }

    /// Remove staged operations targeting any table in `tables`, keeping
    /// the staged order of the rest.
    pub fn forget_tables(&mut self, tables: &[TableRef]) -> Vec<PendingCatalogOp> {
        if tables.is_empty() || self.staged.is_empty() {
            return Vec::new();
        }
        let table_set: HashSet<&TableRef> = tables.iter().collect();
        let mut forgotten = Vec::new();
        let mut kept = Vec::with_capacity(self.staged.len());
        for op in self.staged.drain(..) {
            if table_set.contains(op.table()) {
                forgotten.push(op);
            } else {
                kept.push(op);
            }
        }
        self.staged = kept;
        forgotten
    }

    fn stage(&mut self, op: PendingCatalogOp) -> bool {
        // A truncate replaces a drop on the same table, and a drop replaces a truncate, matching Windows and macOS.
        if let Some(existing) = self.staged.iter_mut().find(|staged| staged.table() == op.table()) {
            if *existing == op {
                return false;
            }
            *existing = op;
            return true;
        }
        self.staged.push(op);
        true
    }

    fn clear_inner(&mut self) -> bool {
        let changed = !self.staged.is_empty() || self.unknown_landed.is_some();
        self.staged.clear();
        self.unknown_landed = None;
        changed
    }

    fn set_saving_inner(&mut self, saving: bool) -> bool {
        if self.saving == saving {
            return false;
        }
        self.saving = saving;
        true
    }

    fn set_unknown_inner(&mut self, landed: Option<u32>) -> bool {
        if self.unknown_landed == landed {
            return false;
        }
        self.unknown_landed = landed;
        true
    }
}

type Listener = Rc<dyn Fn()>;

/// Shared handle to a workspace's staged table truncates and drops.
#[derive(Clone, Default)]
pub struct PendingCatalogHandle(Rc<Inner>);

#[derive(Default)]
struct Inner {
    changes: RefCell<PendingCatalogChanges>,
    listeners: RefCell<Vec<Listener>>,
}

impl PendingCatalogHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stage_truncate(&self, table: TableRef, options: TruncateTableOptions) {
        let changed = self
            .0
            .changes
            .borrow_mut()
            .stage(PendingCatalogOp::Truncate { table, options });
        if changed {
            self.notify();
        }
    }

    pub fn stage_drop(&self, table: TableRef) {
        let changed = self.0.changes.borrow_mut().stage(PendingCatalogOp::Drop { table });
        if changed {
            self.notify();
        }
    }

    pub fn unstage(&self, table: &TableRef) -> Option<PendingCatalogOp> {
        let removed = self.0.changes.borrow_mut().unstage(table);
        if removed.is_some() {
            self.notify();
        }
        removed
    }

    pub fn clear(&self) {
        let changed = self.0.changes.borrow_mut().clear_inner();
        if changed {
            self.notify();
        }
    }

    pub fn pending_for(&self, table: &TableRef) -> Option<PendingCatalogKind> {
        self.0.changes.borrow().pending_for(table)
    }

    pub fn ops(&self) -> Vec<PendingCatalogOp> {
        self.0.changes.borrow().ops()
    }

    pub fn is_empty(&self) -> bool {
        self.0.changes.borrow().is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.changes.borrow().len()
    }

    pub fn is_saving(&self) -> bool {
        self.0.changes.borrow().is_saving()
    }

    pub fn set_saving(&self, saving: bool) {
        let changed = self.0.changes.borrow_mut().set_saving_inner(saving);
        if changed {
            self.notify();
        }
    }

    pub fn unknown_landed(&self) -> Option<u32> {
        self.0.changes.borrow().unknown_landed()
    }

    pub fn set_unknown(&self, landed: Option<u32>) {
        let changed = self.0.changes.borrow_mut().set_unknown_inner(landed);
        if changed {
            self.notify();
        }
    }

    pub fn forget_landed(&self, count: u32) -> Vec<PendingCatalogOp> {
        let forgotten = self.0.changes.borrow_mut().forget_landed(count);
        if !forgotten.is_empty() {
            self.notify();
        }
        forgotten
    }

    pub fn forget_tables(&self, tables: &[TableRef]) -> Vec<PendingCatalogOp> {
        let forgotten = self.0.changes.borrow_mut().forget_tables(tables);
        if !forgotten.is_empty() {
            self.notify();
        }
        forgotten
    }

    /// Call `listener` whenever staged ops, saving state, or unknown state changes.
    pub fn on_change(&self, listener: impl Fn() + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(listener));
    }

    fn notify(&self) {
        // Clone before invoking so listeners may inspect the handle or register more listeners.
        let listeners: Vec<Listener> = self.0.listeners.borrow().clone();
        for listener in listeners {
            listener();
        }
    }
}

impl std::fmt::Debug for PendingCatalogHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingCatalogHandle")
            .field("len", &self.len())
            .field("saving", &self.is_saving())
            .field("unknown_landed", &self.unknown_landed())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn table(name: &str) -> TableRef {
        TableRef::new(Some("public".to_owned()), name)
    }

    fn truncate_opts(cascade: bool, restart_identity: bool) -> TruncateTableOptions {
        TruncateTableOptions {
            cascade,
            restart_identity,
            cluster: None,
        }
    }

    #[test]
    fn stage_keeps_one_op_per_table_in_staged_order() {
        let mut changes = PendingCatalogChanges::new();
        changes.stage_truncate(table("orders"), truncate_opts(false, true));
        changes.stage_drop(table("audit"));

        assert_eq!(changes.len(), 2);
        assert!(!changes.is_empty());
        assert_eq!(
            changes.pending_for(&table("orders")),
            Some(PendingCatalogKind::Truncate)
        );
        assert_eq!(changes.pending_for(&table("audit")), Some(PendingCatalogKind::Drop));
        assert_eq!(changes.pending_for(&table("missing")), None);
        assert_eq!(
            changes.ops(),
            vec![
                PendingCatalogOp::Truncate {
                    table: table("orders"),
                    options: truncate_opts(false, true),
                },
                PendingCatalogOp::Drop { table: table("audit") },
            ]
        );
    }

    #[test]
    fn stage_drop_replaces_truncate_and_stage_truncate_replaces_drop_in_place() {
        let mut changes = PendingCatalogChanges::new();
        changes.stage_truncate(table("orders"), truncate_opts(false, false));
        changes.stage_drop(table("events"));

        changes.stage_drop(table("orders"));
        assert_eq!(changes.len(), 2);
        assert_eq!(changes.ops()[0], PendingCatalogOp::Drop { table: table("orders") });

        let updated = truncate_opts(true, true);
        changes.stage_truncate(table("events"), updated.clone());
        assert_eq!(changes.len(), 2);
        assert_eq!(
            changes.ops()[1],
            PendingCatalogOp::Truncate {
                table: table("events"),
                options: updated,
            }
        );
    }

    #[test]
    fn unstage_removes_only_target_table() {
        let mut changes = PendingCatalogChanges::new();
        changes.stage_truncate(table("a"), TruncateTableOptions::default());
        changes.stage_drop(table("b"));

        assert_eq!(
            changes.unstage(&table("a")),
            Some(PendingCatalogOp::Truncate {
                table: table("a"),
                options: TruncateTableOptions::default(),
            })
        );
        assert_eq!(changes.unstage(&table("a")), None);
        assert_eq!(changes.ops(), vec![PendingCatalogOp::Drop { table: table("b") }]);
    }

    #[test]
    fn clear_drops_staged_ops_and_unknown_landed() {
        let mut changes = PendingCatalogChanges::new();
        changes.stage_drop(table("a"));
        changes.set_saving(true);
        changes.set_unknown(Some(1));

        changes.clear();

        assert!(changes.is_empty());
        assert_eq!(changes.unknown_landed(), None);
        assert!(changes.is_saving());
    }

    #[test]
    fn forget_landed_uses_batch_execution_order() {
        let mut changes = PendingCatalogChanges::new();
        changes.stage_drop(table("drop_first"));
        changes.stage_truncate(table("trunc_first"), TruncateTableOptions::default());
        changes.stage_drop(table("drop_second"));
        changes.stage_truncate(table("trunc_second"), TruncateTableOptions::default());

        let forgotten = changes.forget_landed(2);

        assert_eq!(
            forgotten.iter().map(|op| op.table().name.as_str()).collect::<Vec<_>>(),
            ["trunc_first", "trunc_second"]
        );
        assert_eq!(
            changes
                .ops()
                .iter()
                .map(|op| op.table().name.as_str())
                .collect::<Vec<_>>(),
            ["drop_first", "drop_second"]
        );

        assert!(changes.forget_landed(0).is_empty());
        assert_eq!(changes.forget_landed(9).len(), 2);
        assert!(changes.is_empty());
    }

    #[test]
    fn forget_tables_removes_matching_tables_in_order() {
        let mut changes = PendingCatalogChanges::new();
        changes.stage_drop(table("a"));
        changes.stage_truncate(table("b"), TruncateTableOptions::default());
        changes.stage_drop(table("c"));

        let forgotten = changes.forget_tables(&[table("c"), table("a"), table("missing")]);

        assert_eq!(
            forgotten.iter().map(|op| op.table().name.as_str()).collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert_eq!(
            changes.ops(),
            vec![PendingCatalogOp::Truncate {
                table: table("b"),
                options: TruncateTableOptions::default(),
            }]
        );
    }

    #[test]
    fn to_batch_op_preserves_truncate_options_and_disables_drop_cascade() {
        let opts = TruncateTableOptions {
            cascade: true,
            restart_identity: true,
            cluster: Some("main".to_owned()),
        };
        let truncate = PendingCatalogOp::Truncate {
            table: table("orders"),
            options: opts.clone(),
        };
        assert_eq!(
            truncate.to_batch_op(),
            CatalogBatchOp::TruncateTable {
                table: table("orders"),
                options: opts,
            }
        );

        let drop = PendingCatalogOp::Drop { table: table("old") };
        assert_eq!(
            drop.to_batch_op(),
            CatalogBatchOp::DropTable {
                table: table("old"),
                cascade: false,
            }
        );
    }

    #[test]
    fn handle_shares_state_and_notifies_only_on_actual_changes() {
        let handle = PendingCatalogHandle::new();
        let clone = handle.clone();
        let notifications = Rc::new(Cell::new(0));
        let seen = notifications.clone();
        let observer = handle.clone();
        handle.on_change(move || {
            let _ = observer.len();
            seen.set(seen.get() + 1);
        });

        handle.stage_truncate(table("a"), TruncateTableOptions::default());
        handle.stage_truncate(table("a"), TruncateTableOptions::default());
        clone.stage_drop(table("a"));
        clone.set_saving(true);
        clone.set_saving(true);
        clone.set_unknown(Some(0));
        clone.set_unknown(Some(0));
        clone.clear();
        clone.clear();

        assert_eq!(notifications.get(), 5);
        assert!(handle.is_empty());
        assert_eq!(handle.unknown_landed(), None);
        assert!(handle.is_saving());
    }
}
