//! PostgreSQL's sessions: `pg_stat_activity` for the list, and
//! `pg_cancel_backend` and `pg_terminate_backend` for the two actions.

use tablepro_core::admin::{ActivityDialect, ProcessAction, ProcessError};

use crate::dialect::PgDialect;

/// `backend_type` arrived in 10. Before it every activity row was a client
/// session, so the column is named only where the server has it.
const RELEASE_10: u32 = 100_000;

impl ActivityDialect for PgDialect {
    fn processes_sql(&self) -> Option<String> {
        let client = match self.server_version_num() >= RELEASE_10 {
            true => " AND backend_type = 'client backend'",
            false => "",
        };
        // A background worker holds no database and no query, so the
        // database filter names the sessions a person can act on. The age
        // is the time in the current state, which is what a lock wait
        // shows, rather than the time since the query started.
        Some(format!(
            "SELECT pid AS process_id, usename AS user_name, datname AS database_name, \
             client_addr::text AS client, state AS state, NULL::text AS command, \
             EXTRACT(EPOCH FROM (now() - COALESCE(state_change, query_start)))::bigint AS seconds, \
             left(query, 2000) AS query_text \
             FROM pg_stat_activity \
             WHERE pid <> pg_backend_pid() AND datname IS NOT NULL{client} \
             ORDER BY seconds DESC NULLS LAST"
        ))
    }

    fn process_actions(&self) -> &'static [ProcessAction] {
        &[ProcessAction::Cancel, ProcessAction::Terminate]
    }

    fn process_statement(&self, action: ProcessAction, id: i64) -> Result<String, ProcessError> {
        let function = match action {
            ProcessAction::Cancel => "pg_cancel_backend",
            ProcessAction::Terminate => "pg_terminate_backend",
        };
        Ok(format!("SELECT {function}({id})"))
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerInfo;
    use tablepro_core::admin::{
        PROCESS_CLIENT, PROCESS_COMMAND, PROCESS_DATABASE, PROCESS_ID, PROCESS_QUERY, PROCESS_SECONDS, PROCESS_STATE,
        PROCESS_USER,
    };

    use super::*;

    fn dialect(major: u32, minor: u32) -> PgDialect {
        PgDialect::new(&ServerInfo::new(
            "PostgreSQL",
            &format!("{major}.{minor}"),
            major,
            minor,
            0,
        ))
    }

    #[test]
    fn the_list_aliases_every_column_the_reader_names() {
        let sql = dialect(16, 2).processes_sql().expect("a list");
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
    fn a_server_before_10_is_read_without_backend_type() {
        assert!(!dialect(9, 6).processes_sql().expect("a list").contains("backend_type"));
        assert!(dialect(10, 0).processes_sql().expect("a list").contains("backend_type"));
    }

    #[test]
    fn the_list_leaves_out_the_reading_session() {
        let sql = dialect(16, 2).processes_sql().expect("a list");
        assert!(sql.contains("pid <> pg_backend_pid()"), "{sql}");
    }

    #[test]
    fn cancel_and_terminate_call_the_engine_functions() {
        let dialect = dialect(16, 2);
        assert_eq!(
            dialect.process_actions(),
            &[ProcessAction::Cancel, ProcessAction::Terminate]
        );
        assert_eq!(
            dialect
                .process_statement(ProcessAction::Cancel, 42)
                .expect("a statement"),
            "SELECT pg_cancel_backend(42)"
        );
        assert_eq!(
            dialect
                .process_statement(ProcessAction::Terminate, 42)
                .expect("a statement"),
            "SELECT pg_terminate_backend(42)"
        );
    }
}
