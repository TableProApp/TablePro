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

    // Only positive blocking_session_id values are kept: 0 means prepared transaction in the Linux UI, and negative
    // values are internal latches. Grouping by session_id plus OUTER APPLY TOP (1) guarantees one row per waiter.
    fn lock_waits_sql(&self) -> Option<String> {
        let blocked_by = if self.major_version() >= 14 {
            "SELECT STRING_AGG(CONVERT(nvarchar(max), d.blocking_session_id), N',') \
             FROM (SELECT DISTINCT wt2.blocking_session_id FROM sys.dm_os_waiting_tasks AS wt2 \
             WHERE wt2.session_id = w.session_id AND wt2.blocking_session_id > 0 \
             AND wt2.blocking_session_id <> wt2.session_id) AS d"
        } else {
            "SELECT STUFF((SELECT DISTINCT N',' + CONVERT(nvarchar(20), wt2.blocking_session_id) \
             FROM sys.dm_os_waiting_tasks AS wt2 \
             WHERE wt2.session_id = w.session_id AND wt2.blocking_session_id > 0 \
             AND wt2.blocking_session_id <> wt2.session_id \
             FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)'), 1, 1, N'')"
        };
        Some(format!(
            "SELECT w.session_id, \
             b.blocked_by, \
             CASE WHEN tl.resource_type = N'OBJECT' \
             THEN OBJECT_NAME(tl.resource_associated_entity_id, tl.resource_database_id) END, \
             COALESCE(tl.resource_type, w.wait_type), \
             tl.request_mode, \
             w.wait_duration_ms / 1000, \
             s.login_name, \
             DB_NAME(COALESCE(r.database_id, s.database_id)), \
             CASE WHEN r.sql_handle IS NULL THEN NULL \
             ELSE LEFT(SUBSTRING(t.text, r.statement_start_offset / 2 + 1, \
             CASE WHEN r.statement_end_offset > r.statement_start_offset \
             THEN (r.statement_end_offset - r.statement_start_offset) / 2 + 1 \
             ELSE {QUERY_TEXT_LIMIT} END), {QUERY_TEXT_LIMIT}) END \
             FROM (SELECT wt.session_id, MAX(wt.wait_duration_ms) AS wait_duration_ms, \
             MIN(wt.wait_type) AS wait_type \
             FROM sys.dm_os_waiting_tasks AS wt \
             WHERE wt.blocking_session_id > 0 AND wt.blocking_session_id <> wt.session_id \
             AND wt.session_id <> @@SPID \
             GROUP BY wt.session_id) AS w \
             CROSS APPLY ({blocked_by}) AS b(blocked_by) \
             LEFT JOIN sys.dm_exec_sessions AS s ON s.session_id = w.session_id \
             OUTER APPLY (SELECT TOP (1) q.database_id, q.sql_handle, q.statement_start_offset, \
             q.statement_end_offset FROM sys.dm_exec_requests AS q WHERE q.session_id = w.session_id \
             ORDER BY q.start_time) AS r \
             OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) AS t \
             OUTER APPLY (SELECT TOP (1) l.resource_type, l.resource_associated_entity_id, \
             l.resource_database_id, l.request_mode FROM sys.dm_tran_locks AS l \
             WHERE l.request_session_id = w.session_id AND l.request_status = N'WAIT' \
             ORDER BY l.resource_type, l.resource_associated_entity_id, l.request_mode) AS tl \
             ORDER BY w.wait_duration_ms DESC, w.session_id"
        ))
    }

    fn uptime_sql(&self) -> Option<&'static str> {
        Some("SELECT DATEDIFF(SECOND, sqlserver_start_time, GETDATE()) FROM sys.dm_os_sys_info")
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

    #[test]
    fn lock_waits_aggregate_blockers_per_version_and_uptime_reads_sys_info() {
        let modern = MssqlDialect::new(16).lock_waits_sql().expect("lock waits sql");
        assert!(modern.contains("STRING_AGG"));
        assert!(modern.contains("wt.blocking_session_id > 0"));
        assert!(modern.contains("wt.blocking_session_id <> wt.session_id"));
        assert!(modern.contains("GROUP BY wt.session_id"));

        let legacy = MssqlDialect::new(13).lock_waits_sql().expect("lock waits sql");
        assert!(legacy.contains("FOR XML PATH"));
        assert!(!legacy.contains("STRING_AGG"));

        assert_eq!(
            dialect().uptime_sql(),
            Some("SELECT DATEDIFF(SECOND, sqlserver_start_time, GETDATE()) FROM sys.dm_os_sys_info")
        );
    }
}
