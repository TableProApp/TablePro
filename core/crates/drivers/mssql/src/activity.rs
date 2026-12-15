//! SQL Server's sessions: `sys.dm_exec_sessions` with the request it runs
//! for the list, and `KILL` for the one action it has. T-SQL has no
//! per-session cancel, so the list offers terminate alone.

use tablepro_core::admin::{ActivityDialect, ProcessAction, ProcessError};

use crate::dialect::MssqlDialect;

impl ActivityDialect for MssqlDialect {
    fn processes_sql(&self) -> Option<String> {
        // A session with no request has no start time and no text, so both
        // read as absent rather than as a zero the list would show as age.
        // `is_user_process` keeps the engine's own sessions out.
        Some(
            "SELECT s.session_id AS process_id, s.login_name AS user_name, DB_NAME(s.database_id) AS database_name, \
             s.host_name AS client, s.status AS state, ISNULL(r.command, s.status) AS command, \
             CASE WHEN r.start_time IS NULL THEN NULL ELSE DATEDIFF(SECOND, r.start_time, GETDATE()) END AS seconds, \
             LEFT(t.text, 2000) AS query_text \
             FROM sys.dm_exec_sessions AS s \
             LEFT JOIN sys.dm_exec_requests AS r ON r.session_id = s.session_id \
             OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) AS t \
             WHERE s.is_user_process = 1 AND s.session_id <> @@SPID \
             ORDER BY r.start_time DESC"
                .to_owned(),
        )
    }

    fn process_actions(&self) -> &'static [ProcessAction] {
        &[ProcessAction::Terminate]
    }

    fn process_statement(&self, action: ProcessAction, id: i64) -> Result<String, ProcessError> {
        match action {
            ProcessAction::Terminate => Ok(format!("KILL {id}")),
            ProcessAction::Cancel => Err(ProcessError::Unsupported(action)),
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::admin::{
        PROCESS_CLIENT, PROCESS_COMMAND, PROCESS_DATABASE, PROCESS_ID, PROCESS_QUERY, PROCESS_SECONDS, PROCESS_STATE,
        PROCESS_USER,
    };

    use super::*;

    fn dialect() -> MssqlDialect {
        MssqlDialect::new(16)
    }

    #[test]
    fn the_list_aliases_every_column_the_reader_names() {
        let sql = dialect().processes_sql().expect("a list");
        for named in [
            PROCESS_ID,
            PROCESS_USER,
            PROCESS_DATABASE,
            PROCESS_CLIENT,
            PROCESS_STATE,
            PROCESS_COMMAND,
            PROCESS_SECONDS,
            PROCESS_QUERY,
        ] {
            assert!(sql.contains(&format!("AS {named}")), "{named} in {sql}");
        }
    }

    #[test]
    fn the_list_leaves_out_the_reading_session_and_the_engine_s_own() {
        let sql = dialect().processes_sql().expect("a list");
        assert!(sql.contains("session_id <> @@SPID"), "{sql}");
        assert!(sql.contains("is_user_process = 1"), "{sql}");
    }

    #[test]
    fn terminate_ends_the_session_and_cancel_is_refused() {
        let dialect = dialect();
        assert_eq!(dialect.process_actions(), &[ProcessAction::Terminate]);
        assert_eq!(
            dialect
                .process_statement(ProcessAction::Terminate, 55)
                .expect("a statement"),
            "KILL 55"
        );
        assert_eq!(
            dialect.process_statement(ProcessAction::Cancel, 55),
            Err(ProcessError::Unsupported(ProcessAction::Cancel))
        );
    }
}
