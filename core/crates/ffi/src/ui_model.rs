use std::time::Duration;

use tablepro_core::ui_model::{
    ChangeSummary, DurationDisplay, PaneRead, PaneState, RunEndKind, RunOutcomeSummary, TransferItem,
    TransferItemState, TransferOutcome, TransferOverall, Unavailable,
};

use tablepro_core::{SafeModeLevel, SafeModeTile};

use crate::error::ErrorInfo;
use crate::library::SafeModeTag;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PaneUnavailableTag {
    NotConnected,
    Unsupported,
    NothingSelected,
}

impl From<PaneUnavailableTag> for Unavailable {
    fn from(tag: PaneUnavailableTag) -> Self {
        match tag {
            PaneUnavailableTag::NotConnected => Self::NotConnected,
            PaneUnavailableTag::Unsupported => Self::Unsupported,
            PaneUnavailableTag::NothingSelected => Self::NothingSelected,
        }
    }
}

impl From<Unavailable> for PaneUnavailableTag {
    fn from(reason: Unavailable) -> Self {
        match reason {
            Unavailable::NotConnected => Self::NotConnected,
            Unavailable::Unsupported => Self::Unsupported,
            Unavailable::NothingSelected => Self::NothingSelected,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaneReadArg {
    pub unavailable: Option<PaneUnavailableTag>,
    pub has_loaded: bool,
    // No rows on hand, from this read or an earlier one.
    pub is_empty: bool,
    pub filtered: bool,
    pub failure: Option<ErrorInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PaneStateInfo {
    Loading,
    Empty,
    FilteredEmpty,
    Failed { failure: ErrorInfo },
    Unavailable { reason: PaneUnavailableTag },
    Loaded { stale_failure: Option<ErrorInfo> },
}

impl From<PaneState<ErrorInfo>> for PaneStateInfo {
    fn from(state: PaneState<ErrorInfo>) -> Self {
        match state {
            PaneState::Loading => Self::Loading,
            PaneState::Empty => Self::Empty,
            PaneState::FilteredEmpty => Self::FilteredEmpty,
            PaneState::Failed(failure) => Self::Failed { failure },
            PaneState::Unavailable(reason) => Self::Unavailable { reason: reason.into() },
            PaneState::Loaded { stale_failure } => Self::Loaded { stale_failure },
        }
    }
}

// A pane with a failure offers to read again after the failure's own recovery steps.
#[uniffi::export]
pub fn resolve_pane_state(read: PaneReadArg) -> PaneStateInfo {
    PaneState::resolve(PaneRead {
        unavailable: read.unavailable.map(Unavailable::from),
        has_loaded: read.has_loaded,
        is_empty: read.is_empty,
        filtered: read.filtered,
        failure: read.failure,
    })
    .into()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct ChangeSummaryInfo {
    pub inserted: u64,
    pub updated: u64,
    pub deleted: u64,
}

impl From<ChangeSummary> for ChangeSummaryInfo {
    fn from(summary: ChangeSummary) -> Self {
        Self {
            inserted: summary.inserted,
            updated: summary.updated,
            deleted: summary.deleted,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DurationDisplayInfo {
    UnderOneMillisecond,
    Milliseconds { milliseconds: u64 },
    // Not `Seconds`: C# nests each case as a type, and MinutesAndSeconds' `seconds` would clash with it.
    SecondsAndHundredths { hundredths: u64 },
    MinutesAndSeconds { minutes: u64, seconds: u64 },
}

impl From<DurationDisplay> for DurationDisplayInfo {
    fn from(display: DurationDisplay) -> Self {
        match display {
            DurationDisplay::UnderOneMillisecond => Self::UnderOneMillisecond,
            DurationDisplay::Milliseconds(milliseconds) => Self::Milliseconds { milliseconds },
            DurationDisplay::Seconds { hundredths } => Self::SecondsAndHundredths { hundredths },
            DurationDisplay::MinutesAndSeconds { minutes, seconds } => Self::MinutesAndSeconds { minutes, seconds },
        }
    }
}

#[uniffi::export]
pub fn duration_display(micros: u64) -> DurationDisplayInfo {
    DurationDisplay::of(Duration::from_micros(micros)).into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RunEndTag {
    Completed,
    Failed,
    Cancelled,
    TimedOut,
}

impl From<RunEndKind> for RunEndTag {
    fn from(end: RunEndKind) -> Self {
        match end {
            RunEndKind::Completed => Self::Completed,
            RunEndKind::Failed => Self::Failed,
            RunEndKind::Cancelled => Self::Cancelled,
            RunEndKind::TimedOut => Self::TimedOut,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct RunOutcomeSummaryInfo {
    pub result_sets: u64,
    pub rows: u64,
    pub rows_affected: Option<u64>,
    pub elapsed_ms: Option<u64>,
    pub duration: Option<DurationDisplayInfo>,
    // None while the run goes on.
    pub end: Option<RunEndTag>,
}

impl From<RunOutcomeSummary> for RunOutcomeSummaryInfo {
    fn from(summary: RunOutcomeSummary) -> Self {
        Self {
            result_sets: summary.result_sets,
            rows: summary.rows,
            rows_affected: summary.rows_affected,
            elapsed_ms: summary
                .elapsed
                .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)),
            duration: summary.duration().map(DurationDisplayInfo::from),
            end: summary.end.map(RunEndTag::from),
        }
    }
}

// The app keeps each failure's error; the outcome needs only that the item failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransferItemStateArg {
    Waiting,
    Running { done: u64, total: Option<u64> },
    Succeeded { bytes: Option<u64> },
    Failed,
    Skipped,
    Cancelled,
}

impl From<TransferItemStateArg> for TransferItemState<()> {
    fn from(state: TransferItemStateArg) -> Self {
        match state {
            TransferItemStateArg::Waiting => Self::Waiting,
            TransferItemStateArg::Running { done, total } => Self::Running { done, total },
            TransferItemStateArg::Succeeded { bytes } => Self::Succeeded { bytes },
            TransferItemStateArg::Failed => Self::Failed(()),
            TransferItemStateArg::Skipped => Self::Skipped,
            TransferItemStateArg::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransferOverallTag {
    Waiting,
    Running,
    Succeeded,
    PartlySucceeded,
    Failed,
    Cancelled,
}

impl From<TransferOverall> for TransferOverallTag {
    fn from(overall: TransferOverall) -> Self {
        match overall {
            TransferOverall::Waiting => Self::Waiting,
            TransferOverall::Running => Self::Running,
            TransferOverall::Succeeded => Self::Succeeded,
            TransferOverall::PartlySucceeded => Self::PartlySucceeded,
            TransferOverall::Failed => Self::Failed,
            TransferOverall::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TransferOutcomeInfo {
    pub overall: TransferOverallTag,
    pub waiting: u64,
    pub running: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub skipped: u64,
    pub cancelled: u64,
    // Both set only where every open item knows its total.
    pub progress_done: Option<u64>,
    pub progress_total: Option<u64>,
}

#[uniffi::export]
pub fn transfer_outcome(items: Vec<TransferItemStateArg>) -> TransferOutcomeInfo {
    let outcome = TransferOutcome {
        items: items
            .into_iter()
            .map(|state| TransferItem {
                name: String::new(),
                state: state.into(),
                path: None,
            })
            .collect(),
    };
    let counts = outcome.counts();
    let progress = outcome.progress();
    TransferOutcomeInfo {
        overall: outcome.overall().into(),
        waiting: counts.waiting,
        running: counts.running,
        succeeded: counts.succeeded,
        failed: counts.failed,
        skipped: counts.skipped,
        cancelled: counts.cancelled,
        progress_done: progress.map(|(done, _)| done),
        progress_total: progress.map(|(_, total)| total),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SafeModeTileTag {
    Off,
    AskFirst,
    AskWithProof,
    ReadOnly,
}

impl From<SafeModeTile> for SafeModeTileTag {
    fn from(tile: SafeModeTile) -> Self {
        match tile {
            SafeModeTile::Off => Self::Off,
            SafeModeTile::AskFirst => Self::AskFirst,
            SafeModeTile::AskWithProof => Self::AskWithProof,
            SafeModeTile::ReadOnly => Self::ReadOnly,
        }
    }
}

impl From<SafeModeTileTag> for SafeModeTile {
    fn from(tile: SafeModeTileTag) -> Self {
        match tile {
            SafeModeTileTag::Off => Self::Off,
            SafeModeTileTag::AskFirst => Self::AskFirst,
            SafeModeTileTag::AskWithProof => Self::AskWithProof,
            SafeModeTileTag::ReadOnly => Self::ReadOnly,
        }
    }
}

// A level as a picker shows it: a tile, the every-statement switch, and what the level does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SafeModeAxes {
    pub tile: SafeModeTileTag,
    pub asks_for_every_statement: bool,
    pub asks_for_proof: bool,
    pub blocks_writes: bool,
}

#[uniffi::export]
pub fn safe_mode_axes(level: SafeModeTag) -> SafeModeAxes {
    let level = SafeModeLevel::from(level);
    SafeModeAxes {
        tile: level.tile().into(),
        asks_for_every_statement: level.confirms_reads(),
        asks_for_proof: level.asks_for_proof(),
        blocks_writes: level.blocks_writes(),
    }
}

// The switch counts only on an Ask tile.
#[uniffi::export]
pub fn safe_mode_for_tile(tile: SafeModeTileTag, asks_for_every_statement: bool) -> SafeModeTag {
    SafeModeLevel::from_tile(tile.into(), asks_for_every_statement).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;

    fn failure(code: &str) -> ErrorInfo {
        *CoreError::failed(code, code).into_info()
    }

    fn read() -> PaneReadArg {
        PaneReadArg {
            unavailable: None,
            has_loaded: true,
            is_empty: false,
            filtered: false,
            failure: None,
        }
    }

    #[test]
    fn a_failed_reload_keeps_the_rows_and_names_the_failure() {
        let stale = resolve_pane_state(PaneReadArg {
            failure: Some(failure("driver.timeout")),
            ..read()
        });
        let nothing = resolve_pane_state(PaneReadArg {
            is_empty: true,
            failure: Some(failure("driver.auth")),
            ..read()
        });

        assert_eq!(
            stale,
            PaneStateInfo::Loaded {
                stale_failure: Some(failure("driver.timeout"))
            }
        );
        assert_eq!(
            nothing,
            PaneStateInfo::Failed {
                failure: failure("driver.auth")
            }
        );
    }

    #[test]
    fn an_empty_pane_says_whether_a_filter_hid_its_rows() {
        let empty = PaneReadArg {
            is_empty: true,
            ..read()
        };

        assert_eq!(resolve_pane_state(empty.clone()), PaneStateInfo::Empty);
        assert_eq!(
            resolve_pane_state(PaneReadArg {
                filtered: true,
                ..empty.clone()
            }),
            PaneStateInfo::FilteredEmpty
        );
        assert_eq!(
            resolve_pane_state(PaneReadArg {
                has_loaded: false,
                ..empty.clone()
            }),
            PaneStateInfo::Loading
        );
        assert_eq!(
            resolve_pane_state(PaneReadArg {
                unavailable: Some(PaneUnavailableTag::NothingSelected),
                ..empty
            }),
            PaneStateInfo::Unavailable {
                reason: PaneUnavailableTag::NothingSelected
            }
        );
    }

    #[test]
    fn every_level_crosses_as_its_tile_and_switch_and_back() {
        let levels = [
            SafeModeTag::Silent,
            SafeModeTag::Alert,
            SafeModeTag::AlertFull,
            SafeModeTag::SafeMode,
            SafeModeTag::SafeModeFull,
            SafeModeTag::ReadOnly,
        ];
        for level in levels {
            let axes = safe_mode_axes(level);
            assert_eq!(
                safe_mode_for_tile(axes.tile, axes.asks_for_every_statement),
                level,
                "{level:?}"
            );
        }
        assert_eq!(
            safe_mode_axes(SafeModeTag::SafeModeFull),
            SafeModeAxes {
                tile: SafeModeTileTag::AskWithProof,
                asks_for_every_statement: true,
                asks_for_proof: true,
                blocks_writes: false,
            }
        );
        assert_eq!(safe_mode_for_tile(SafeModeTileTag::Off, true), SafeModeTag::Silent);
    }

    #[test]
    fn a_duration_crosses_in_the_unit_it_shows() {
        assert_eq!(duration_display(400), DurationDisplayInfo::UnderOneMillisecond);
        assert_eq!(
            duration_display(42_000),
            DurationDisplayInfo::Milliseconds { milliseconds: 42 }
        );
        assert_eq!(
            duration_display(1_234_000),
            DurationDisplayInfo::SecondsAndHundredths { hundredths: 123 }
        );
        assert_eq!(
            duration_display(125_400_000),
            DurationDisplayInfo::MinutesAndSeconds { minutes: 2, seconds: 5 }
        );
    }

    #[test]
    fn a_transfer_with_a_failure_and_a_landed_item_partly_succeeded() {
        let outcome = transfer_outcome(vec![
            TransferItemStateArg::Succeeded { bytes: Some(10) },
            TransferItemStateArg::Failed,
            TransferItemStateArg::Skipped,
        ]);

        assert_eq!(
            outcome,
            TransferOutcomeInfo {
                overall: TransferOverallTag::PartlySucceeded,
                waiting: 0,
                running: 0,
                succeeded: 1,
                failed: 1,
                skipped: 1,
                cancelled: 0,
                progress_done: None,
                progress_total: None,
            }
        );
    }

    #[test]
    fn a_running_transfer_sums_its_progress() {
        let outcome = transfer_outcome(vec![
            TransferItemStateArg::Running {
                done: 5,
                total: Some(10),
            },
            TransferItemStateArg::Cancelled,
        ]);

        assert_eq!(outcome.overall, TransferOverallTag::Running);
        assert_eq!((outcome.progress_done, outcome.progress_total), (Some(5), Some(10)));
    }
}
