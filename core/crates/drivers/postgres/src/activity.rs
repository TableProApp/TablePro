//! PostgreSQL's sessions, from `pg_stat_activity`.

use tablepro_core::Value;
use tablepro_core::admin::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessUnsupported, QUERY_TEXT_LIMIT, ServerProcess,
};

use crate::dialect::PgDialect;

/// The release that gave `pg_locks` its `waitstart`.
const RELEASE_14: u32 = 140_000;

/// A timestamp column as text that reads the same whatever the connection's time zone and date style.
fn microseconds(column: &str) -> String {
    format!("(EXTRACT(EPOCH FROM {column}) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8::pg_catalog.text")
}

impl ActivityDialect for PgDialect {
    // Every name is qualified, since the connection's search_path can put a schema before pg_catalog. A login without
    // pg_read_all_stats reads another account's row with all but its ids and names null, backend_type included, so that
    // row is kept as a session whose details the server hides. Its two keys are null with them. The server's own processes
    // have no user and a physical replica no database, which are all that tell them from a client there.
    fn processes_sql(&self) -> String {
        format!(
            "SELECT pid AS process_id, \
             {session_key} AS session_key, \
             {statement_key} AS statement_key, \
             usename::pg_catalog.text AS user_name, \
             datname::pg_catalog.text AS database_name, \
             pg_catalog.host(client_addr) AS client, \
             application_name AS application, \
             state AS state, \
             EXTRACT(EPOCH FROM (pg_catalog.clock_timestamp() OPERATOR(pg_catalog.-) \
             COALESCE(state_change, backend_start)))::pg_catalog.int8 AS seconds, \
             pg_catalog.\"left\"(query, {QUERY_TEXT_LIMIT}) AS query_text \
             FROM pg_catalog.pg_stat_activity \
             WHERE pid OPERATOR(pg_catalog.<>) pg_catalog.pg_backend_pid() \
             AND (backend_type OPERATOR(pg_catalog.=) 'client backend' \
             OR (backend_type IS NULL AND usename IS NOT NULL AND datname IS NOT NULL)) \
             ORDER BY COALESCE(state_change, backend_start) NULLS LAST, pid",
            session_key = microseconds("backend_start"),
            statement_key = microseconds("query_start"),
        )
    }

    fn process_actions(&self) -> &'static [ProcessAction] {
        &[ProcessAction::Cancel, ProcessAction::Terminate]
    }

    fn process_action_sql(&self, action: ProcessAction, process: &ServerProcess) -> Result<String, ProcessUnsupported> {
        let function = match action {
            ProcessAction::Cancel => "pg_cancel_backend",
            ProcessAction::Terminate => "pg_terminate_backend",
        };
        Ok(format!("SELECT pg_catalog.{function}({})", process.id))
    }

    fn process_activity(&self, state: Option<&str>, _command: Option<&str>) -> ProcessActivity {
        match state {
            Some("active" | "fastpath function call") => ProcessActivity::Running,
            Some("idle") => ProcessActivity::Idle,
            Some("idle in transaction" | "idle in transaction (aborted)") => ProcessActivity::IdleInTransaction,
            _ => ProcessActivity::Other,
        }
    }

    // A pid with no backend is a WARNING and a false answer, never an error.
    fn process_action_reached(&self, reply: Option<&Value>) -> bool {
        match reply {
            Some(Value::Bool(reached)) => *reached,
            Some(Value::Text(text)) => text == "t",
            _ => false,
        }
    }

    // `pg_blocking_pids` briefly holds up every lock of the server, so it is asked only for the sessions that wait. A
    // shared table has database 0, and a table of another database has no name here.
    fn lock_waits_sql(&self) -> Option<String> {
        let (seconds, order) = if self.server_version_num() >= RELEASE_14 {
            let waited = "EXTRACT(EPOCH FROM (pg_catalog.clock_timestamp() OPERATOR(pg_catalog.-) l.waitstart))";
            (waited, "l.waitstart NULLS LAST, l.pid")
        } else {
            ("NULL", "l.pid")
        };
        Some(format!(
            "SELECT l.pid, \
             pg_catalog.array_to_string(pg_catalog.pg_blocking_pids(l.pid), ','), \
             CASE WHEN l.database OPERATOR(pg_catalog.=) 0::pg_catalog.oid OR l.database OPERATOR(pg_catalog.=) \
             (SELECT d.oid FROM pg_catalog.pg_database d \
             WHERE d.datname OPERATOR(pg_catalog.=) pg_catalog.current_database()) \
             THEN l.relation::pg_catalog.regclass::pg_catalog.text END, \
             l.locktype, \
             l.mode, \
             {seconds}::pg_catalog.int8, \
             a.usename::pg_catalog.text, \
             a.datname::pg_catalog.text, \
             pg_catalog.\"left\"(a.query, {QUERY_TEXT_LIMIT}) \
             FROM pg_catalog.pg_locks l \
             LEFT JOIN pg_catalog.pg_stat_activity a ON a.pid OPERATOR(pg_catalog.=) l.pid \
             WHERE NOT l.granted \
             ORDER BY {order}"
        ))
    }

    fn uptime_sql(&self) -> Option<&'static str> {
        Some(
            "SELECT EXTRACT(EPOCH FROM (pg_catalog.clock_timestamp() OPERATOR(pg_catalog.-) \
             pg_catalog.pg_postmaster_start_time()))::pg_catalog.int8",
        )
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerInfo;

    use super::*;

    #[test]
    fn cockroachdb_offers_no_session_list() {
        use tablepro_core::dialect::SqlDialect;

        let cockroach = PgDialect::new(&ServerInfo::new("CockroachDB", "CockroachDB CCL v26.4.3", 26, 4, 3));

        assert!(cockroach.activity().is_none());
        assert!(SqlDialect::activity(&dialect()).is_some());
    }

    fn dialect() -> PgDialect {
        PgDialect::new(&ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0))
    }

    #[test]
    fn an_action_calls_the_engine_s_own_function() {
        let sql = |action| {
            dialect()
                .process_action_sql(action, &ServerProcess::new(42))
                .expect("a statement")
        };

        assert_eq!(sql(ProcessAction::Cancel), "SELECT pg_catalog.pg_cancel_backend(42)");
        assert_eq!(
            sql(ProcessAction::Terminate),
            "SELECT pg_catalog.pg_terminate_backend(42)"
        );
    }

    fn reached(reply: Option<&Value>) -> bool {
        dialect().process_action_reached(reply)
    }

    #[test]
    fn a_false_answer_reached_no_session() {
        assert!(reached(Some(&Value::Text("t".to_owned()))));
        assert!(reached(Some(&Value::Bool(true))));
        assert!(!reached(Some(&Value::Text("f".to_owned()))));
        assert!(!reached(Some(&Value::Bool(false))));
        assert!(!reached(None));
    }

    #[test]
    fn a_state_the_server_hides_is_not_idle() {
        let activity = |state| dialect().process_activity(state, None);

        assert_eq!(activity(Some("active")), ProcessActivity::Running);
        assert_eq!(activity(Some("idle")), ProcessActivity::Idle);
        assert_eq!(
            activity(Some("idle in transaction (aborted)")),
            ProcessActivity::IdleInTransaction
        );
        assert_eq!(activity(None), ProcessActivity::Other);
    }
}
