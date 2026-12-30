// The states, counts and codes a screen shows, with no word in them: each app words and lays them out (core ADR 0122).

mod change_summary;
mod pane_state;
mod run_outcome;
mod table_auto_refresh;
mod transfer_outcome;

pub use change_summary::{ChangeSummary, ObjectChanges};
pub use pane_state::{PaneRead, PaneState, Unavailable};
pub use run_outcome::{DurationDisplay, RunEndKind, RunOutcomeSummary};
pub use table_auto_refresh::{
    TableAutoRefreshDecision, TableAutoRefreshGate, TableAutoRefreshInterval, TableAutoRefreshPause,
};
pub use transfer_outcome::{TransferCounts, TransferItem, TransferItemState, TransferOutcome, TransferOverall};
