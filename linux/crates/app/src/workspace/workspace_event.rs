use tablepro_core::WriteKind;
use uuid::Uuid;

use super::{PendingCatalogOp, PendingCatalogOutcome, SaveSettled};

/// What the workspace did that its tabs have to show.
#[derive(Debug, Clone)]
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
    /// A batch of staged table truncates and drops finished running.
    CatalogSaveSettled {
        landed: Vec<PendingCatalogOp>,
        outcome: PendingCatalogOutcome,
        error: Option<String>,
    },
}
