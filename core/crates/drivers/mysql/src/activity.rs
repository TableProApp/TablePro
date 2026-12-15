//! MySQL's and MariaDB's sessions, from `information_schema.PROCESSLIST`.

use tablepro_core::admin::{ActivityDialect, ProcessAction, ProcessActivity, ProcessUnsupported, QUERY_TEXT_LIMIT};

use crate::dialect::MySqlDialect;
use crate::flavour::MySqlFlavour;

impl ActivityDialect for MySqlDialect {
    // A login without PROCESS reads its own account's sessions alone. HOST carries the client's port, which tells a
    // session from one that took its id after a restart. MariaDB numbers every statement. MySQL says only for how many
    // whole seconds one has run, so its key is the second it began: a read that crosses a second's edge can date it a
    // second off, and a cancel then answers that the session changed.
    fn processes_sql(&self) -> String {
        let statement_key = match self.flavour() {
            MySqlFlavour::MariaDb => "QUERY_ID",
            MySqlFlavour::MySql => "UNIX_TIMESTAMP() - TIME",
        };
        format!(
            "SELECT ID AS process_id, HOST AS session_key, CAST({statement_key} AS CHAR) AS statement_key, USER AS user_name, DB AS database_name, HOST AS client, \
             COMMAND AS command, STATE AS state, TIME AS seconds, LEFT(INFO, {QUERY_TEXT_LIMIT}) AS query_text \
             FROM information_schema.PROCESSLIST \
             WHERE ID <> CONNECTION_ID() \
             ORDER BY TIME DESC, ID"
        )
    }

    fn process_actions(&self) -> &'static [ProcessAction] {
        &[ProcessAction::Cancel, ProcessAction::Terminate]
    }

    fn process_action_sql(&self, action: ProcessAction, id: i64) -> Result<String, ProcessUnsupported> {
        let target = match action {
            ProcessAction::Cancel => "QUERY",
            ProcessAction::Terminate => "CONNECTION",
        };
        Ok(format!("KILL {target} {id}"))
    }

    // A thread says it waits in its state, whatever command it runs.
    fn process_activity(&self, state: Option<&str>, command: Option<&str>) -> ProcessActivity {
        match (state, command) {
            (Some(state), _) if state.starts_with("Waiting for") || state == "Locked" => ProcessActivity::Waiting,
            (_, Some("Sleep")) => ProcessActivity::Idle,
            (_, Some("Query" | "Execute")) => ProcessActivity::Running,
            _ => ProcessActivity::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerInfo;

    use super::*;

    fn dialect() -> MySqlDialect {
        MySqlDialect::new(MySqlFlavour::MySql, &ServerInfo::new("MySQL", "8.4.0", 8, 4, 0))
    }

    #[test]
    fn a_cancel_kills_the_statement_and_a_terminate_the_connection() {
        let sql = |action| dialect().process_action_sql(action, 7).expect("a statement");

        assert_eq!(sql(ProcessAction::Cancel), "KILL QUERY 7");
        assert_eq!(sql(ProcessAction::Terminate), "KILL CONNECTION 7");
    }

    #[test]
    fn a_sleeping_thread_is_idle_and_one_held_by_a_lock_waits() {
        let activity = |state, command| dialect().process_activity(state, Some(command));

        assert_eq!(activity(None, "Sleep"), ProcessActivity::Idle);
        assert_eq!(activity(Some("executing"), "Query"), ProcessActivity::Running);
        assert_eq!(
            activity(Some("Waiting for table metadata lock"), "Query"),
            ProcessActivity::Waiting
        );
        assert_eq!(
            activity(Some("Waiting on empty queue"), "Daemon"),
            ProcessActivity::Other
        );
    }
}
