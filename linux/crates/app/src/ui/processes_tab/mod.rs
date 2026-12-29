//! The sessions the server holds, read again on a timer, with Stop Query
//! and Terminate Session on the one picked. The rules of both are
//! `tablepro_session::processes` (core ADR 0137). Locks lists the sessions
//! that wait for another, where the engine says.

mod list_cells;
mod lock_row;
mod locks;
mod process_row;
#[cfg(test)]
mod tests;
mod view;
mod wording;

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Duration;

use tablepro_core::admin::{ProcessAction, ProcessColumn, ProcessList, ServerProcess};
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

/// Whether two lists name one session: a server gives a freed id to a later one.
pub(crate) fn same_session(left: &ServerProcess, right: &ServerProcess) -> bool {
    left.id == right.id && left.session_key == right.session_key
}

/// The statement on one line.
pub(crate) fn query_snippet(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text shown inside a table cell. Absent values stay blank rather than showing NULL.
pub(crate) fn cell_text(process: &ServerProcess, column: ProcessColumn) -> String {
    match column {
        ProcessColumn::Id => process.id.clone(),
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

pub(crate) fn compare_process_id(left: &str, right: &str) -> Ordering {
    match (left.parse::<i64>(), right.parse::<i64>()) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => left.cmp(right),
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
            .then_with(|| compare_process_id(&left.id, &right.id))
            .then_with(|| left.session_key.cmp(&right.session_key))
    });
    rows
}

fn compare_column(left: &ServerProcess, right: &ServerProcess, column: ProcessColumn) -> Ordering {
    match column {
        ProcessColumn::Id => compare_process_id(&left.id, &right.id),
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
    pub columns: Vec<ProcessColumn>,
    listed: Vec<ServerProcess>,
    /// `listed` in `order`, or as the server gave it: the longest in its state first.
    pub rows: Vec<ServerProcess>,
    order: Option<ProcessOrder>,
    pub selected: Option<ServerProcess>,
    load: ContentLoad,
    /// Counts the reads, so one an action dropped never lands.
    read: u64,
    reading: Option<ReadKind>,
    pub acting: bool,
    pub awaited: Option<Awaited>,
    pub tab_selected: bool,
    pub window_visible: bool,
    pub interval: RefreshInterval,
}

impl ProcessesState {
    pub(crate) fn new(interval: RefreshInterval) -> Self {
        Self {
            columns: Vec::new(),
            listed: Vec::new(),
            rows: Vec::new(),
            order: None,
            selected: None,
            load: ContentLoad::default(),
            read: 0,
            reading: None,
            acting: false,
            awaited: None,
            tab_selected: false,
            window_visible: false,
            interval,
        }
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

    /// The last read failed, so what is on screen is old or an error.
    pub(crate) fn read_failed(&self) -> bool {
        matches!(self.load, ContentLoad::Stale(_) | ContentLoad::Failed(_))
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
