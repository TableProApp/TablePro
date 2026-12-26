//! PostgreSQL's sessions, from `pg_stat_activity`.

use tablepro_core::Value;
use tablepro_core::admin::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessUnsupported, QUERY_TEXT_LIMIT, ServerProcess,
};

use crate::dialect::PgDialect;

/// PostgreSQL 9.6 added `pg_blocking_pids`. `PgDialect::new` encodes `major * 10_000 + minor`, so 9.6 is `90_006`.
const MIN_LOCKS_VERSION: u32 = 90_006;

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

    // Every relation, function, cast, and operator is pg_catalog-qualified so a custom search_path cannot shadow it.
    // Waiting locks and granted locks held by blocking pids are returned together so blocking chains have roots.
    fn locks_sql(&self) -> Option<String> {
        if self.server_version_num() < MIN_LOCKS_VERSION {
            return None;
        }
        Some(format!(
            "WITH blocker_pids AS (\
             SELECT DISTINCT b.pid \
             FROM (\
             SELECT DISTINCT w.pid \
             FROM pg_catalog.pg_locks AS w \
             WHERE NOT w.granted \
             AND w.pid IS NOT NULL \
             AND w.pid OPERATOR(pg_catalog.<>) pg_catalog.pg_backend_pid()\
             ) AS w \
             CROSS JOIN LATERAL pg_catalog.unnest(pg_catalog.pg_blocking_pids(w.pid)) AS b(pid)\
             ) \
             SELECT l.pid AS pid, \
             pg_catalog.array_to_string(pg_catalog.pg_blocking_pids(l.pid), ',') AS blocking_pids, \
             CASE WHEN l.relation IS NOT NULL \
             AND (l.database IS NULL \
             OR l.database OPERATOR(pg_catalog.=) (\
             SELECT d.oid FROM pg_catalog.pg_database AS d \
             WHERE d.datname OPERATOR(pg_catalog.=) pg_catalog.current_database()\
             )) \
             THEN l.relation::pg_catalog.regclass::pg_catalog.text END AS relation, \
             l.locktype::pg_catalog.text AS lock_type, \
             l.mode::pg_catalog.text AS mode, \
             l.granted AS granted, \
             CASE WHEN NOT l.granted THEN \
             EXTRACT(EPOCH FROM (pg_catalog.clock_timestamp() OPERATOR(pg_catalog.-) \
             COALESCE(a.state_change, a.query_start, a.backend_start)))::pg_catalog.int8 END AS wait_seconds, \
             a.usename::pg_catalog.text AS user_name, \
             a.datname::pg_catalog.text AS database_name, \
             pg_catalog.\"left\"(a.query, {QUERY_TEXT_LIMIT}) AS query_text \
             FROM pg_catalog.pg_locks AS l \
             LEFT JOIN pg_catalog.pg_stat_activity AS a \
             ON a.pid OPERATOR(pg_catalog.=) l.pid \
             WHERE l.pid IS NOT NULL \
             AND l.pid OPERATOR(pg_catalog.<>) pg_catalog.pg_backend_pid() \
             AND (NOT l.granted \
             OR EXISTS (SELECT 1 FROM blocker_pids AS bp WHERE bp.pid OPERATOR(pg_catalog.=) l.pid)) \
             ORDER BY l.granted ASC, wait_seconds DESC NULLS LAST, l.pid ASC"
        ))
    }

    fn server_uptime_sql(&self) -> Option<String> {
        Some(
            "SELECT EXTRACT(EPOCH FROM (pg_catalog.clock_timestamp() OPERATOR(pg_catalog.-) \
             pg_catalog.pg_postmaster_start_time()))::pg_catalog.int8 AS uptime_seconds"
                .to_owned(),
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

    #[test]
    fn locks_sql_requires_postgres_9_6_or_newer() {
        let pg_9_5 = PgDialect::new(&ServerInfo::new("PostgreSQL", "9.5", 9, 5, 0));
        let pg_9_6 = PgDialect::new(&ServerInfo::new("PostgreSQL", "9.6", 9, 6, 0));

        assert_eq!(pg_9_5.locks_sql(), None);
        assert!(pg_9_6.locks_sql().is_some());
    }

    #[test]
    fn locks_sql_qualifies_catalog_names_and_guards_relation_oids() {
        let sql = dialect().locks_sql().expect("locks SQL");

        assert!(sql.contains("pg_catalog.pg_locks"));
        assert!(sql.contains("pg_catalog.pg_stat_activity"));
        assert!(sql.contains("pg_catalog.array_to_string(pg_catalog.pg_blocking_pids(l.pid), ',') AS blocking_pids"));
        assert!(sql.contains("pg_catalog.pg_database"));
        assert!(sql.contains("pg_catalog.current_database()"));
        assert!(sql.contains("l.relation::pg_catalog.regclass::pg_catalog.text"));
        assert!(sql.contains("OPERATOR(pg_catalog.=)"));
        assert!(sql.contains("OPERATOR(pg_catalog.<>)"));
        assert!(sql.contains("OPERATOR(pg_catalog.-)"));
        assert!(sql.contains("pg_catalog.\"left\"(a.query,"));
        assert!(sql.contains("ORDER BY l.granted ASC, wait_seconds DESC NULLS LAST, l.pid ASC"));
    }

    #[test]
    fn uptime_sql_is_catalog_qualified_and_absent_on_cockroachdb() {
        use tablepro_core::dialect::SqlDialect;

        let sql = dialect().server_uptime_sql().expect("uptime SQL");
        assert!(sql.contains("pg_catalog.clock_timestamp()"));
        assert!(sql.contains("OPERATOR(pg_catalog.-)"));
        assert!(sql.contains("pg_catalog.pg_postmaster_start_time()"));
        assert!(sql.contains("::pg_catalog.int8 AS uptime_seconds"));

        let cockroach = PgDialect::new(&ServerInfo::new("CockroachDB", "CockroachDB CCL v26.4.3", 26, 4, 3));
        assert!(cockroach.activity().is_none());
    }
}
