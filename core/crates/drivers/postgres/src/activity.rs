//! PostgreSQL's sessions from `pg_stat_activity`, and CockroachDB's from `SHOW CLUSTER SESSIONS`.

use tablepro_core::admin::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessUnsupported, QUERY_TEXT_LIMIT, ServerProcess,
};
use tablepro_core::{DriverError, Value};

use crate::dialect::PgDialect;

/// The release that gave `pg_locks` its `waitstart`.
const RELEASE_14: u32 = 140_000;

/// A timestamp column as text that reads the same whatever the connection's time zone and date style.
fn microseconds(column: &str) -> String {
    format!("(EXTRACT(EPOCH FROM {column}) OPERATOR(pg_catalog.*) 1000000)::pg_catalog.int8::pg_catalog.text")
}

/// CockroachDB session and query ids are hexadecimal strings (32 chars in v26.4).
fn is_cockroach_hex_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl ActivityDialect for PgDialect {
    // Every name is qualified, since the connection's search_path can put a schema before pg_catalog. A login without
    // pg_read_all_stats reads another account's row with all but its ids and names null, backend_type included, so that
    // row is kept as a session whose details the server hides. Its two keys are null with them. The server's own processes
    // have no user and a physical replica no database, which are all that tell them from a client there.
    fn processes_sql(&self) -> String {
        if self.is_cockroach() {
            return format!(
                "SELECT s.session_id AS process_id, \
                 s.session_id AS session_key, \
                 q.query_id AS statement_key, \
                 s.user_name, \
                 s.client_address AS client, \
                 s.application_name AS application, \
                 s.status AS state, \
                 EXTRACT(EPOCH FROM (clock_timestamp() - COALESCE(s.active_query_start, s.session_start)))::int8 AS seconds, \
                 left(COALESCE(NULLIF(s.active_queries, ''), s.last_active_query), {QUERY_TEXT_LIMIT}) AS query_text \
                 FROM [SHOW CLUSTER SESSIONS] AS s \
                 LEFT JOIN ( \
                     SELECT DISTINCT ON (session_id) session_id, query_id \
                     FROM [SHOW CLUSTER STATEMENTS] \
                     ORDER BY session_id, start, query_id \
                 ) AS q ON q.session_id = s.session_id \
                 WHERE s.session_id <> (SELECT session_id FROM [SHOW session_id]) \
                 ORDER BY COALESCE(s.active_query_start, s.session_start) NULLS LAST, s.session_id"
            );
        }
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
        if self.is_cockroach() {
            return match action {
                ProcessAction::Cancel => {
                    let query_id = process
                        .statement_key
                        .as_deref()
                        .filter(|id| is_cockroach_hex_id(id))
                        .ok_or(ProcessUnsupported(action))?;
                    Ok(format!("CANCEL QUERY '{query_id}'"))
                }
                ProcessAction::Terminate => {
                    if !is_cockroach_hex_id(&process.id) {
                        return Err(ProcessUnsupported(action));
                    }
                    Ok(format!("CANCEL SESSION '{}'", process.id))
                }
            };
        }
        let pid: i64 = process.id.parse().map_err(|_| ProcessUnsupported(action))?;
        let function = match action {
            ProcessAction::Cancel => "pg_cancel_backend",
            ProcessAction::Terminate => "pg_terminate_backend",
        };
        Ok(format!("SELECT pg_catalog.{function}({pid})"))
    }

    fn process_activity(&self, state: Option<&str>, _command: Option<&str>) -> ProcessActivity {
        match state.map(str::to_ascii_lowercase).as_deref() {
            Some("active" | "fastpath function call") => ProcessActivity::Running,
            Some("idle") => ProcessActivity::Idle,
            Some("idle in transaction" | "idle in transaction (aborted)") => ProcessActivity::IdleInTransaction,
            _ => ProcessActivity::Other,
        }
    }

    // CockroachDB's CANCEL SESSION/QUERY return zero rows (command tag only), so absence of a reply means success.
    // On PostgreSQL, a pid with no backend is a WARNING and a false answer, never an error.
    fn process_action_reached(&self, reply: Option<&Value>) -> bool {
        if self.is_cockroach() {
            return true;
        }
        match reply {
            Some(Value::Bool(reached)) => *reached,
            Some(Value::Text(text)) => text == "t",
            _ => false,
        }
    }

    fn process_action_missed(&self, error: &DriverError) -> bool {
        if !self.is_cockroach() {
            return false;
        }
        let DriverError::Server(diagnostics) = error else {
            return false;
        };
        let message = diagnostics.message.to_ascii_lowercase();
        (message.starts_with("could not cancel session ") || message.starts_with("could not cancel query "))
            && (message.contains(": session id ") || message.contains(": query id "))
            && message.ends_with(" not found")
    }

    // `pg_blocking_pids` briefly holds up every lock of the server, so it is asked only for the sessions that wait. A
    // shared table has database 0, and a table of another database has no name here.
    fn lock_waits_sql(&self) -> Option<String> {
        if self.is_cockroach() {
            return None;
        }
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
        if self.is_cockroach() {
            return None;
        }
        Some(
            "SELECT EXTRACT(EPOCH FROM (pg_catalog.clock_timestamp() OPERATOR(pg_catalog.-) \
             pg_catalog.pg_postmaster_start_time()))::pg_catalog.int8",
        )
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::{ServerDiagnostics, ServerInfo};

    use super::*;

    fn cockroach() -> PgDialect {
        PgDialect::new(&ServerInfo::new("CockroachDB", "CockroachDB CCL v26.4.3", 26, 4, 3))
    }

    fn dialect() -> PgDialect {
        PgDialect::new(&ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0))
    }

    #[test]
    fn cockroachdb_lists_cluster_sessions_without_lock_waits_or_uptime() {
        use tablepro_core::dialect::SqlDialect;

        let cockroach = cockroach();
        assert!(SqlDialect::activity(&cockroach).is_some());
        assert!(SqlDialect::activity(&dialect()).is_some());

        let sql = cockroach.processes_sql();
        assert!(sql.contains("FROM [SHOW CLUSTER SESSIONS] AS s"), "{sql}");
        assert!(sql.contains("FROM [SHOW CLUSTER STATEMENTS]"), "{sql}");
        assert!(
            sql.contains("WHERE s.session_id <> (SELECT session_id FROM [SHOW session_id])"),
            "{sql}"
        );
        assert_eq!(
            cockroach.process_actions(),
            &[ProcessAction::Cancel, ProcessAction::Terminate]
        );
        assert_eq!(cockroach.lock_waits_sql(), None);
        assert_eq!(cockroach.uptime_sql(), None);
    }

    #[test]
    fn cockroachdb_builds_cancel_and_terminate_sql_for_hex_ids_only() {
        let cockroach = cockroach();
        let session_id = "18f40a2b3c4d5e6f708192a3b4c5d6e7";
        let query_id = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
        let process = ServerProcess {
            session_key: Some(session_id.to_owned()),
            statement_key: Some(query_id.to_owned()),
            ..ServerProcess::new(session_id)
        };

        assert_eq!(
            cockroach.process_action_sql(ProcessAction::Cancel, &process).as_deref(),
            Ok(format!("CANCEL QUERY '{query_id}'").as_str())
        );
        assert_eq!(
            cockroach
                .process_action_sql(ProcessAction::Terminate, &process)
                .as_deref(),
            Ok(format!("CANCEL SESSION '{session_id}'").as_str())
        );

        let missing_query = ServerProcess::new(session_id);
        assert_eq!(
            cockroach.process_action_sql(ProcessAction::Cancel, &missing_query),
            Err(ProcessUnsupported(ProcessAction::Cancel))
        );

        let too_long = "a".repeat(65);
        for bad in ["", "18f4'; DROP TABLE users; --", "xyz123", too_long.as_str()] {
            let bad_process = ServerProcess {
                statement_key: Some(bad.to_owned()),
                ..ServerProcess::new(bad)
            };
            assert_eq!(
                cockroach.process_action_sql(ProcessAction::Cancel, &bad_process),
                Err(ProcessUnsupported(ProcessAction::Cancel)),
                "cancel should reject {bad:?}"
            );
            assert_eq!(
                cockroach.process_action_sql(ProcessAction::Terminate, &bad_process),
                Err(ProcessUnsupported(ProcessAction::Terminate)),
                "terminate should reject {bad:?}"
            );
        }
    }

    #[test]
    fn cockroachdb_handles_uppercase_states_and_zero_row_replies() {
        let cockroach = cockroach();
        assert_eq!(
            cockroach.process_activity(Some("ACTIVE"), None),
            ProcessActivity::Running
        );
        assert_eq!(cockroach.process_activity(Some("IDLE"), None), ProcessActivity::Idle);
        assert_eq!(
            cockroach.process_activity(Some("IDLE IN TRANSACTION"), None),
            ProcessActivity::IdleInTransaction
        );
        assert_eq!(
            cockroach.process_activity(Some("idle in transaction (aborted)"), None),
            ProcessActivity::IdleInTransaction
        );
        assert_eq!(cockroach.process_activity(None, None), ProcessActivity::Other);
        assert!(cockroach.process_action_reached(None));
        assert!(cockroach.process_action_reached(Some(&Value::Bool(false))));
    }

    #[test]
    fn cockroachdb_recognizes_missing_session_and_query_errors() {
        let cockroach = cockroach();
        let server_error = |message: &str| DriverError::Server(Box::new(ServerDiagnostics::new(None, message)));

        assert!(cockroach.process_action_missed(&server_error(
            "could not cancel session 18f40a2b: session ID 18f40a2b not found"
        )));
        assert!(cockroach.process_action_missed(&server_error(
            "could not cancel query 18f40a2b: query ID 18f40a2b not found"
        )));
        assert!(!cockroach.process_action_missed(&server_error("permission denied")));
        assert!(!cockroach.process_action_missed(&DriverError::Protocol("not found".to_owned())));
        assert!(!dialect().process_action_missed(&server_error(
            "could not cancel session 18f40a2b: session ID 18f40a2b not found"
        )));
    }

    #[test]
    fn an_action_calls_the_engine_s_own_function() {
        let sql = |action| {
            dialect()
                .process_action_sql(action, &ServerProcess::new("42"))
                .expect("a statement")
        };

        assert_eq!(sql(ProcessAction::Cancel), "SELECT pg_catalog.pg_cancel_backend(42)");
        assert_eq!(
            sql(ProcessAction::Terminate),
            "SELECT pg_catalog.pg_terminate_backend(42)"
        );
        for bad in ["", "42; DROP TABLE users", "18f40a2b"] {
            for action in [ProcessAction::Cancel, ProcessAction::Terminate] {
                assert_eq!(
                    dialect().process_action_sql(action, &ServerProcess::new(bad)),
                    Err(ProcessUnsupported(action)),
                    "{action:?} {bad:?}"
                );
            }
        }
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
