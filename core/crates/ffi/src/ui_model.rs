use std::time::Duration;

use tablepro_core::ui_model::{
    ChangeSummary, DurationDisplay, PaneRead, PaneState, RunEndKind, RunOutcomeSummary, TableAutoRefreshDecision,
    TableAutoRefreshGate, TableAutoRefreshInterval, TableAutoRefreshPause, TransferItem, TransferItemState,
    TransferOutcome, TransferOverall, Unavailable,
};

use tablepro_core::grid;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TableAutoRefreshIntervalTag {
    Off,
    FiveSeconds,
    TenSeconds,
    ThirtySeconds,
    OneMinute,
    FiveMinutes,
}

impl From<TableAutoRefreshIntervalTag> for TableAutoRefreshInterval {
    fn from(tag: TableAutoRefreshIntervalTag) -> Self {
        match tag {
            TableAutoRefreshIntervalTag::Off => Self::Off,
            TableAutoRefreshIntervalTag::FiveSeconds => Self::FiveSeconds,
            TableAutoRefreshIntervalTag::TenSeconds => Self::TenSeconds,
            TableAutoRefreshIntervalTag::ThirtySeconds => Self::ThirtySeconds,
            TableAutoRefreshIntervalTag::OneMinute => Self::OneMinute,
            TableAutoRefreshIntervalTag::FiveMinutes => Self::FiveMinutes,
        }
    }
}

impl From<TableAutoRefreshInterval> for TableAutoRefreshIntervalTag {
    fn from(interval: TableAutoRefreshInterval) -> Self {
        match interval {
            TableAutoRefreshInterval::Off => Self::Off,
            TableAutoRefreshInterval::FiveSeconds => Self::FiveSeconds,
            TableAutoRefreshInterval::TenSeconds => Self::TenSeconds,
            TableAutoRefreshInterval::ThirtySeconds => Self::ThirtySeconds,
            TableAutoRefreshInterval::OneMinute => Self::OneMinute,
            TableAutoRefreshInterval::FiveMinutes => Self::FiveMinutes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TableAutoRefreshPauseTag {
    NotVisible,
    Disconnected,
    OtherViewMode,
    OpenTransaction,
    UnsavedChanges,
    Editing,
    Interacting,
    ValueWindowOpen,
    Loading,
    SafeModePrompt,
    UnkeyedSelection,
}

impl From<TableAutoRefreshPauseTag> for TableAutoRefreshPause {
    fn from(tag: TableAutoRefreshPauseTag) -> Self {
        match tag {
            TableAutoRefreshPauseTag::NotVisible => Self::NotVisible,
            TableAutoRefreshPauseTag::Disconnected => Self::Disconnected,
            TableAutoRefreshPauseTag::OtherViewMode => Self::OtherViewMode,
            TableAutoRefreshPauseTag::OpenTransaction => Self::OpenTransaction,
            TableAutoRefreshPauseTag::UnsavedChanges => Self::UnsavedChanges,
            TableAutoRefreshPauseTag::Editing => Self::Editing,
            TableAutoRefreshPauseTag::Interacting => Self::Interacting,
            TableAutoRefreshPauseTag::ValueWindowOpen => Self::ValueWindowOpen,
            TableAutoRefreshPauseTag::Loading => Self::Loading,
            TableAutoRefreshPauseTag::SafeModePrompt => Self::SafeModePrompt,
            TableAutoRefreshPauseTag::UnkeyedSelection => Self::UnkeyedSelection,
        }
    }
}

impl From<TableAutoRefreshPause> for TableAutoRefreshPauseTag {
    fn from(pause: TableAutoRefreshPause) -> Self {
        match pause {
            TableAutoRefreshPause::NotVisible => Self::NotVisible,
            TableAutoRefreshPause::Disconnected => Self::Disconnected,
            TableAutoRefreshPause::OtherViewMode => Self::OtherViewMode,
            TableAutoRefreshPause::OpenTransaction => Self::OpenTransaction,
            TableAutoRefreshPause::UnsavedChanges => Self::UnsavedChanges,
            TableAutoRefreshPause::Editing => Self::Editing,
            TableAutoRefreshPause::Interacting => Self::Interacting,
            TableAutoRefreshPause::ValueWindowOpen => Self::ValueWindowOpen,
            TableAutoRefreshPause::Loading => Self::Loading,
            TableAutoRefreshPause::SafeModePrompt => Self::SafeModePrompt,
            TableAutoRefreshPause::UnkeyedSelection => Self::UnkeyedSelection,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TableAutoRefreshDecisionInfo {
    Refresh,
    Wait { pause: TableAutoRefreshPauseTag },
    Stop,
}

impl From<TableAutoRefreshDecision> for TableAutoRefreshDecisionInfo {
    fn from(decision: TableAutoRefreshDecision) -> Self {
        match decision {
            TableAutoRefreshDecision::Refresh => Self::Refresh,
            TableAutoRefreshDecision::Wait(pause) => Self::Wait { pause: pause.into() },
            TableAutoRefreshDecision::Stop => Self::Stop,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TableAutoRefreshGateArg {
    pub is_table_tab: bool,
    pub previous_tick_failed: bool,
    pub has_loaded: bool,
    pub window_is_visible: bool,
    pub is_selected_in_window: bool,
    pub is_connected: bool,
    pub is_data_view: bool,
    pub holds_transaction: bool,
    pub holds_unsaved_work: bool,
    pub has_sidebar_data_work: bool,
    pub is_editing_cell: bool,
    pub grid_holds_transient_ui: bool,
    pub grid_is_tracking_interaction: bool,
    pub inspector_holds_value_window: bool,
    pub is_loading: bool,
    pub is_count_pending: bool,
    pub is_loading_more: bool,
    pub shows_safe_mode_prompt: bool,
    pub has_selection: bool,
    pub has_primary_key: bool,
}

#[uniffi::export]
pub fn table_auto_refresh_intervals() -> Vec<TableAutoRefreshIntervalTag> {
    TableAutoRefreshInterval::ALL.into_iter().map(Into::into).collect()
}

#[uniffi::export]
pub fn table_auto_refresh_interval_seconds(interval: TableAutoRefreshIntervalTag) -> u64 {
    TableAutoRefreshInterval::from(interval).seconds()
}

#[uniffi::export]
pub fn table_auto_refresh_interval_is_on(interval: TableAutoRefreshIntervalTag) -> bool {
    TableAutoRefreshInterval::from(interval).is_on()
}

#[uniffi::export]
pub fn table_auto_refresh_interval_from_seconds(seconds: u64) -> Option<TableAutoRefreshIntervalTag> {
    TableAutoRefreshInterval::from_seconds(seconds).map(Into::into)
}

#[uniffi::export]
pub fn table_auto_refresh_pause_has_note(pause: TableAutoRefreshPauseTag) -> bool {
    TableAutoRefreshPause::from(pause).has_note()
}

#[uniffi::export]
pub fn evaluate_table_auto_refresh(gate: TableAutoRefreshGateArg) -> TableAutoRefreshDecisionInfo {
    TableAutoRefreshGate {
        is_table_tab: gate.is_table_tab,
        previous_tick_failed: gate.previous_tick_failed,
        has_loaded: gate.has_loaded,
        window_is_visible: gate.window_is_visible,
        is_selected_in_window: gate.is_selected_in_window,
        is_connected: gate.is_connected,
        is_data_view: gate.is_data_view,
        holds_transaction: gate.holds_transaction,
        holds_unsaved_work: gate.holds_unsaved_work,
        has_sidebar_data_work: gate.has_sidebar_data_work,
        is_editing_cell: gate.is_editing_cell,
        grid_holds_transient_ui: gate.grid_holds_transient_ui,
        grid_is_tracking_interaction: gate.grid_is_tracking_interaction,
        inspector_holds_value_window: gate.inspector_holds_value_window,
        is_loading: gate.is_loading,
        is_count_pending: gate.is_count_pending,
        is_loading_more: gate.is_loading_more,
        shows_safe_mode_prompt: gate.shows_safe_mode_prompt,
        has_selection: gate.has_selection,
        has_primary_key: gate.has_primary_key,
    }
    .decision()
    .into()
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HexDumpInfo {
    pub text: String,
    pub left_out: u64,
}

#[uniffi::export]
pub fn hex_dump(bytes: Vec<u8>, edit_budget: u64) -> HexDumpInfo {
    let budget = usize::try_from(edit_budget).unwrap_or(usize::MAX);
    let (text, left_out) = grid::hex_dump(&bytes, budget);
    HexDumpInfo {
        text,
        left_out: left_out as u64,
    }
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

    #[test]
    fn table_auto_refresh_crosses_ffi_with_intervals_notes_and_gate() {
        let intervals = table_auto_refresh_intervals();
        assert_eq!(
            intervals
                .iter()
                .copied()
                .map(table_auto_refresh_interval_seconds)
                .collect::<Vec<_>>(),
            vec![0, 5, 10, 30, 60, 300]
        );
        assert!(!table_auto_refresh_interval_is_on(TableAutoRefreshIntervalTag::Off));
        assert!(table_auto_refresh_interval_is_on(
            TableAutoRefreshIntervalTag::FiveSeconds
        ));
        assert_eq!(
            table_auto_refresh_interval_from_seconds(60),
            Some(TableAutoRefreshIntervalTag::OneMinute)
        );
        assert_eq!(table_auto_refresh_interval_from_seconds(7), None);

        assert!(table_auto_refresh_pause_has_note(TableAutoRefreshPauseTag::Editing));
        assert!(!table_auto_refresh_pause_has_note(TableAutoRefreshPauseTag::NotVisible));

        let gate = TableAutoRefreshGateArg {
            is_table_tab: true,
            previous_tick_failed: false,
            has_loaded: true,
            window_is_visible: true,
            is_selected_in_window: true,
            is_connected: true,
            is_data_view: true,
            holds_transaction: false,
            holds_unsaved_work: true,
            has_sidebar_data_work: false,
            is_editing_cell: true,
            grid_holds_transient_ui: false,
            grid_is_tracking_interaction: false,
            inspector_holds_value_window: false,
            is_loading: false,
            is_count_pending: false,
            is_loading_more: false,
            shows_safe_mode_prompt: false,
            has_selection: false,
            has_primary_key: true,
        };
        assert_eq!(
            evaluate_table_auto_refresh(gate),
            TableAutoRefreshDecisionInfo::Wait {
                pause: TableAutoRefreshPauseTag::Editing
            }
        );
    }

    #[test]
    fn hex_dump_forwards_to_core_and_reports_left_out_bytes() {
        let info = hex_dump(b"Hello, TablePro!".to_vec(), 1_000);
        assert_eq!(info.left_out, 0);
        assert_eq!(
            info.text,
            "00000000  48 65 6c 6c 6f 2c 20 54  61 62 6c 65 50 72 6f 21  |Hello, TablePro!|"
        );

        let cut = hex_dump(vec![0u8; 40], 100);
        assert_eq!(cut.left_out, 24);
        assert_eq!(cut.text.lines().count(), 1);
    }
}
