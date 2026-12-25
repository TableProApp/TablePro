use crate::services::change_origins::ChangeOrigins;
use crate::services::change_tracker::StatementSource;

/// What changes where the tab's save stands: Save, Discard, Stop Saving
/// and how the window's save of the tab went.
#[derive(Debug)]
pub(crate) enum SaveInput {
    CommitSave,
    /// Save, then read the columns and the rows again, as a refresh does.
    SaveAndRefresh,
    /// The window started saving the tab's changes.
    SaveStarted,
    StopSaving,
    /// Discard clicked: ask before the changes go.
    ConfirmDiscard,
    DiscardAll,
    DiscardAndRefresh,
    /// The save landed, adding and removing these rows. Edits made
    /// while it ran stay pending.
    SaveCommitted(ChangeOrigins),
    /// The pending changes stay, so the user can fix the cause and
    /// save again.
    SaveFailed(String),
    /// The save may have landed. The changes stay, and the tracker
    /// refuses to save them again until the table is read again.
    SaveOutcomeUnknown(String),
    /// The row behind the statement the save failed on, which keeps its
    /// mark until it is changed or saved again.
    MarkErrorRow(StatementSource),
}
