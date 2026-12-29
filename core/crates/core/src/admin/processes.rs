use std::fmt;

use crate::column::ResultColumn;
use crate::error::DriverError;
use crate::query_result::QueryResult;
use crate::value::Value;

/// The characters of a session's statement a list carries: an app reads the list again and again, and one generated
/// statement can be megabytes.
pub const QUERY_TEXT_LIMIT: usize = 2000;

const SESSION_KEY: &str = "session_key";
const STATEMENT_KEY: &str = "statement_key";

/// What a list says about a session, under the name its statement gives the column. A statement leaves out what its
/// engine does not keep, and an app shows no column for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessColumn {
    Id,
    User,
    Database,
    Client,
    Application,
    Command,
    State,
    OpenTransactions,
    Seconds,
    Query,
}

impl ProcessColumn {
    pub const ALL: [Self; 10] = [
        Self::Id,
        Self::User,
        Self::Database,
        Self::Client,
        Self::Application,
        Self::Command,
        Self::State,
        Self::OpenTransactions,
        Self::Seconds,
        Self::Query,
    ];

    pub fn alias(self) -> &'static str {
        match self {
            Self::Id => "process_id",
            Self::User => "user_name",
            Self::Database => "database_name",
            Self::Client => "client",
            Self::Application => "application",
            Self::Command => "command",
            Self::State => "state",
            Self::OpenTransactions => "open_transactions",
            Self::Seconds => "seconds",
            Self::Query => "query_text",
        }
    }
}

/// What a session is doing, read from the engine's own words for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessActivity {
    Running,
    /// A statement held up by a lock or another resource.
    Waiting,
    Idle,
    /// No statement runs, and the transaction left open still holds its locks.
    IdleInTransaction,
    /// The engine's word is for something else, or the server hides it from this login.
    Other,
}

/// One session the server holds. Only the id is certain: a server hides most of another account's session from a login
/// without the privilege to read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerProcess {
    pub id: String,
    /// What tells this session from a later one the server gives the same id, absent where the server hides it.
    pub session_key: Option<String>,
    /// What tells the statement `query` shows from the next one, which can have the same text.
    pub statement_key: Option<String>,
    pub user: Option<String>,
    pub database: Option<String>,
    pub client: Option<String>,
    pub application: Option<String>,
    pub command: Option<String>,
    pub state: Option<String>,
    /// Where the engine counts them beside its state, which then says nothing of them.
    pub open_transactions: Option<i64>,
    /// How long the session has been in the state it is in.
    pub seconds: Option<i64>,
    /// The statement it runs, or ran last where the engine keeps it.
    pub query: Option<String>,
    pub activity: ProcessActivity,
}

impl ServerProcess {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            session_key: None,
            statement_key: None,
            user: None,
            database: None,
            client: None,
            application: None,
            command: None,
            state: None,
            open_transactions: None,
            seconds: None,
            query: None,
            activity: ProcessActivity::Other,
        }
    }

    /// A session with no key is one no action can be sure of reaching. Cancelling one that runs nothing does nothing,
    /// or stops the statement it starts next.
    pub fn takes(&self, action: ProcessAction) -> bool {
        let runs_nothing = matches!(
            self.activity,
            ProcessActivity::Idle | ProcessActivity::IdleInTransaction
        );
        match action {
            ProcessAction::Cancel => self.session_key.is_some() && self.statement_key.is_some() && !runs_nothing,
            ProcessAction::Terminate => self.session_key.is_some(),
        }
    }

    /// Whether `action`, chosen on `listed`, still acts on what the person saw: the same session, and for a cancel the
    /// same statement.
    pub fn is_still(&self, listed: &Self, action: ProcessAction) -> bool {
        let same_session = self.id == listed.id && self.session_key == listed.session_key;
        let same_statement = self.statement_key == listed.statement_key && self.query == listed.query;
        self.takes(action) && same_session && (action == ProcessAction::Terminate || same_statement)
    }
}

/// Cancelling stops the statement and leaves the session open; terminating ends the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessAction {
    Cancel,
    Terminate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessUnsupported(pub ProcessAction);

impl fmt::Display for ProcessUnsupported {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.0 {
            ProcessAction::Cancel => "the engine cannot cancel a session's statement",
            ProcessAction::Terminate => "the engine cannot end a session",
        })
    }
}

impl std::error::Error for ProcessUnsupported {}

/// How one engine lists its sessions and ends one, reached through `SqlDialect::activity`.
pub trait ActivityDialect: Send + Sync + fmt::Debug {
    /// One read that names its columns by `ProcessColumn::alias`, with `session_key` and `statement_key` beside them,
    /// the longest in its state first and the reading session left out. A key the server hides is NULL.
    fn processes_sql(&self) -> String;

    /// In the order an app offers them.
    fn process_actions(&self) -> &'static [ProcessAction];

    /// Names the statement beside the session where the engine takes it, so a cancel cannot reach the next one.
    fn process_action_sql(&self, action: ProcessAction, process: &ServerProcess) -> Result<String, ProcessUnsupported>;

    fn process_activity(&self, state: Option<&str>, command: Option<&str>) -> ProcessActivity;

    /// Whether an action that ran reached its session. `reply` is the first value its statement answered with, for an
    /// engine that says there what another says with an error.
    fn process_action_reached(&self, _reply: Option<&Value>) -> bool {
        true
    }

    /// Whether the server refused an action because its session or its statement was already gone.
    fn process_action_missed(&self, _error: &DriverError) -> bool {
        false
    }

    /// One read of the sessions waiting for a lock, the longest wait first, with a column for each field of `LockWait`
    /// in its order: the blockers' ids joined by commas, and NULL for what the engine does not keep.
    fn lock_waits_sql(&self) -> Option<String> {
        None
    }

    /// One read of a single value, the whole seconds since the server started.
    fn uptime_sql(&self) -> Option<&'static str> {
        None
    }
}

/// A server's sessions as one read found them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessList {
    /// The columns the engine keeps, in the order an app shows them.
    pub columns: Vec<ProcessColumn>,
    pub processes: Vec<ServerProcess>,
}

impl ProcessList {
    /// `None` where the result has no id column, so no row names a session.
    pub fn read(dialect: &dyn ActivityDialect, result: &QueryResult) -> Option<Self> {
        let places = Places::of(&result.columns)?;
        Some(Self {
            columns: ProcessColumn::ALL
                .into_iter()
                .filter(|column| places.of_column(*column).is_some())
                .collect(),
            processes: result
                .rows
                .iter()
                .filter_map(|row| process_at(dialect, &places, row))
                .collect(),
        })
    }
}

struct Places {
    id: usize,
    session_key: Option<usize>,
    statement_key: Option<usize>,
    columns: [Option<usize>; ProcessColumn::ALL.len()],
}

impl Places {
    fn of(columns: &[ResultColumn]) -> Option<Self> {
        let find = |alias: &str| {
            columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(alias))
        };
        Some(Self {
            id: find(ProcessColumn::Id.alias())?,
            session_key: find(SESSION_KEY),
            statement_key: find(STATEMENT_KEY),
            columns: ProcessColumn::ALL.map(|column| find(column.alias())),
        })
    }

    fn of_column(&self, column: ProcessColumn) -> Option<usize> {
        self.columns[column as usize]
    }
}

fn process_at(dialect: &dyn ActivityDialect, places: &Places, row: &[Value]) -> Option<ServerProcess> {
    let text = |place: Option<usize>| place.and_then(|place| text_of(row.get(place)?));
    let column = |column| text(places.of_column(column));
    let integer = |column| places.of_column(column).and_then(|place| integer_of(row.get(place)?));
    let state = column(ProcessColumn::State);
    let command = column(ProcessColumn::Command);
    let open_transactions = integer(ProcessColumn::OpenTransactions);
    let activity = match dialect.process_activity(state.as_deref(), command.as_deref()) {
        ProcessActivity::Idle if open_transactions.is_some_and(|open| open > 0) => ProcessActivity::IdleInTransaction,
        activity => activity,
    };
    Some(ServerProcess {
        id: id_of(row.get(places.id)?)?,
        session_key: text(places.session_key),
        statement_key: text(places.statement_key),
        user: column(ProcessColumn::User),
        database: column(ProcessColumn::Database),
        client: column(ProcessColumn::Client),
        application: column(ProcessColumn::Application),
        activity,
        command,
        state,
        open_transactions,
        seconds: integer(ProcessColumn::Seconds),
        query: column(ProcessColumn::Query),
    })
}

pub(super) fn text_of(value: &Value) -> Option<String> {
    let text = match value {
        Value::Text(text) => text.clone(),
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        _ => return None,
    };
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(super) fn id_of(value: &Value) -> Option<String> {
    match value {
        Value::Int32(integer) => Some(integer.to_string()),
        Value::Int(integer) => Some(integer.to_string()),
        Value::UInt(integer) => Some(integer.to_string()),
        Value::Text(_) | Value::Bytes(_) => text_of(value),
        _ => None,
    }
}

pub(super) fn integer_of(value: &Value) -> Option<i64> {
    match value {
        Value::Int32(integer) => Some(i64::from(*integer)),
        Value::Int(integer) => Some(*integer),
        Value::UInt(integer) => i64::try_from(*integer).ok(),
        Value::Text(text) => text.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::column::ColumnType;

    use super::*;

    #[derive(Debug)]
    struct Plain;

    impl ActivityDialect for Plain {
        fn processes_sql(&self) -> String {
            "LIST".to_owned()
        }

        fn process_actions(&self) -> &'static [ProcessAction] {
            &[ProcessAction::Terminate]
        }

        fn process_action_sql(
            &self,
            action: ProcessAction,
            process: &ServerProcess,
        ) -> Result<String, ProcessUnsupported> {
            match action {
                ProcessAction::Cancel => Err(ProcessUnsupported(action)),
                ProcessAction::Terminate => Ok(format!("END {}", process.id)),
            }
        }

        fn process_activity(&self, state: Option<&str>, _command: Option<&str>) -> ProcessActivity {
            match state {
                Some("active") => ProcessActivity::Running,
                Some("idle") => ProcessActivity::Idle,
                _ => ProcessActivity::Other,
            }
        }
    }

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn result(names: &[&str], rows: Vec<Vec<Value>>) -> QueryResult {
        let columns: Vec<ResultColumn> = names
            .iter()
            .map(|name| ResultColumn::new(*name, ColumnType::untyped_text("text")))
            .collect();
        QueryResult::new(columns, rows)
    }

    fn session(activity: ProcessActivity, key: &str, query: &str) -> ServerProcess {
        ServerProcess {
            session_key: Some(key.to_owned()),
            statement_key: Some("first statement".to_owned()),
            query: Some(query.to_owned()),
            activity,
            ..ServerProcess::new("42")
        }
    }

    #[test]
    fn a_row_is_read_by_the_names_the_statement_gives() {
        let read = result(
            &[
                "PROCESS_ID",
                "session_key",
                "statement_key",
                "user_name",
                "state",
                "seconds",
                "query_text",
            ],
            vec![vec![
                Value::UInt(42),
                text("2026-12-15 app"),
                text("first statement"),
                text("app"),
                text("active"),
                Value::Int(3),
                text("SELECT 1"),
            ]],
        );

        let list = ProcessList::read(&Plain, &read).expect("a list");

        assert_eq!(
            list.columns,
            [
                ProcessColumn::Id,
                ProcessColumn::User,
                ProcessColumn::State,
                ProcessColumn::Seconds,
                ProcessColumn::Query
            ]
        );
        assert_eq!(
            list.processes,
            [ServerProcess {
                user: Some("app".to_owned()),
                state: Some("active".to_owned()),
                seconds: Some(3),
                ..session(ProcessActivity::Running, "2026-12-15 app", "SELECT 1")
            }]
        );
    }

    #[test]
    fn what_the_server_hides_or_leaves_empty_reads_as_absent() {
        let read = result(
            &["process_id", "user_name", "state", "seconds"],
            vec![
                vec![Value::Int(7), text("  "), Value::Null, Value::Null],
                vec![Value::Null, text("app"), text("idle"), Value::Int(1)],
            ],
        );

        let list = ProcessList::read(&Plain, &read).expect("a list");

        assert_eq!(list.processes.len(), 1, "a row with no id names no session");
        assert_eq!(list.processes[0].user, None);
        assert_eq!(list.processes[0].seconds, None);
        assert_eq!(list.processes[0].activity, ProcessActivity::Other);
    }

    #[test]
    fn an_idle_session_the_server_counts_a_transaction_on_holds_it() {
        let read = result(
            &["process_id", "state", "open_transactions"],
            vec![
                vec![Value::Int(7), text("idle"), Value::Int32(1)],
                vec![Value::Int(8), text("idle"), Value::Int32(0)],
                vec![Value::Int(9), text("active"), Value::Int32(2)],
            ],
        );

        let list = ProcessList::read(&Plain, &read).expect("a list");

        assert_eq!(
            list.processes
                .iter()
                .map(|process| (process.open_transactions, process.activity))
                .collect::<Vec<_>>(),
            [
                (Some(1), ProcessActivity::IdleInTransaction),
                (Some(0), ProcessActivity::Idle),
                (Some(2), ProcessActivity::Running)
            ]
        );
    }

    #[test]
    fn a_session_id_accepts_integers_text_and_bytes_and_rejects_empty_or_other_values() {
        assert_eq!(id_of(&Value::Int32(7)).as_deref(), Some("7"));
        assert_eq!(id_of(&Value::Int(42)).as_deref(), Some("42"));
        assert_eq!(id_of(&Value::UInt(99)).as_deref(), Some("99"));
        assert_eq!(id_of(&text(" 18f40a2b ")).as_deref(), Some("18f40a2b"));
        assert_eq!(id_of(&Value::Bytes(b"deadbeef".to_vec())).as_deref(), Some("deadbeef"));
        assert_eq!(id_of(&Value::Null), None);
        assert_eq!(id_of(&text("   ")), None);
        assert_eq!(id_of(&Value::Float64(1.5)), None);
        assert_eq!(id_of(&Value::Bool(true)), None);
    }

    #[test]
    fn a_result_with_no_id_is_no_list() {
        assert_eq!(ProcessList::read(&Plain, &result(&["query_text"], vec![])), None);
    }

    #[test]
    fn every_column_keeps_its_place_in_the_list() {
        for (place, column) in ProcessColumn::ALL.into_iter().enumerate() {
            assert_eq!(column as usize, place, "{column:?}");
        }
    }

    #[test]
    fn a_session_running_nothing_takes_no_cancel() {
        let takes = |activity| session(activity, "a", "q").takes(ProcessAction::Cancel);

        assert!(takes(ProcessActivity::Running));
        assert!(takes(ProcessActivity::Waiting));
        assert!(takes(ProcessActivity::Other), "a hidden state may be a running one");
        assert!(!takes(ProcessActivity::Idle));
        assert!(!takes(ProcessActivity::IdleInTransaction));
        assert!(session(ProcessActivity::Idle, "a", "q").takes(ProcessAction::Terminate));
    }

    #[test]
    fn a_reused_id_is_another_session() {
        let listed = session(ProcessActivity::Running, "first", "SELECT 1");
        let later = session(ProcessActivity::Running, "second", "SELECT 1");

        assert!(!later.is_still(&listed, ProcessAction::Terminate));
        assert!(!later.is_still(&listed, ProcessAction::Cancel));
        assert!(listed.is_still(&listed, ProcessAction::Cancel));
    }

    #[test]
    fn a_cancel_is_for_the_statement_listed_and_a_terminate_for_the_session() {
        let listed = session(ProcessActivity::Running, "first", "SELECT 1");
        let moved_on = session(ProcessActivity::Running, "first", "SELECT 2");
        let ran_again = ServerProcess {
            statement_key: Some("second statement".to_owned()),
            ..listed.clone()
        };
        let finished = session(ProcessActivity::Idle, "first", "SELECT 1");

        for now in [moved_on, ran_again, finished] {
            assert!(!now.is_still(&listed, ProcessAction::Cancel), "{now:?}");
            assert!(now.is_still(&listed, ProcessAction::Terminate), "{now:?}");
        }
    }

    #[test]
    fn a_session_the_server_hides_the_identity_of_takes_no_action() {
        let hidden = ServerProcess {
            session_key: None,
            statement_key: None,
            ..session(ProcessActivity::Other, "", "<insufficient privilege>")
        };

        for action in [ProcessAction::Cancel, ProcessAction::Terminate] {
            assert!(!hidden.takes(action), "{action:?}");
            assert!(!hidden.is_still(&hidden, action), "{action:?}");
        }
    }
}
