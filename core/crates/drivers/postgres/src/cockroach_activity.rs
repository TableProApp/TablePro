//! CockroachDB's sessions. `pg_stat_activity` is empty there, and nothing answers to `pg_cancel_backend`.

use tablepro_core::DriverError;
use tablepro_core::admin::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessUnsupported, QUERY_TEXT_LIMIT, ServerProcess,
};

#[derive(Debug)]
pub(crate) struct CockroachActivity;

/// The id goes into the statement as text, so nothing but hexadecimal digits passes.
fn hexadecimal(id: &str) -> Option<&str> {
    (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(id)
}

/// A cursor's query runs in a session of its own on the same goroutine, and goes on when only its DECLARE is cancelled.
fn cancel_sql(session: &str, statement: &str) -> String {
    format!(
        "CANCEL QUERIES (SELECT '{statement}' UNION ALL \
         SELECT q.query_id FROM crdb_internal.cluster_queries AS q \
         JOIN crdb_internal.cluster_sessions AS behind ON behind.session_id = q.session_id \
         JOIN crdb_internal.cluster_sessions AS own \
         ON own.node_id = behind.node_id AND own.goroutine_id = behind.goroutine_id \
         WHERE own.session_id = '{session}' AND behind.session_id <> '{session}')"
    )
}

impl ActivityDialect for CockroachActivity {
    // `SHOW CLUSTER SESSIONS` leaves out `kv_txn`, the one sign that an idle session holds a transaction. The two tables
    // are read one after the other, so a statement's text and start come from the row that names it. The server says
    // when a statement began and not since when a session is idle. An id is never given twice, so it is its own key.
    // `$$ ` starts the name of a session the server opened for another one, as for a cursor's query.
    // A cast cuts the text: the server takes a `left` ahead on the search path even for `pg_catalog.left`.
    fn processes_sql(&self) -> String {
        format!(
            "SELECT s.session_id AS process_id, \
             s.session_id AS session_key, \
             q.query_id AS statement_key, \
             s.user_name, \
             s.client_address AS client, \
             s.application_name AS application, \
             s.status AS state, \
             (s.kv_txn IS NOT NULL)::int8 AS open_transactions, \
             EXTRACT(EPOCH FROM (pg_catalog.clock_timestamp() - q.start))::int8 AS seconds, \
             COALESCE(q.query, s.last_active_query)::varchar({QUERY_TEXT_LIMIT}) AS query_text \
             FROM crdb_internal.cluster_sessions AS s \
             LEFT JOIN (SELECT DISTINCT ON (session_id) session_id, query_id, start, query \
             FROM crdb_internal.cluster_queries ORDER BY session_id, start, query_id) AS q \
             ON q.session_id = s.session_id \
             WHERE s.session_id <> pg_catalog.current_setting('session_id') \
             AND s.application_name NOT LIKE '$ internal%' \
             AND s.application_name NOT LIKE '$$ %' \
             ORDER BY q.start NULLS LAST, s.session_start, s.session_id"
        )
    }

    fn process_actions(&self) -> &'static [ProcessAction] {
        &[ProcessAction::Cancel, ProcessAction::Terminate]
    }

    fn process_action_sql(&self, action: ProcessAction, process: &ServerProcess) -> Result<String, ProcessUnsupported> {
        let unsupported = ProcessUnsupported(action);
        let session = hexadecimal(&process.id).ok_or(unsupported)?;
        match action {
            ProcessAction::Cancel => {
                let statement = process.statement_key.as_deref().and_then(hexadecimal);
                Ok(cancel_sql(session, statement.ok_or(unsupported)?))
            }
            ProcessAction::Terminate => Ok(format!("CANCEL SESSION '{session}'")),
        }
    }

    fn process_activity(&self, state: Option<&str>, _command: Option<&str>) -> ProcessActivity {
        match state {
            Some("ACTIVE") => ProcessActivity::Running,
            Some("IDLE") => ProcessActivity::Idle,
            _ => ProcessActivity::Other,
        }
    }

    // It comes as XXUUU, the code of every error the server gave none, so only the words tell it from a refusal.
    fn process_action_missed(&self, error: &DriverError) -> bool {
        matches!(error, DriverError::Server(diagnostics)
            if diagnostics.message.starts_with("could not cancel ") && diagnostics.message.ends_with(" not found"))
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerDiagnostics;

    use super::*;

    const SESSION: &str = "18f5d7b8b965d4ea0000000000000001";
    const QUERY: &str = "18f5d7b8b9f8d3f00000000000000001";

    fn sql(action: ProcessAction, id: &str, statement_key: Option<&str>) -> Result<String, ProcessUnsupported> {
        let process = ServerProcess {
            statement_key: statement_key.map(str::to_owned),
            ..ServerProcess::new(id)
        };
        CockroachActivity.process_action_sql(action, &process)
    }

    #[test]
    fn a_cancel_names_the_statement_and_a_terminate_the_session() {
        let cancel = sql(ProcessAction::Cancel, SESSION, Some(QUERY)).expect("a statement");
        assert!(
            cancel.starts_with(&format!("CANCEL QUERIES (SELECT '{QUERY}' UNION ALL")),
            "{cancel}"
        );
        assert!(cancel.contains(&format!("own.session_id = '{SESSION}'")), "{cancel}");
        assert_eq!(
            sql(ProcessAction::Terminate, SESSION, Some(QUERY)),
            Ok(format!("CANCEL SESSION '{SESSION}'"))
        );
        assert_eq!(
            sql(ProcessAction::Cancel, SESSION, None),
            Err(ProcessUnsupported(ProcessAction::Cancel))
        );
    }

    #[test]
    fn an_id_that_is_not_hexadecimal_reaches_no_statement() {
        for id in ["", "18f5'; DROP TABLE users; --", "18f5 d7b8", "１８"] {
            for action in [ProcessAction::Cancel, ProcessAction::Terminate] {
                assert_eq!(sql(action, id, Some(id)), Err(ProcessUnsupported(action)), "{id:?}");
            }
        }
    }

    #[test]
    fn a_target_already_gone_is_missed_and_a_refusal_is_not() {
        let missed = |message: String| {
            CockroachActivity
                .process_action_missed(&DriverError::Server(Box::new(ServerDiagnostics::new(None, message))))
        };

        assert!(missed(format!(
            "could not cancel session {SESSION}: session ID {SESSION} not found"
        )));
        assert!(missed(format!(
            "could not cancel query {QUERY}: query ID {QUERY} not found"
        )));
        assert!(!missed(
            "rpc error: code = PermissionDenied desc = this operation requires CANCELQUERY privilege".to_owned()
        ));
    }
}
