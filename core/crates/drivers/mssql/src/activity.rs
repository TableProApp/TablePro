//! SQL Server's sessions, from `sys.dm_exec_sessions` with each one's running request and its connection.

use tablepro_core::DriverError;
use tablepro_core::admin::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessUnsupported, QUERY_TEXT_LIMIT, ServerProcess,
};

use crate::dialect::MssqlDialect;
use crate::errors::tds_number;

/// "Process ID %d is not an active process ID."
const NO_SUCH_SESSION: u32 = 6106;

impl ActivityDialect for MssqlDialect {
    // The server gives a session id to the next login as soon as it is free, so the connection's own id tells two apart.
    // A session can run several requests at once, and the longest one stands for it. The server dates
    // an unused session's last request, and the login of a session still logging in, to 1900, whose seconds overflow
    // DATEDIFF and fail the whole read: `since` skips the first and is null for the second.
    fn processes_sql(&self) -> String {
        format!(
            "SELECT s.session_id AS process_id, \
             COALESCE(CONVERT(nvarchar(36), c.connection_id), CONVERT(nvarchar(30), s.login_time, 126)) AS session_key, \
             s.login_name AS user_name, DB_NAME(s.database_id) AS database_name, s.host_name AS client, \
             s.program_name AS application, r.command AS command, \
             COALESCE(r.status, s.status) AS state, s.open_transaction_count AS open_transactions, \
             DATEDIFF(SECOND, a.since, GETDATE()) AS seconds, \
             CASE WHEN r.sql_handle IS NULL THEN LEFT(t.text, {QUERY_TEXT_LIMIT}) \
             ELSE LEFT(SUBSTRING(t.text, r.statement_start_offset / 2 + 1, \
             CASE WHEN r.statement_end_offset > r.statement_start_offset \
             THEN (r.statement_end_offset - r.statement_start_offset) / 2 + 1 \
             ELSE {QUERY_TEXT_LIMIT} END), {QUERY_TEXT_LIMIT}) END AS query_text \
             FROM sys.dm_exec_sessions AS s \
             OUTER APPLY (SELECT TOP (1) q.command, q.status, q.start_time, q.sql_handle, q.statement_start_offset, \
             q.statement_end_offset FROM sys.dm_exec_requests AS q WHERE q.session_id = s.session_id \
             ORDER BY q.start_time) AS r \
             OUTER APPLY (SELECT TOP (1) p.connection_id, p.most_recent_sql_handle \
             FROM sys.dm_exec_connections AS p WHERE p.session_id = s.session_id AND p.parent_connection_id IS NULL) AS c \
             OUTER APPLY sys.dm_exec_sql_text(COALESCE(r.sql_handle, c.most_recent_sql_handle)) AS t \
             CROSS APPLY (SELECT CASE WHEN s.login_time < '20000101' THEN NULL \
             WHEN r.start_time >= s.login_time THEN r.start_time \
             WHEN s.last_request_end_time >= s.login_time THEN s.last_request_end_time \
             ELSE s.login_time END AS since) AS a \
             WHERE s.is_user_process = 1 AND s.session_id <> @@SPID \
             ORDER BY CASE WHEN a.since IS NULL THEN 1 ELSE 0 END, a.since, s.session_id"
        )
    }

    // T-SQL ends a session and nothing smaller: only the client that sent a request can cancel it.
    fn process_actions(&self) -> &'static [ProcessAction] {
        &[ProcessAction::Terminate]
    }

    fn process_action_sql(&self, action: ProcessAction, process: &ServerProcess) -> Result<String, ProcessUnsupported> {
        match action {
            ProcessAction::Cancel => Err(ProcessUnsupported(action)),
            ProcessAction::Terminate => {
                let id: i64 = process.id.parse().map_err(|_| ProcessUnsupported(action))?;
                Ok(format!("KILL {id}"))
            }
        }
    }

    fn process_action_missed(&self, error: &DriverError) -> bool {
        tds_number(error) == Some(NO_SUCH_SESSION)
    }

    fn process_activity(&self, state: Option<&str>, _command: Option<&str>) -> ProcessActivity {
        match state.map(str::to_ascii_lowercase).as_deref() {
            Some("running" | "runnable" | "rollback") => ProcessActivity::Running,
            Some("suspended") => ProcessActivity::Waiting,
            Some("sleeping" | "dormant") => ProcessActivity::Idle,
            _ => ProcessActivity::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialect() -> MssqlDialect {
        MssqlDialect::new(16)
    }

    #[test]
    fn a_session_is_ended_and_never_cancelled() {
        let dialect = dialect();

        assert_eq!(dialect.process_actions(), &[ProcessAction::Terminate]);
        assert_eq!(
            dialect
                .process_action_sql(ProcessAction::Terminate, &ServerProcess::new("55"))
                .as_deref(),
            Ok("KILL 55")
        );
        assert_eq!(
            dialect.process_action_sql(ProcessAction::Cancel, &ServerProcess::new("55")),
            Err(ProcessUnsupported(ProcessAction::Cancel))
        );
    }

    #[test]
    fn a_non_numeric_process_id_is_rejected() {
        let dialect = dialect();
        for id in ["", "55; DROP TABLE orders", "18f4a2"] {
            assert_eq!(
                dialect.process_action_sql(ProcessAction::Terminate, &ServerProcess::new(id)),
                Err(ProcessUnsupported(ProcessAction::Terminate)),
                "{id:?}"
            );
        }
    }

    #[test]
    fn a_request_held_up_waits_and_a_session_with_none_is_idle() {
        let activity = |state| dialect().process_activity(Some(state), None);

        assert_eq!(activity("running"), ProcessActivity::Running);
        assert_eq!(activity("suspended"), ProcessActivity::Waiting);
        assert_eq!(activity("sleeping"), ProcessActivity::Idle);
    }
}
