use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use tablepro_core::WriteKind;
use tablepro_core::ddl::{
    BuildDdlError, CatalogBatchOp, DatabaseNoun, DdlPlan, DropDatabaseOptions, DropSchemaOptions, TruncateTableOptions,
    order_catalog_batch, plan_drop_database, plan_drop_schema,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::TableRef;

use crate::i18n::gettext_f;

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

    /// What it does, for the bar and the close prompt. `documents` is
    /// whether the session's tables are collections.
    pub fn title(&self, documents: bool) -> String {
        let table = self.table();
        let name = match &table.schema {
            Some(schema) => format!("{schema}.{}", table.name),
            None => table.name.clone(),
        };
        match self {
            Self::Truncate { .. } if documents => {
                gettext_f("Delete all documents in {collection}", &[("collection", &name)])
            }
            Self::Truncate { .. } => gettext_f("Truncate {table}", &[("table", &name)]),
            Self::Drop { .. } => gettext_f("Drop {table}", &[("table", &name)]),
        }
    }
}

/// A schema or a database waiting to be dropped. Each runs on its own:
/// PostgreSQL and SQL Server refuse a database's drop in a transaction,
/// and the window first closes a database it holds open (0034).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingContainerDrop {
    Schema {
        schema: String,
        options: DropSchemaOptions,
    },
    Database {
        database: String,
        noun: DatabaseNoun,
        options: DropDatabaseOptions,
    },
}

impl PendingContainerDrop {
    pub fn name(&self) -> &str {
        match self {
            Self::Schema { schema, .. } => schema,
            Self::Database { database, .. } => database,
        }
    }

    pub fn is_database(&self) -> bool {
        matches!(self, Self::Database { .. })
    }

    pub fn title(&self) -> String {
        let args = [("name", self.name())];
        match self {
            Self::Schema { .. } => gettext_f("Drop schema {name}", &args),
            Self::Database {
                noun: DatabaseNoun::Keyspace,
                ..
            } => gettext_f("Drop keyspace {name}", &args),
            Self::Database {
                noun: DatabaseNoun::Database,
                ..
            } => gettext_f("Drop database {name}", &args),
        }
    }

    pub(super) fn plan(&self, dialect: &dyn SqlDialect) -> Result<DdlPlan, BuildDdlError> {
        match self {
            Self::Schema { schema, options } => plan_drop_schema(dialect, schema, *options),
            Self::Database { database, options, .. } => plan_drop_database(dialect, database, options),
        }
    }

    pub(super) fn write_kind(&self) -> WriteKind {
        match self {
            Self::Schema { .. } => WriteKind::SchemaChanges,
            Self::Database { .. } => WriteKind::DatabaseChanges,
        }
    }

    fn is(&self, name: &str, database: bool) -> bool {
        self.name() == name && self.is_database() == database
    }
}

/// What Save runs next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingCatalogStep {
    /// Every table change, in one write.
    Tables(Vec<PendingCatalogOp>),
    Container(PendingContainerDrop),
}

/// Result of running waiting changes against the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingCatalogOutcome {
    Done,
    Failed,
    Unknown { landed: u32 },
}

/// The truncates and drops held until Save: at most one per table, and one
/// per schema or database.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingCatalogChanges {
    staged: Vec<PendingCatalogOp>,
    /// In the order they were chosen, which is the order they run in.
    containers: Vec<PendingContainerDrop>,
    saving: bool,
    unknown_landed: Option<u32>,
}

// Each method that changes something says whether it did, so the handle tells its listeners only then.
impl PendingCatalogChanges {
    pub fn stage_truncate(&mut self, table: TableRef, options: TruncateTableOptions) -> bool {
        self.stage(PendingCatalogOp::Truncate { table, options })
    }

    pub fn stage_drop(&mut self, table: TableRef) -> bool {
        self.stage(PendingCatalogOp::Drop { table })
    }

    pub fn stage_container(&mut self, container: PendingContainerDrop) -> bool {
        let waiting = self
            .containers
            .iter_mut()
            .find(|waiting| waiting.is(container.name(), container.is_database()));
        match waiting {
            Some(waiting) if *waiting == container => false,
            Some(waiting) => {
                *waiting = container;
                true
            }
            None => {
                self.containers.push(container);
                true
            }
        }
    }

    pub fn unstage(&mut self, table: &TableRef) -> Option<PendingCatalogOp> {
        let index = self.staged.iter().position(|op| op.table() == table)?;
        Some(self.staged.remove(index))
    }

    pub fn unstage_container(&mut self, name: &str, database: bool) -> Option<PendingContainerDrop> {
        let index = self
            .containers
            .iter()
            .position(|container| container.is(name, database))?;
        Some(self.containers.remove(index))
    }

    pub fn clear(&mut self) -> bool {
        let changed = !self.is_empty() || self.unknown_landed.is_some();
        self.staged.clear();
        self.containers.clear();
        self.unknown_landed = None;
        changed
    }

    pub fn pending_for(&self, table: &TableRef) -> Option<PendingCatalogKind> {
        self.staged
            .iter()
            .find(|op| op.table() == table)
            .map(PendingCatalogOp::kind)
    }

    pub fn container_waits(&self, name: &str, database: bool) -> bool {
        self.containers.iter().any(|container| container.is(name, database))
    }

    /// Staged operations in the order they were staged.
    pub fn ops(&self) -> Vec<PendingCatalogOp> {
        self.staged.clone()
    }

    pub fn containers(&self) -> &[PendingContainerDrop] {
        &self.containers
    }

    /// The tables first: a schema that is not dropped with what it holds
    /// has to be empty by then.
    pub fn next_step(&self) -> Option<PendingCatalogStep> {
        match self.staged.is_empty() {
            true => self.containers.first().cloned().map(PendingCatalogStep::Container),
            false => Some(PendingCatalogStep::Tables(self.staged.clone())),
        }
    }

    pub fn titles(&self, documents: bool) -> Vec<String> {
        let tables = self.staged.iter().map(|op| op.title(documents));
        tables
            .chain(self.containers.iter().map(PendingContainerDrop::title))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.staged.is_empty() && self.containers.is_empty()
    }

    pub fn len(&self) -> usize {
        self.staged.len() + self.containers.len()
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn set_saving(&mut self, saving: bool) -> bool {
        std::mem::replace(&mut self.saving, saving) != saving
    }

    pub fn unknown_landed(&self) -> Option<u32> {
        self.unknown_landed
    }

    pub fn set_unknown(&mut self, landed: Option<u32>) -> bool {
        std::mem::replace(&mut self.unknown_landed, landed) != landed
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

    /// The drop landed, so it waits no longer, nor does a change to a table
    /// that went with it. `holds_tables` is false for a database whose
    /// tables this session never lists.
    pub fn land_container(&mut self, landed: &PendingContainerDrop, holds_tables: bool) {
        let _ = self.unstage_container(landed.name(), landed.is_database());
        if holds_tables {
            let inside: Vec<TableRef> = self
                .staged
                .iter()
                .map(PendingCatalogOp::table)
                .filter(|table| table.schema.as_deref() == Some(landed.name()))
                .cloned()
                .collect();
            let _ = self.forget_tables(&inside);
        }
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
}

type Listener = Rc<dyn Fn()>;

/// Shared handle to what a workspace has waiting for Save.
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
        let changed = self.0.changes.borrow_mut().stage_truncate(table, options);
        self.notify_if(changed);
    }

    pub fn stage_drop(&self, table: TableRef) {
        let changed = self.0.changes.borrow_mut().stage_drop(table);
        self.notify_if(changed);
    }

    pub fn stage_container(&self, container: PendingContainerDrop) {
        let changed = self.0.changes.borrow_mut().stage_container(container);
        self.notify_if(changed);
    }

    pub fn unstage(&self, table: &TableRef) -> Option<PendingCatalogOp> {
        let removed = self.0.changes.borrow_mut().unstage(table);
        self.notify_if(removed.is_some());
        removed
    }

    pub fn unstage_container(&self, name: &str, database: bool) -> Option<PendingContainerDrop> {
        let removed = self.0.changes.borrow_mut().unstage_container(name, database);
        self.notify_if(removed.is_some());
        removed
    }

    pub fn clear(&self) {
        let changed = self.0.changes.borrow_mut().clear();
        self.notify_if(changed);
    }

    pub fn pending_for(&self, table: &TableRef) -> Option<PendingCatalogKind> {
        self.0.changes.borrow().pending_for(table)
    }

    pub fn container_waits(&self, name: &str, database: bool) -> bool {
        self.0.changes.borrow().container_waits(name, database)
    }

    /// What waits now, to compare with what waits later.
    pub fn snapshot(&self) -> PendingCatalogChanges {
        self.0.changes.borrow().clone()
    }

    pub fn next_step(&self) -> Option<PendingCatalogStep> {
        self.0.changes.borrow().next_step()
    }

    pub fn titles(&self, documents: bool) -> Vec<String> {
        self.0.changes.borrow().titles(documents)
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
        let changed = self.0.changes.borrow_mut().set_saving(saving);
        self.notify_if(changed);
    }

    pub fn unknown_landed(&self) -> Option<u32> {
        self.0.changes.borrow().unknown_landed()
    }

    pub fn set_unknown(&self, landed: Option<u32>) {
        let changed = self.0.changes.borrow_mut().set_unknown(landed);
        self.notify_if(changed);
    }

    pub fn forget_landed(&self, count: u32) -> Vec<PendingCatalogOp> {
        let forgotten = self.0.changes.borrow_mut().forget_landed(count);
        self.notify_if(!forgotten.is_empty());
        forgotten
    }

    pub fn land_container(&self, landed: &PendingContainerDrop, holds_tables: bool) {
        self.0.changes.borrow_mut().land_container(landed, holds_tables);
        self.notify();
    }

    /// Call `listener` whenever what waits, the saving state or the unknown state changes.
    pub fn on_change(&self, listener: impl Fn() + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(listener));
    }

    fn notify_if(&self, changed: bool) {
        if changed {
            self.notify();
        }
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
        let mut changes = PendingCatalogChanges::default();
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
        let mut changes = PendingCatalogChanges::default();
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
        let mut changes = PendingCatalogChanges::default();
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
        let mut changes = PendingCatalogChanges::default();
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
        let mut changes = PendingCatalogChanges::default();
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
        let mut changes = PendingCatalogChanges::default();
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

    fn schema(name: &str) -> PendingContainerDrop {
        PendingContainerDrop::Schema {
            schema: name.to_owned(),
            options: DropSchemaOptions::default(),
        }
    }

    fn database(name: &str) -> PendingContainerDrop {
        PendingContainerDrop::Database {
            database: name.to_owned(),
            noun: DatabaseNoun::Database,
            options: DropDatabaseOptions::default(),
        }
    }

    #[test]
    fn the_tables_run_first_and_then_each_schema_and_database_in_the_order_chosen() {
        let mut changes = PendingCatalogChanges::default();
        changes.stage_container(schema("sales"));
        changes.stage_drop(table("orders"));
        changes.stage_container(database("archive"));

        assert_eq!(
            changes.titles(false),
            ["Drop public.orders", "Drop schema sales", "Drop database archive"]
        );
        assert_eq!(changes.next_step(), Some(PendingCatalogStep::Tables(changes.ops())));
        let _ = changes.forget_landed(u32::MAX);
        assert_eq!(
            changes.next_step(),
            Some(PendingCatalogStep::Container(schema("sales")))
        );
        changes.land_container(&schema("sales"), true);
        assert_eq!(
            changes.next_step(),
            Some(PendingCatalogStep::Container(database("archive")))
        );
        changes.land_container(&database("archive"), false);
        assert_eq!(changes.next_step(), None);
    }

    #[test]
    fn a_schema_waits_once_and_apart_from_a_database_of_its_name() {
        let mut changes = PendingCatalogChanges::default();
        assert!(changes.stage_container(schema("sales")));
        assert!(!changes.stage_container(schema("sales")));
        assert!(changes.stage_container(PendingContainerDrop::Schema {
            schema: "sales".to_owned(),
            options: DropSchemaOptions { cascade: true },
        }));
        assert_eq!(changes.len(), 1);

        assert!(!changes.container_waits("sales", true));
        assert_eq!(changes.unstage_container("sales", true), None);
        assert!(changes.unstage_container("sales", false).is_some());
        assert!(changes.is_empty());
    }

    #[test]
    fn a_dropped_schema_takes_the_changes_inside_it_along() {
        let sales = || TableRef::new(Some("sales".to_owned()), "orders");
        let mut changes = PendingCatalogChanges::default();
        changes.stage_drop(sales());
        changes.stage_drop(table("users"));

        changes.land_container(&database("sales"), false);
        assert_eq!(changes.len(), 2, "another database's tables were taken for this one's");
        changes.land_container(&schema("sales"), true);

        assert_eq!(changes.pending_for(&sales()), None);
        assert_eq!(changes.pending_for(&table("users")), Some(PendingCatalogKind::Drop));
    }

    #[test]
    fn a_collection_is_emptied_by_deleting_its_documents() {
        let truncate = PendingCatalogOp::Truncate {
            table: table("orders"),
            options: TruncateTableOptions::default(),
        };

        assert_eq!(truncate.title(false), "Truncate public.orders");
        assert_eq!(truncate.title(true), "Delete all documents in public.orders");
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
