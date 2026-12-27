//! The sessions the server holds, read again on a timer, with Stop Query
//! and Terminate Session on the one picked. The rules of both are
//! `tablepro_session::processes` (core ADR 0137).

mod process_row;
#[cfg(test)]
mod tests;
mod view;
mod wording;

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Duration;

use tablepro_core::admin::{LockWait, ProcessAction, ProcessColumn, ProcessList, ServerProcess};
use tablepro_session::processes::{ProcessError, ProcessGate};

pub(crate) use self::view::{ProcessesTab, ProcessesTabEvent, ProcessesTabInit};
use crate::ui::tab_load::{ContentLoad, LoadFailure, LoadPresentation};

/// A server acts a moment after it answers, so the list is read a few times until it shows that, then on the timer.
pub(crate) const ENDING_READS: usize = 4;

/// The pause between those reads.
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

/// Which table the tab shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ActiveView {
    #[default]
    Processes,
    Locks,
}

impl ActiveView {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Processes => "processes",
            Self::Locks => "locks",
        }
    }

    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "locks" => Self::Locks,
            _ => Self::Processes,
        }
    }
}

/// Columns shown in the Locks view, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockColumn {
    Id,
    BlockedBy,
    Seconds,
    Relation,
    LockType,
    Mode,
    User,
    Database,
    Query,
}

impl LockColumn {
    pub(crate) const ALL: [Self; 9] = [
        Self::Id,
        Self::BlockedBy,
        Self::Seconds,
        Self::Relation,
        Self::LockType,
        Self::Mode,
        Self::User,
        Self::Database,
        Self::Query,
    ];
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

/// Format server uptime as compact text such as `Up 3d 4h`, `Up 2h 15m`, `Up 5m`, or `Up 42s`.
pub(crate) fn uptime_text(seconds: i64) -> String {
    let total = seconds.max(0);
    let days = total / 86_400;
    let hours = (total % 86_400) / 3_600;
    let minutes = (total % 3_600) / 60;
    let secs = total % 60;
    if days > 0 {
        let d = days.to_string();
        if hours > 0 {
            crate::i18n::gettext_f("Up {d}d {h}h", &[("d", &d), ("h", &hours.to_string())])
        } else {
            crate::i18n::gettext_f("Up {d}d", &[("d", &d)])
        }
    } else if hours > 0 {
        let h = hours.to_string();
        if minutes > 0 {
            crate::i18n::gettext_f("Up {h}h {m}m", &[("h", &h), ("m", &minutes.to_string())])
        } else {
            crate::i18n::gettext_f("Up {h}h", &[("h", &h)])
        }
    } else if minutes > 0 {
        crate::i18n::gettext_f("Up {m}m", &[("m", &minutes.to_string())])
    } else {
        crate::i18n::gettext_f("Up {s}s", &[("s", &secs.to_string())])
    }
}

/// Whether two lists name one session: a server gives a freed id to a later one.
pub(crate) fn same_session(left: &ServerProcess, right: &ServerProcess) -> bool {
    left.id == right.id && left.session_key == right.session_key
}

/// Whether two lock wait snapshots describe the same waiting lock.
pub(crate) fn same_lock(left: &LockWait, right: &LockWait) -> bool {
    left.id == right.id
        && left.relation == right.relation
        && left.lock_type == right.lock_type
        && left.mode == right.mode
}

/// Format blocking session IDs, naming `0` as a prepared transaction.
pub(crate) fn blocked_by_text(blocked_by: &[i64]) -> String {
    blocked_by
        .iter()
        .map(|&id| {
            if id == 0 {
                crate::i18n::gettext("0 (prepared)")
            } else {
                id.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Text shown inside a lock wait table cell. Absent values stay blank.
pub(crate) fn lock_cell_text(wait: &LockWait, column: LockColumn) -> String {
    match column {
        LockColumn::Id => wait.id.to_string(),
        LockColumn::BlockedBy => blocked_by_text(&wait.blocked_by),
        LockColumn::Seconds => wait.seconds.map_or_else(String::new, duration_text),
        LockColumn::Relation => wait.relation.clone().unwrap_or_default(),
        LockColumn::LockType => wait.lock_type.clone().unwrap_or_default(),
        LockColumn::Mode => wait.mode.clone().unwrap_or_default(),
        LockColumn::User => wait.user.clone().unwrap_or_default(),
        LockColumn::Database => wait.database.clone().unwrap_or_default(),
        LockColumn::Query => wait.query.as_deref().map_or_else(String::new, query_snippet),
    }
}

pub(crate) fn lock_column_title(column: LockColumn) -> String {
    match column {
        LockColumn::Id => crate::i18n::gettext("ID"),
        LockColumn::BlockedBy => crate::i18n::gettext("Blocked By"),
        LockColumn::Seconds => crate::i18n::gettext("Duration"),
        LockColumn::Relation => crate::i18n::gettext("Relation"),
        LockColumn::LockType => crate::i18n::gettext("Type"),
        LockColumn::Mode => crate::i18n::gettext("Mode"),
        LockColumn::User => crate::i18n::gettext("User"),
        LockColumn::Database => crate::i18n::gettext("Database"),
        LockColumn::Query => crate::i18n::gettext("Query"),
    }
}

pub(crate) fn is_numeric_lock_column(column: LockColumn) -> bool {
    matches!(column, LockColumn::Id | LockColumn::Seconds)
}

/// The statement on one line.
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
        ProcessColumn::Id => crate::i18n::gettext("ID"),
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

/// Who a read is for: one the person asked for says so on screen, and one
/// on the timer shows nothing until it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadKind {
    Asked,
    Automatic,
}

/// An action the server took, which no list has shown the end of yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Awaited {
    pub action: ProcessAction,
    pub process: ServerProcess,
}

/// Why an action is off for the session picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    ReadOnly,
    NothingSelected,
    NoStatement,
    /// Nothing tells the session from a later one under its id.
    Unidentified,
}

/// What the tab shows and what it is doing, without its widgets.
#[derive(Debug)]
pub(crate) struct ProcessesState {
    pub active_view: ActiveView,
    pub columns: Vec<ProcessColumn>,
    listed: Vec<ServerProcess>,
    /// `listed` in `order`, or as the server gave it: the longest in its state first.
    pub rows: Vec<ServerProcess>,
    order: Option<ProcessOrder>,
    pub selected: Option<ServerProcess>,
    load: ContentLoad,
    /// Counts the reads, so one an action dropped never lands.
    read: u64,
    pub reading: Option<ReadKind>,
    pub locks: Vec<LockWait>,
    pub selected_lock: Option<LockWait>,
    locks_load: ContentLoad,
    locks_read: u64,
    pub locks_reading: Option<ReadKind>,
    pub uptime_seconds: Option<i64>,
    pub acting: bool,
    pub awaited: Option<Awaited>,
    pub tab_selected: bool,
    pub window_visible: bool,
    pub interval: RefreshInterval,
}

impl ProcessesState {
    pub(crate) fn new(interval: RefreshInterval) -> Self {
        Self {
            active_view: ActiveView::default(),
            columns: Vec::new(),
            listed: Vec::new(),
            rows: Vec::new(),
            order: None,
            selected: None,
            load: ContentLoad::default(),
            read: 0,
            reading: None,
            locks: Vec::new(),
            selected_lock: None,
            locks_load: ContentLoad::default(),
            locks_read: 0,
            locks_reading: None,
            uptime_seconds: None,
            acting: false,
            awaited: None,
            tab_selected: false,
            window_visible: false,
            interval,
        }
    }

    /// Switch the visible view. Returns `true` when it changed.
    pub(crate) fn set_active_view(&mut self, view: ActiveView) -> bool {
        if self.active_view == view {
            return false;
        }
        self.active_view = view;
        true
    }

    pub(crate) fn is_showing(&self) -> bool {
        self.tab_selected && self.window_visible
    }

    /// The pause between reads, none while nobody sees them.
    pub(crate) fn timer(&self) -> Option<Duration> {
        self.interval.duration().filter(|_| self.is_showing())
    }

    /// The number of the read to start. None while one is running, which
    /// one asked for then takes over, and during an action, which reads
    /// the list itself once it ends.
    pub(crate) fn begin_read(&mut self, kind: ReadKind) -> Option<u64> {
        if self.acting {
            return None;
        }
        if kind == ReadKind::Asked {
            self.load.begin();
        }
        if let Some(running) = self.reading.as_mut() {
            if kind == ReadKind::Asked {
                *running = kind;
            }
            return None;
        }
        self.reading = Some(kind);
        self.read += 1;
        Some(self.read)
    }

    /// What the read was for, or None for one an action dropped.
    pub(crate) fn finish_read(&mut self, read: u64) -> Option<ReadKind> {
        if read != self.read {
            return None;
        }
        self.reading.take()
    }

    pub(crate) fn is_reading_for_the_person(&self) -> bool {
        self.reading == Some(ReadKind::Asked)
    }

    /// Start an action. A list read before it says nothing about it, so a
    /// read still running is dropped.
    pub(crate) fn begin_action(&mut self) -> bool {
        if self.acting {
            return false;
        }
        self.acting = true;
        self.read += 1;
        self.reading = None;
        self.load.abandon();
        true
    }

    pub(crate) fn finish_action(&mut self) {
        self.acting = false;
    }

    /// Take a fresh list, finding the session picked again by its id and
    /// key. Returns the action the list shows the end of.
    pub(crate) fn apply_list(&mut self, list: ProcessList) -> Option<Awaited> {
        self.load.succeed();
        self.columns = list.columns;
        self.listed = list.processes;
        self.rows = sort_processes(&self.listed, self.order);
        self.selected = self
            .selected
            .as_ref()
            .and_then(|previous| self.rows.iter().find(|row| same_session(row, previous)).cloned());
        let listed = &self.listed;
        self.awaited
            .take_if(|awaited| !listed.iter().any(|row| row.is_still(&awaited.process, awaited.action)))
    }

    pub(crate) fn fail_read(&mut self, error: ProcessError) {
        self.load.fail(LoadFailure::Processes(Arc::new(error)));
    }

    /// Start a lock wait read. None while one is already running, which
    /// one asked for then takes over.
    pub(crate) fn begin_locks_read(&mut self, kind: ReadKind) -> Option<u64> {
        if kind == ReadKind::Asked {
            self.locks_load.begin();
        }
        if let Some(running) = self.locks_reading.as_mut() {
            if kind == ReadKind::Asked {
                *running = kind;
            }
            return None;
        }
        self.locks_reading = Some(kind);
        self.locks_read += 1;
        Some(self.locks_read)
    }

    pub(crate) fn finish_locks_read(&mut self, read: u64) -> Option<ReadKind> {
        if read != self.locks_read {
            return None;
        }
        self.locks_reading.take()
    }

    pub(crate) fn is_reading_locks_for_the_person(&self) -> bool {
        self.locks_reading == Some(ReadKind::Asked)
    }

    pub(crate) fn apply_locks(&mut self, waits: Vec<LockWait>) {
        self.locks_load.succeed();
        self.locks = waits;
        self.selected_lock = self
            .selected_lock
            .as_ref()
            .and_then(|previous| self.locks.iter().find(|row| same_lock(row, previous)).cloned());
    }

    pub(crate) fn fail_locks_read(&mut self, error: ProcessError) {
        self.locks_load.fail(LoadFailure::Processes(Arc::new(error)));
    }

    pub(crate) fn has_locks(&self) -> bool {
        self.locks_load.has_content()
    }

    pub(crate) fn locks_presentation(&self) -> LoadPresentation {
        self.locks_load.presentation()
    }

    pub(crate) fn selected_lock_index(&self) -> Option<usize> {
        let selected = self.selected_lock.as_ref()?;
        self.locks.iter().position(|row| same_lock(row, selected))
    }

    /// The last read of the active view failed, so what is on screen is old or an error.
    pub(crate) fn read_failed(&self) -> bool {
        let load = match self.active_view {
            ActiveView::Processes => &self.load,
            ActiveView::Locks => &self.locks_load,
        };
        matches!(load, ContentLoad::Stale(_) | ContentLoad::Failed(_))
    }

    pub(crate) fn has_list(&self) -> bool {
        self.load.has_content()
    }

    pub(crate) fn presentation(&self) -> LoadPresentation {
        self.load.presentation()
    }

    pub(crate) fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|row| same_session(row, selected))
    }

    pub(crate) fn set_order(&mut self, order: Option<ProcessOrder>) {
        self.order = order;
        self.rows = sort_processes(&self.listed, self.order);
    }

    /// Whether the server lists a session and keeps back who it belongs to
    /// and what it does. A MySQL replication thread has no key either, and
    /// says its command.
    pub(crate) fn hides_details(&self) -> bool {
        self.listed
            .iter()
            .any(|process| process.session_key.is_none() && process.state.is_none() && process.command.is_none())
    }

    pub(crate) fn refusal(&self, action: ProcessAction, gate: ProcessGate) -> Option<Refusal> {
        if gate == ProcessGate::Refuse {
            return Some(Refusal::ReadOnly);
        }
        let Some(process) = self.selected.as_ref() else {
            return Some(Refusal::NothingSelected);
        };
        if process.takes(action) {
            return None;
        }
        Some(match process.session_key {
            Some(_) => Refusal::NoStatement,
            None => Refusal::Unidentified,
        })
    }
}
