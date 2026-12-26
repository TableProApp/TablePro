use crate::column::ResultColumn;
use crate::query_result::QueryResult;
use crate::value::Value;

use super::processes::{QUERY_TEXT_LIMIT, integer_of, text_of};

const UPTIME_SECONDS: &str = "uptime_seconds";

/// What a lock list says about a lock, under the name its statement gives the column.
/// A statement leaves out what its engine does not keep, and an app shows no column for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockColumn {
    Pid,
    BlockingPids,
    Relation,
    LockType,
    Mode,
    Granted,
    WaitSeconds,
    User,
    Database,
    Query,
}

impl LockColumn {
    pub const ALL: [Self; 10] = [
        Self::Pid,
        Self::BlockingPids,
        Self::Relation,
        Self::LockType,
        Self::Mode,
        Self::Granted,
        Self::WaitSeconds,
        Self::User,
        Self::Database,
        Self::Query,
    ];

    pub fn alias(self) -> &'static str {
        match self {
            Self::Pid => "pid",
            Self::BlockingPids => "blocking_pids",
            Self::Relation => "relation",
            Self::LockType => "lock_type",
            Self::Mode => "mode",
            Self::Granted => "granted",
            Self::WaitSeconds => "wait_seconds",
            Self::User => "user_name",
            Self::Database => "database_name",
            Self::Query => "query_text",
        }
    }
}

/// One lock held or waited on by a server session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerLock {
    pub pid: i64,
    pub blocking_pids: Vec<i64>,
    pub relation: Option<String>,
    pub lock_type: Option<String>,
    pub mode: Option<String>,
    pub granted: bool,
    pub wait_seconds: Option<i64>,
    pub user: Option<String>,
    pub database: Option<String>,
    pub query: Option<String>,
}

/// Waiting locks and their blocking roots as one read found them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockList {
    pub columns: Vec<LockColumn>,
    pub locks: Vec<ServerLock>,
}

impl LockList {
    /// `None` where the result has no `pid` column, so no row names a lock holder or waiter.
    pub fn read(result: &QueryResult) -> Option<Self> {
        let places = Places::of(&result.columns)?;
        Some(Self {
            columns: LockColumn::ALL
                .into_iter()
                .filter(|column| places.of_column(*column).is_some())
                .collect(),
            locks: result.rows.iter().filter_map(|row| lock_at(&places, row)).collect(),
        })
    }
}

/// Read the server uptime in seconds from row 0's `uptime_seconds` column.
pub fn read_uptime_seconds(result: &QueryResult) -> Option<i64> {
    let column = result
        .columns
        .iter()
        .position(|column| column.name.eq_ignore_ascii_case(UPTIME_SECONDS))?;
    integer_of(result.cell(0, column)?)
}

struct Places {
    pid: usize,
    columns: [Option<usize>; LockColumn::ALL.len()],
}

impl Places {
    fn of(columns: &[ResultColumn]) -> Option<Self> {
        let find = |alias: &str| {
            columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(alias))
        };
        Some(Self {
            pid: find(LockColumn::Pid.alias())?,
            columns: LockColumn::ALL.map(|column| find(column.alias())),
        })
    }

    fn of_column(&self, column: LockColumn) -> Option<usize> {
        self.columns[column as usize]
    }
}

fn lock_at(places: &Places, row: &[Value]) -> Option<ServerLock> {
    let cell = |column: LockColumn| places.of_column(column).and_then(|place| row.get(place));
    let text = |column: LockColumn| cell(column).and_then(text_of);
    let integer = |column: LockColumn| cell(column).and_then(integer_of);
    Some(ServerLock {
        pid: integer_of(row.get(places.pid)?)?,
        blocking_pids: cell(LockColumn::BlockingPids).map(blocking_pids_of).unwrap_or_default(),
        relation: text(LockColumn::Relation),
        lock_type: text(LockColumn::LockType),
        mode: text(LockColumn::Mode),
        granted: cell(LockColumn::Granted).is_some_and(bool_of),
        wait_seconds: integer(LockColumn::WaitSeconds),
        user: text(LockColumn::User),
        database: text(LockColumn::Database),
        query: cell(LockColumn::Query).and_then(query_text),
    })
}

fn blocking_pids_of(value: &Value) -> Vec<i64> {
    match value {
        Value::Array(items) => items.iter().filter_map(integer_of).collect(),
        Value::Text(text) => parse_pid_list(text),
        Value::Bytes(bytes) => parse_pid_list(&String::from_utf8_lossy(bytes)),
        _ => Vec::new(),
    }
}

// Accepts comma-separated text or PostgreSQL braced array text so the parser stays engine-agnostic.
fn parse_pid_list(raw: &str) -> Vec<i64> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(trimmed);
    inner
        .split(',')
        .filter_map(|part| part.trim().parse::<i64>().ok())
        .collect()
}

fn bool_of(value: &Value) -> bool {
    match value {
        Value::Bool(granted) => *granted,
        Value::Int32(1) | Value::Int(1) | Value::UInt(1) => true,
        Value::Text(text) => matches!(text.trim().to_ascii_lowercase().as_str(), "t" | "true" | "1"),
        _ => false,
    }
}

fn query_text(value: &Value) -> Option<String> {
    let text = text_of(value)?;
    match text.char_indices().nth(QUERY_TEXT_LIMIT) {
        Some((end, _)) => Some(text[..end].to_owned()),
        None => Some(text),
    }
}

#[cfg(test)]
mod tests {
    use crate::column::ColumnType;

    use super::*;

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

    #[test]
    fn reads_locks_with_comma_and_braced_blocking_pids() {
        let read = result(
            &[
                "PID",
                "blocking_pids",
                "relation",
                "lock_type",
                "mode",
                "granted",
                "wait_seconds",
                "user_name",
                "database_name",
                "query_text",
            ],
            vec![
                vec![
                    Value::Int(10),
                    text(" 12, , bad, 34 "),
                    text("public.orders"),
                    text("relation"),
                    text("AccessExclusiveLock"),
                    Value::Bool(false),
                    Value::Int(7),
                    text("app"),
                    text("shop"),
                    text("ALTER TABLE orders ADD COLUMN note text"),
                ],
                vec![
                    Value::Int(12),
                    text("{ 40, 41 , }"),
                    Value::Null,
                    text("transactionid"),
                    text("ExclusiveLock"),
                    text("t"),
                    Value::Null,
                    text("worker"),
                    text("shop"),
                    text("   "),
                ],
                vec![
                    Value::Int(40),
                    text("{}"),
                    Value::Null,
                    text("relation"),
                    text("RowExclusiveLock"),
                    text("TRUE"),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
                vec![
                    Value::Int(41),
                    Value::Null,
                    Value::Null,
                    text("tuple"),
                    text("ExclusiveLock"),
                    text("1"),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
                vec![
                    Value::Int(42),
                    Value::Array(vec![Value::Int(99), Value::Null]),
                    Value::Null,
                    text("advisory"),
                    text("ShareLock"),
                    text("f"),
                    Value::Int32(2),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
            ],
        );

        let list = LockList::read(&read).expect("a lock list");

        assert_eq!(list.columns, LockColumn::ALL);
        assert_eq!(list.locks.len(), 5);
        assert_eq!(list.locks[0].pid, 10);
        assert_eq!(list.locks[0].blocking_pids, [12, 34]);
        assert!(!list.locks[0].granted);
        assert_eq!(list.locks[0].wait_seconds, Some(7));
        assert_eq!(list.locks[0].relation.as_deref(), Some("public.orders"));
        assert_eq!(list.locks[0].user.as_deref(), Some("app"));
        assert_eq!(list.locks[0].database.as_deref(), Some("shop"));

        assert_eq!(list.locks[1].blocking_pids, [40, 41]);
        assert!(list.locks[1].granted);
        assert_eq!(list.locks[1].query, None);

        assert_eq!(list.locks[2].blocking_pids, Vec::<i64>::new());
        assert!(list.locks[2].granted);

        assert_eq!(list.locks[3].blocking_pids, Vec::<i64>::new());
        assert!(list.locks[3].granted);

        assert_eq!(list.locks[4].blocking_pids, [99]);
        assert!(!list.locks[4].granted);
        assert_eq!(list.locks[4].wait_seconds, Some(2));
    }

    #[test]
    fn missing_pid_column_returns_none() {
        let read = result(&["blocking_pids", "mode"], vec![vec![text("1"), text("ShareLock")]]);

        assert_eq!(LockList::read(&read), None);
    }

    #[test]
    fn drops_rows_without_a_valid_pid_and_truncates_long_queries() {
        let long_query = "é".repeat(QUERY_TEXT_LIMIT + 50);
        let read = result(
            &["pid", "query_text"],
            vec![
                vec![Value::Null, text("SELECT 1")],
                vec![Value::Int(5), Value::Text(long_query)],
            ],
        );

        let list = LockList::read(&read).expect("a lock list");

        assert_eq!(list.columns, [LockColumn::Pid, LockColumn::Query]);
        assert_eq!(list.locks.len(), 1);
        assert_eq!(list.locks[0].pid, 5);
        let query = list.locks[0].query.as_deref().expect("truncated query");
        assert_eq!(query.chars().count(), QUERY_TEXT_LIMIT);
    }

    #[test]
    fn every_lock_column_keeps_its_place_in_the_list() {
        for (place, column) in LockColumn::ALL.into_iter().enumerate() {
            assert_eq!(column as usize, place, "{column:?}");
        }
    }

    #[test]
    fn reads_uptime_seconds_from_first_row() {
        let from_int = result(&["UPTIME_SECONDS"], vec![vec![Value::Int(3600)]]);
        assert_eq!(read_uptime_seconds(&from_int), Some(3600));

        let from_text = result(&["uptime_seconds"], vec![vec![text(" 86400 ")]]);
        assert_eq!(read_uptime_seconds(&from_text), Some(86_400));

        let empty = result(&["uptime_seconds"], vec![]);
        assert_eq!(read_uptime_seconds(&empty), None);

        let missing_col = result(&["other"], vec![vec![Value::Int(42)]]);
        assert_eq!(read_uptime_seconds(&missing_col), None);

        let null_value = result(&["uptime_seconds"], vec![vec![Value::Null]]);
        assert_eq!(read_uptime_seconds(&null_value), None);
    }
}
