//! Server Processes tab: pure-Rust state and formatting helpers plus the GTK view.

mod view;

use std::cmp::Ordering;
use std::time::Duration;

use tablepro_core::admin::{ProcessAction, ProcessColumn, ProcessList, ServerProcess};
use tablepro_session::processes::ProcessGate;

pub(crate) use self::view::{ProcessesTab, ProcessesTabInit};

/// How many times the list is re-read after a Cancel or Terminate that the server accepted.
pub(crate) const ENDING_READS: usize = 4;

/// Pause between follow-up reads while waiting for the server to stop a query or end a session.
pub(crate) const ENDING_PAUSE: Duration = Duration::from_millis(400);

/// Auto-refresh intervals offered in the tab's toolbar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum RefreshInterval {
    Off,
    TwoSeconds,
    #[default]
    FiveSeconds,
    TenSeconds,
    ThirtySeconds,
}

impl RefreshInterval {
    pub(crate) const ALL: [Self; 5] = [
        Self::Off,
        Self::TwoSeconds,
        Self::FiveSeconds,
        Self::TenSeconds,
        Self::ThirtySeconds,
    ];

    pub(crate) fn duration(self) -> Option<Duration> {
        match self {
            Self::Off => None,
            Self::TwoSeconds => Some(Duration::from_secs(2)),
            Self::FiveSeconds => Some(Duration::from_secs(5)),
            Self::TenSeconds => Some(Duration::from_secs(10)),
            Self::ThirtySeconds => Some(Duration::from_secs(30)),
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Off => crate::i18n::gettext("Off"),
            Self::TwoSeconds => crate::i18n::gettext("2 s"),
            Self::FiveSeconds => crate::i18n::gettext("5 s"),
            Self::TenSeconds => crate::i18n::gettext("10 s"),
            Self::ThirtySeconds => crate::i18n::gettext("30 s"),
        }
    }

    pub(crate) fn from_index(index: u32) -> Self {
        usize::try_from(index)
            .ok()
            .and_then(|at| Self::ALL.get(at).copied())
            .unwrap_or_default()
    }

    pub(crate) fn index(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::TwoSeconds => 1,
            Self::FiveSeconds => 2,
            Self::TenSeconds => 3,
            Self::ThirtySeconds => 4,
        }
    }
}

/// Active column sort applied on top of the server's default order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcessOrder {
    pub column: ProcessColumn,
    pub ascending: bool,
}

/// Format elapsed seconds as `m:ss` under an hour and `h:mm:ss` at or above an hour.
pub(crate) fn duration_text(seconds: i64) -> String {
    let total = seconds.max(0);
    let minutes = total / 60;
    let rest = total % 60;
    let hours = minutes / 60;
    let left = minutes % 60;
    if hours == 0 {
        format!("{left}:{rest:02}")
    } else {
        format!("{hours}:{left:02}:{rest:02}")
    }
}

/// Match a listed row to the same logical session across refreshes.
pub(crate) fn same_session(left: &ServerProcess, right: &ServerProcess) -> bool {
    left.id == right.id && left.session_key == right.session_key
}

/// Return a single-line snippet for table display.
pub(crate) fn query_snippet(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text shown inside a table cell. Absent values stay blank rather than showing NULL.
pub(crate) fn cell_text(process: &ServerProcess, column: ProcessColumn) -> String {
    match column {
        ProcessColumn::Id => process.id.to_string(),
        ProcessColumn::OpenTransactions => process
            .open_transactions
            .map_or_else(String::new, |count| count.to_string()),
        ProcessColumn::Seconds => process.seconds.map_or_else(String::new, duration_text),
        ProcessColumn::Query => process.query.as_deref().map_or_else(String::new, query_snippet),
        _ => text_of(process, column).unwrap_or_default().to_owned(),
    }
}

pub(crate) fn column_title(column: ProcessColumn) -> String {
    match column {
        ProcessColumn::Id => crate::i18n::gettext("Id"),
        ProcessColumn::User => crate::i18n::gettext("User"),
        ProcessColumn::Database => crate::i18n::gettext("Database"),
        ProcessColumn::Client => crate::i18n::gettext("Client"),
        ProcessColumn::Application => crate::i18n::gettext("Application"),
        ProcessColumn::Command => crate::i18n::gettext("Command"),
        ProcessColumn::State => crate::i18n::gettext("State"),
        ProcessColumn::OpenTransactions => crate::i18n::gettext("Open Transactions"),
        ProcessColumn::Seconds => crate::i18n::gettext("Duration"),
        ProcessColumn::Query => crate::i18n::gettext("Query"),
    }
}

pub(crate) fn is_numeric_column(column: ProcessColumn) -> bool {
    matches!(
        column,
        ProcessColumn::Id | ProcessColumn::OpenTransactions | ProcessColumn::Seconds
    )
}

fn text_of(process: &ServerProcess, column: ProcessColumn) -> Option<&str> {
    match column {
        ProcessColumn::User => process.user.as_deref(),
        ProcessColumn::Database => process.database.as_deref(),
        ProcessColumn::Client => process.client.as_deref(),
        ProcessColumn::Application => process.application.as_deref(),
        ProcessColumn::Command => process.command.as_deref(),
        ProcessColumn::State => process.state.as_deref(),
        ProcessColumn::Query => process.query.as_deref(),
        ProcessColumn::Id | ProcessColumn::OpenTransactions | ProcessColumn::Seconds => None,
    }
}

/// Sort deterministically, breaking ties by `(id, session_key)` so equal rows do not jump across refreshes.
pub(crate) fn sort_processes(listed: &[ServerProcess], order: Option<ProcessOrder>) -> Vec<ServerProcess> {
    let mut rows = listed.to_vec();
    let Some(order) = order else {
        return rows;
    };
    rows.sort_by(|left, right| {
        let primary = compare_column(left, right, order.column);
        let directed = if order.ascending { primary } else { primary.reverse() };
        directed
            .then_with(|| left.id.cmp(&right.id))
            .then_with(|| left.session_key.cmp(&right.session_key))
    });
    rows
}

fn compare_column(left: &ServerProcess, right: &ServerProcess, column: ProcessColumn) -> Ordering {
    match column {
        ProcessColumn::Id => left.id.cmp(&right.id),
        ProcessColumn::OpenTransactions => left.open_transactions.cmp(&right.open_transactions),
        ProcessColumn::Seconds => left.seconds.cmp(&right.seconds),
        _ => {
            let a = text_of(left, column).unwrap_or_default().to_lowercase();
            let b = text_of(right, column).unwrap_or_default().to_lowercase();
            a.cmp(&b)
        }
    }
}

/// Pure-Rust state machine backing the Server Processes tab.
#[derive(Debug)]
pub(crate) struct ProcessesState {
    pub columns: Vec<ProcessColumn>,
    listed: Vec<ServerProcess>,
    pub rows: Vec<ServerProcess>,
    pub order: Option<ProcessOrder>,
    pub selected: Option<ServerProcess>,
    pub reading: bool,
    pub acting: bool,
    pub ending: Option<ServerProcess>,
    pub cancelled: Option<ServerProcess>,
    ending_reads_left: usize,
    pub tab_selected: bool,
    pub window_visible: bool,
    pub interval: RefreshInterval,
    pub has_loaded: bool,
}

impl ProcessesState {
    pub(crate) fn new(interval: RefreshInterval) -> Self {
        Self {
            columns: Vec::new(),
            listed: Vec::new(),
            rows: Vec::new(),
            order: None,
            selected: None,
            reading: false,
            acting: false,
            ending: None,
            cancelled: None,
            ending_reads_left: 0,
            tab_selected: false,
            window_visible: false,
            interval,
            has_loaded: false,
        }
    }

    pub(crate) fn should_auto_refresh(&self) -> bool {
        self.interval.duration().is_some() && self.tab_selected && self.window_visible && !self.reading && !self.acting
    }

    /// Guard against overlapping reads and reads that would race an active Cancel or Terminate.
    pub(crate) fn begin_read(&mut self) -> bool {
        if self.reading || self.acting {
            return false;
        }
        self.reading = true;
        true
    }

    pub(crate) fn finish_read(&mut self) {
        self.reading = false;
    }

    pub(crate) fn begin_action(&mut self) -> bool {
        if self.acting {
            return false;
        }
        self.acting = true;
        true
    }

    pub(crate) fn finish_action(&mut self) {
        self.acting = false;
    }

    /// Apply a fresh list, preserving selection by `(id, session_key)`. Returns the terminated session once a
    /// list comes back without it.
    pub(crate) fn apply_list(&mut self, list: ProcessList) -> Option<ServerProcess> {
        self.has_loaded = true;
        self.columns = list.columns;
        self.listed = list.processes;
        self.rows = sort_processes(&self.listed, self.order);
        self.selected = self
            .selected
            .as_ref()
            .and_then(|previous| self.rows.iter().find(|row| same_session(row, previous)).cloned());
        if let Some(ending) = self.ending.as_ref()
            && !self.rows.iter().any(|row| same_session(row, ending))
        {
            self.ending_reads_left = 0;
            return self.ending.take();
        }
        if self.cancelled.is_some() && !self.still_runs_cancelled() {
            self.cancelled = None;
            self.ending_reads_left = 0;
        }
        None
    }

    pub(crate) fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| same_session(row, selected))
    }

    #[cfg(test)]
    pub(crate) fn select_row(&mut self, index: Option<usize>) {
        self.selected = index.and_then(|at| self.rows.get(at).cloned());
    }

    pub(crate) fn set_order(&mut self, order: Option<ProcessOrder>) {
        self.order = order;
        self.rows = sort_processes(&self.listed, self.order);
    }

    pub(crate) fn start_ending(&mut self, process: ServerProcess) {
        self.cancelled = None;
        self.ending = Some(process);
        self.ending_reads_left = ENDING_READS.saturating_sub(1);
    }

    pub(crate) fn start_cancelling(&mut self, process: ServerProcess) {
        self.ending = None;
        self.cancelled = Some(process);
        self.ending_reads_left = ENDING_READS.saturating_sub(1);
    }

    pub(crate) fn clear_follow_up(&mut self) {
        self.ending = None;
        self.cancelled = None;
        self.ending_reads_left = 0;
    }

    pub(crate) fn still_runs_cancelled(&self) -> bool {
        let Some(cancelled) = self.cancelled.as_ref() else {
            return false;
        };
        self.listed.iter().any(|row| {
            same_session(row, cancelled)
                && row.statement_key == cancelled.statement_key
                && row.takes(ProcessAction::Cancel)
        })
    }

    pub(crate) fn needs_follow_up_read(&self) -> bool {
        self.ending_reads_left > 0 && (self.ending.is_some() || self.still_runs_cancelled())
    }

    pub(crate) fn consume_follow_up_read(&mut self) {
        self.ending_reads_left = self.ending_reads_left.saturating_sub(1);
    }

    pub(crate) fn can_act(
        &self,
        action: ProcessAction,
        process: &ServerProcess,
        offered: &[ProcessAction],
        gate: ProcessGate,
    ) -> bool {
        !self.acting
            && !self.reading
            && gate != ProcessGate::Refuse
            && offered.contains(&action)
            && process.takes(action)
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::admin::ProcessActivity;

    use super::*;

    fn process(id: i64, session_key: Option<&str>, seconds: Option<i64>, query: Option<&str>) -> ServerProcess {
        ServerProcess {
            session_key: session_key.map(str::to_owned),
            statement_key: session_key.map(|_| "stmt-1".to_owned()),
            seconds,
            query: query.map(str::to_owned),
            activity: ProcessActivity::Running,
            ..ServerProcess::new(id)
        }
    }

    #[test]
    fn default_interval_is_five_seconds_and_off_has_no_duration() {
        assert_eq!(RefreshInterval::default(), RefreshInterval::FiveSeconds);
        assert_eq!(RefreshInterval::Off.duration(), None);
        assert_eq!(RefreshInterval::TwoSeconds.duration(), Some(Duration::from_secs(2)));
        assert_eq!(RefreshInterval::FiveSeconds.duration(), Some(Duration::from_secs(5)));
        assert_eq!(RefreshInterval::TenSeconds.duration(), Some(Duration::from_secs(10)));
        assert_eq!(RefreshInterval::ThirtySeconds.duration(), Some(Duration::from_secs(30)));
        for interval in RefreshInterval::ALL {
            assert_eq!(RefreshInterval::from_index(interval.index()), interval);
        }
    }

    #[test]
    fn duration_formats_minutes_and_hours_and_clamps_negative_values() {
        assert_eq!(duration_text(-5), "0:00");
        assert_eq!(duration_text(0), "0:00");
        assert_eq!(duration_text(9), "0:09");
        assert_eq!(duration_text(125), "2:05");
        assert_eq!(duration_text(3661), "1:01:01");
    }

    #[test]
    fn selection_follows_id_and_session_key_and_drops_when_reused() {
        let mut state = ProcessesState::new(RefreshInterval::default());
        let first = process(7, Some("start-a"), Some(12), Some("SELECT 1"));
        let second = process(8, Some("start-b"), Some(4), Some("SELECT 2"));
        state.apply_list(ProcessList {
            columns: vec![ProcessColumn::Id, ProcessColumn::Seconds, ProcessColumn::Query],
            processes: vec![first.clone(), second.clone()],
        });
        state.select_row(Some(0));
        assert_eq!(state.selected.as_ref().map(|p| p.id), Some(7));

        // Same id and session key moved to row 1 keeps selection on row 1.
        state.apply_list(ProcessList {
            columns: vec![ProcessColumn::Id, ProcessColumn::Seconds, ProcessColumn::Query],
            processes: vec![second.clone(), first],
        });
        assert_eq!(state.selected_index(), Some(1));

        // Reused id with a new session key clears selection instead of targeting the new session.
        let reused = process(7, Some("start-c"), Some(1), Some("DELETE FROM orders"));
        state.apply_list(ProcessList {
            columns: vec![ProcessColumn::Id, ProcessColumn::Seconds, ProcessColumn::Query],
            processes: vec![second, reused],
        });
        assert_eq!(state.selected, None);
    }

    #[test]
    fn auto_refresh_pauses_when_unselected_hidden_off_or_busy() {
        let mut state = ProcessesState::new(RefreshInterval::FiveSeconds);
        assert!(!state.should_auto_refresh());

        state.tab_selected = true;
        state.window_visible = true;
        assert!(state.should_auto_refresh());

        state.tab_selected = false;
        assert!(!state.should_auto_refresh());

        state.tab_selected = true;
        state.window_visible = false;
        assert!(!state.should_auto_refresh());

        state.window_visible = true;
        assert!(state.begin_read());
        assert!(!state.begin_read(), "overlapping reads are blocked");
        assert!(!state.should_auto_refresh());
        state.finish_read();

        assert!(state.begin_action());
        assert!(!state.begin_read(), "reads do not overlap an active action");
        assert!(!state.should_auto_refresh());
        state.finish_action();

        state.interval = RefreshInterval::Off;
        assert!(!state.should_auto_refresh());
    }

    #[test]
    fn terminate_follow_up_tracks_up_to_four_total_reads_and_completes_when_gone() {
        let mut state = ProcessesState::new(RefreshInterval::FiveSeconds);
        let target = process(42, Some("sess-42"), Some(30), Some("SELECT pg_sleep(60)"));
        state.start_ending(target.clone());

        // First read after Terminate happened already; up to 3 more follow-up reads remain (4 total).
        assert!(state.needs_follow_up_read());
        for expected_remaining in [true, true, false] {
            state.consume_follow_up_read();
            let gone = state.apply_list(ProcessList {
                columns: vec![ProcessColumn::Id],
                processes: vec![target.clone()],
            });
            assert!(gone.is_none());
            assert_eq!(state.needs_follow_up_read(), expected_remaining);
        }

        state.start_ending(target.clone());
        let ended = state.apply_list(ProcessList {
            columns: vec![ProcessColumn::Id],
            processes: Vec::new(),
        });
        assert_eq!(ended, Some(target));
        assert!(!state.needs_follow_up_read());
    }

    #[test]
    fn sorting_is_deterministic_with_id_and_session_key_tie_break() {
        let rows = vec![
            process(9, Some("b"), Some(5), Some("SELECT 1")),
            process(3, Some("c"), Some(5), Some("SELECT 1")),
            process(3, Some("a"), Some(5), Some("SELECT 1")),
        ];
        let sorted = sort_processes(
            &rows,
            Some(ProcessOrder {
                column: ProcessColumn::Seconds,
                ascending: true,
            }),
        );
        let ids: Vec<(i64, Option<&str>)> = sorted.iter().map(|p| (p.id, p.session_key.as_deref())).collect();
        assert_eq!(ids, [(3, Some("a")), (3, Some("c")), (9, Some("b"))]);
    }
}
