use tablepro_core::WriteKind;
use uuid::Uuid;

use super::{CatalogRun, PendingCatalogOp, PendingCatalogOutcome, PendingContainerDrop, SaveSettled};

/// What the workspace did that its tabs have to show.
#[derive(Debug)]
pub enum WorkspaceEvent {
    SaveStarted {
        tab: Uuid,
        kind: WriteKind,
    },
    SaveSettled {
        settled: Box<SaveSettled>,
        /// A close prompt covering the tab was deciding as the save
        /// settled, and says itself how it went.
        in_prompt: bool,
    },
    /// The tabs' pending changes were dropped. `reload` asks each to read
    /// its table again, for a save whose outcome nobody knew.
    Discarded {
        tabs: Vec<Uuid>,
        reload: bool,
    },
    /// Save ran the table truncates and drops that waited, in one write.
    CatalogSaveSettled {
        landed: Vec<PendingCatalogOp>,
        outcome: PendingCatalogOutcome,
        error: Option<String>,
        /// As in `SaveSettled`.
        in_prompt: bool,
    },
    /// Save reached a database's drop. The window lets go of the database
    /// first (0034), then `WorkspaceHandle::run_container_drop` runs it.
    DropDatabaseNext {
        container: PendingContainerDrop,
        run: Box<CatalogRun>,
    },
    /// Save ran a schema's or a database's drop.
    ContainerDropSettled {
        container: PendingContainerDrop,
        outcome: PendingCatalogOutcome,
        error: Option<String>,
        /// As in `SaveSettled`.
        in_prompt: bool,
    },
}
