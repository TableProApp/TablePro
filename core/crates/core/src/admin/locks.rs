use crate::query_result::QueryResult;
use crate::value::Value;

use super::processes::{integer_of, text_of};

/// A session held up by a lock another one has, from a row of `ActivityDialect::lock_waits_sql`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockWait {
    /// The waiting session, as `ServerProcess::id` names it.
    pub id: i64,
    /// The sessions it waits for, which can be waiting themselves. 0 is a prepared transaction, which has no session.
    pub blocked_by: Vec<i64>,
    /// The table, absent where the wait is for no table or for one in another database.
    pub relation: Option<String>,
    pub lock_type: Option<String>,
    pub mode: Option<String>,
    /// How long it has waited.
    pub seconds: Option<i64>,
    pub user: Option<String>,
    pub database: Option<String>,
    pub query: Option<String>,
}

impl LockWait {
    pub fn read(result: &QueryResult) -> Vec<Self> {
        result.rows.iter().filter_map(|row| Self::of_row(row)).collect()
    }

    fn of_row(row: &[Value]) -> Option<Self> {
        let [
            id,
            blocked_by,
            relation,
            lock_type,
            mode,
            seconds,
            user,
            database,
            query,
        ] = row
        else {
            return None;
        };
        let mut blockers: Vec<i64> = text_of(blocked_by)
            .iter()
            .flat_map(|listed| listed.split(','))
            .filter_map(|id| id.parse().ok())
            .collect();
        // Parallel workers of one query can name a blocker once each.
        blockers.sort_unstable();
        blockers.dedup();
        Some(Self {
            id: integer_of(id)?,
            blocked_by: blockers,
            relation: text_of(relation),
            lock_type: text_of(lock_type),
            mode: text_of(mode),
            seconds: integer_of(seconds),
            user: text_of(user),
            database: text_of(database),
            query: text_of(query),
        })
    }
}

/// The seconds `ActivityDialect::uptime_sql` answered with.
pub fn uptime_seconds(result: &QueryResult) -> Option<i64> {
    integer_of(result.cell(0, 0)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    #[test]
    fn a_wait_names_each_blocker_once() {
        let row = vec![
            Value::Int32(10),
            text("34,12,34,0"),
            text("orders"),
            text("relation"),
            text("AccessExclusiveLock"),
            Value::Null,
            text("app"),
            text("shop"),
            text("ALTER TABLE orders ADD note text"),
        ];

        let waits = LockWait::read(&QueryResult::new(Vec::new(), vec![row]));

        assert_eq!(waits.len(), 1);
        assert_eq!(waits[0].id, 10);
        assert_eq!(waits[0].blocked_by, [0, 12, 34]);
        assert_eq!(waits[0].seconds, None);
        assert_eq!(waits[0].query.as_deref(), Some("ALTER TABLE orders ADD note text"));
    }

    #[test]
    fn a_blocker_that_just_let_go_leaves_none() {
        let mut row = vec![Value::Null; 9];
        row[0] = Value::Int(10);
        row[1] = text("");

        assert_eq!(
            LockWait::read(&QueryResult::new(Vec::new(), vec![row]))[0].blocked_by,
            []
        );
    }
}
