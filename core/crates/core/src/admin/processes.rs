//! One server session as the app lists it, and the two things the app may
//! ask the server to do to one.

use std::fmt;

use crate::ResultBatch;
use crate::column::ResultColumn;
use crate::value::Value;

/// The column names an engine's process list aliases, so one reader maps
/// every engine's rows.
pub const PROCESS_ID: &str = "process_id";
pub const PROCESS_USER: &str = "user_name";
pub const PROCESS_DATABASE: &str = "database_name";
pub const PROCESS_CLIENT: &str = "client";
pub const PROCESS_STATE: &str = "state";
pub const PROCESS_COMMAND: &str = "command";
pub const PROCESS_SECONDS: &str = "seconds";
pub const PROCESS_QUERY: &str = "query_text";

/// The longest query text one row carries. A session can hold a generated
/// statement far larger than any list shows, and the whole of it would
/// travel through the FFI on every refresh.
pub const QUERY_TEXT_LIMIT: usize = 2000;

/// A session the server holds. Only the id is guaranteed: a server that
/// hides another account's session hides most of the rest of its row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerProcess {
    /// The engine's own handle: PostgreSQL's pid, MySQL's connection id,
    /// SQL Server's session id.
    pub id: i64,
    pub user: Option<String>,
    pub database: Option<String>,
    /// Where the client connected from, as the engine words it.
    pub client: Option<String>,
    /// What the session is doing now, as the engine names its states.
    pub state: Option<String>,
    /// The engine's own word for the running request: MySQL's `Query` and
    /// `Sleep`, SQL Server's `SELECT` and `BACKUP`.
    pub command: Option<String>,
    /// How long the session has held its state, where the engine reports it.
    pub seconds: Option<i64>,
    /// The statement it runs or last ran, empty where the server hides it.
    pub query: Option<String>,
}

/// What the app may ask the server to do to a session. Cancelling stops
/// the running statement and leaves the session open; terminating ends
/// the session itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessAction {
    Cancel,
    Terminate,
}

impl ProcessAction {
    pub fn word(self) -> &'static str {
        match self {
            Self::Cancel => "cancel",
            Self::Terminate => "terminate",
        }
    }
}

/// Why an engine has no statement for an action. A process id is a number
/// the server's own list returned, so no row can spell anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessError {
    Unsupported(ProcessAction),
}

impl fmt::Display for ProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(action) => write!(formatter, "the engine cannot {} a session", action.word()),
        }
    }
}

impl std::error::Error for ProcessError {}

/// How one engine lists its sessions and ends one. Reached through
/// `SqlDialect::activity`, which is `None` for an engine whose sessions
/// the app does not show.
///
/// The statement aliases the columns named above, and every column but
/// `process_id` may be missing: a server that hides another account's
/// session answers nulls, which read as absent values.
pub trait ActivityDialect: Send + Sync + std::fmt::Debug {
    /// The statement that lists the server's sessions. `None` where this
    /// connection may not read a list at all.
    fn processes_sql(&self) -> Option<String>;

    /// The actions this engine takes, in the order the app offers them.
    fn process_actions(&self) -> &'static [ProcessAction] {
        &[]
    }

    /// The statement that runs one action on one session id.
    fn process_statement(&self, action: ProcessAction, _id: i64) -> Result<String, ProcessError> {
        Err(ProcessError::Unsupported(action))
    }
}

/// Where each column of a process list sits in one result set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessColumns {
    id: usize,
    user: Option<usize>,
    database: Option<usize>,
    client: Option<usize>,
    state: Option<usize>,
    command: Option<usize>,
    seconds: Option<usize>,
    query: Option<usize>,
}

impl ProcessColumns {
    /// The positions of the columns a result set started with, `None`
    /// where it carries no process id, since such a row names no session
    /// the app could end.
    pub fn of(columns: &[ResultColumn]) -> Option<Self> {
        let find = |named: &str| {
            columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(named))
        };
        Some(Self {
            id: find(PROCESS_ID)?,
            user: find(PROCESS_USER),
            database: find(PROCESS_DATABASE),
            client: find(PROCESS_CLIENT),
            state: find(PROCESS_STATE),
            command: find(PROCESS_COMMAND),
            seconds: find(PROCESS_SECONDS),
            query: find(PROCESS_QUERY),
        })
    }
}

/// One row of a process list, `None` where the row carries no id or none
/// that reads as one.
pub fn process_at(batch: &ResultBatch, row: usize, columns: &ProcessColumns) -> Option<ServerProcess> {
    let id = integer_of(&batch.value(row, columns.id))?;
    Some(ServerProcess {
        id,
        user: optional_text(&batch, row, columns.user),
        database: optional_text(&batch, row, columns.database),
        client: optional_text(&batch, row, columns.client),
        state: optional_text(&batch, row, columns.state),
        command: optional_text(&batch, row, columns.command),
        seconds: columns.seconds.and_then(|at| integer_of(&batch.value(row, at))),
        query: optional_text(&batch, row, columns.query).map(|text| truncate(text, QUERY_TEXT_LIMIT)),
    })
}

fn optional_text(batch: &ResultBatch, row: usize, column: Option<usize>) -> Option<String> {
    column
        .map(|at| batch.value(row, at))
        .and_then(|value| text_of(&value))
        .filter(|text| !text.is_empty())
}

fn truncate(mut text: String, limit: usize) -> String {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
        _ => None,
    }
}

fn integer_of(value: &Value) -> Option<i64> {
    match value {
        Value::Int32(int) => Some(i64::from(*int)),
        Value::Int(int) => Some(*int),
        Value::UInt(int) => i64::try_from(*int).ok(),
        Value::WideInt(wide) => wide.to_i128().and_then(|wide| i64::try_from(wide).ok()),
        Value::Text(text) => text.trim().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::column::ColumnType;

    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn columns(names: &[&str]) -> Vec<ResultColumn> {
        names
            .iter()
            .map(|name| ResultColumn::new(*name, ColumnType::untyped_text("text")))
            .collect()
    }

    fn row(values: Vec<Value>) -> ResultBatch {
        ResultBatch::from_rows(vec![values])
    }

    const ALL: [&str; 8] = [
        PROCESS_ID,
        PROCESS_USER,
        PROCESS_DATABASE,
        PROCESS_CLIENT,
        PROCESS_STATE,
        PROCESS_COMMAND,
        PROCESS_SECONDS,
        PROCESS_QUERY,
    ];

    #[test]
    fn a_row_maps_by_the_names_the_statement_aliases() {
        let columns = ProcessColumns::of(&columns(&ALL)).expect("every column");
        let batch = row(vec![
            Value::Int(42),
            text("app"),
            text("shop"),
            text("10.0.0.7"),
            text("active"),
            text("SELECT"),
            Value::Int(3),
            text("SELECT * FROM orders"),
        ]);

        assert_eq!(
            process_at(&batch, 0, &columns),
            Some(ServerProcess {
                id: 42,
                user: Some("app".to_owned()),
                database: Some("shop".to_owned()),
                client: Some("10.0.0.7".to_owned()),
                state: Some("active".to_owned()),
                command: Some("SELECT".to_owned()),
                seconds: Some(3),
                query: Some("SELECT * FROM orders".to_owned()),
            })
        );
    }

    #[test]
    fn a_missing_optional_column_reads_as_absent() {
        let columns = ProcessColumns::of(&columns(&[PROCESS_ID, PROCESS_QUERY])).expect("id and query");
        let batch = row(vec![Value::UInt(7), Value::Null]);

        assert_eq!(
            process_at(&batch, 0, &columns),
            Some(ServerProcess {
                id: 7,
                user: None,
                database: None,
                client: None,
                state: None,
                command: None,
                seconds: None,
                query: None,
            })
        );
    }

    #[test]
    fn a_list_without_a_process_id_reads_no_rows() {
        assert_eq!(ProcessColumns::of(&columns(&[PROCESS_QUERY])), None);
    }

    #[test]
    fn a_row_without_a_readable_id_is_skipped() {
        let columns = ProcessColumns::of(&columns(&[PROCESS_ID])).expect("id");
        let batch = row(vec![Value::Null]);

        assert_eq!(process_at(&batch, 0, &columns), None);
    }

    #[test]
    fn an_empty_optional_value_reads_as_absent() {
        let columns = ProcessColumns::of(&columns(&[PROCESS_ID, PROCESS_STATE])).expect("id and state");
        let batch = row(vec![Value::Int(1), text("")]);

        assert_eq!(process_at(&batch, 0, &columns).expect("a process").state, None);
    }

    #[test]
    fn a_long_query_is_cut_at_a_character_boundary() {
        let long = "é".repeat(QUERY_TEXT_LIMIT);
        assert_eq!(truncate(long, 5), "éé");
    }

    #[derive(Debug)]
    struct Quiet;

    impl ActivityDialect for Quiet {
        fn processes_sql(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn an_engine_with_no_action_refuses_every_one() {
        let quiet = Quiet;
        assert_eq!(
            quiet.process_statement(ProcessAction::Terminate, 1),
            Err(ProcessError::Unsupported(ProcessAction::Terminate))
        );
        assert!(quiet.process_actions().is_empty());
    }
}
