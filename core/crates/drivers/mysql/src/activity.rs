//! MySQL's and MariaDB's sessions: `information_schema.PROCESSLIST` for the
//! list, and `KILL QUERY` and `KILL CONNECTION` for the two actions.

use tablepro_core::admin::{ActivityDialect, ProcessAction, ProcessError};

use crate::dialect::MySqlDialect;

impl ActivityDialect for MySqlDialect {
    fn processes_sql(&self) -> Option<String> {
        // A server without the PROCESS privilege shows only the caller's
        // own sessions, and the caller's own is the one the list leaves
        // out, so the answer is empty rather than wrong.
        Some(
            "SELECT ID AS process_id, USER AS user_name, DB AS database_name, HOST AS client, \
             STATE AS state, COMMAND AS command, TIME AS seconds, LEFT(INFO, 2000) AS query_text \
             FROM information_schema.PROCESSLIST \
             WHERE ID <> CONNECTION_ID() \
             ORDER BY TIME DESC"
                .to_owned(),
        )
    }

    fn process_actions(&self) -> &'static [ProcessAction] {
        &[ProcessAction::Cancel, ProcessAction::Terminate]
    }

    fn process_statement(&self, action: ProcessAction, id: i64) -> Result<String, ProcessError> {
        let keyword = match action {
            ProcessAction::Cancel => "KILL QUERY",
            ProcessAction::Terminate => "KILL CONNECTION",
        };
        Ok(format!("{keyword} {id}"))
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerInfo;
    use tablepro_core::admin::{
        PROCESS_CLIENT, PROCESS_COMMAND, PROCESS_DATABASE, PROCESS_ID, PROCESS_QUERY, PROCESS_SECONDS, PROCESS_STATE,
        PROCESS_USER,
    };

    use crate::flavour::MySqlFlavour;

    use super::*;

    fn dialect() -> MySqlDialect {
        MySqlDialect::new(MySqlFlavour::MySql, &ServerInfo::new("MySQL", "8.4.0", 8, 4, 0))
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
    fn the_list_leaves_out_the_reading_session() {
        let sql = dialect().processes_sql().expect("a list");
        assert!(sql.contains("ID <> CONNECTION_ID()"), "{sql}");
    }

    #[test]
    fn cancel_and_terminate_spell_their_keywords() {
        let dialect = dialect();
        assert_eq!(
            dialect.process_actions(),
            &[ProcessAction::Cancel, ProcessAction::Terminate]
        );
        assert_eq!(
            dialect
                .process_statement(ProcessAction::Cancel, 7)
                .expect("a statement"),
            "KILL QUERY 7"
        );
        assert_eq!(
            dialect
                .process_statement(ProcessAction::Terminate, 7)
                .expect("a statement"),
            "KILL CONNECTION 7"
        );
    }
}
