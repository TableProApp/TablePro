use tablepro_core::DriverError;
use tablepro_core::admin::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessUnsupported, QUERY_TEXT_LIMIT, ServerProcess,
};

use crate::dialect::{OracleDialect, string_literal};
use crate::errors::oracle_number;

const CANCELS_SQL: u32 = 18;
const NO_SUCH_SESSION: [u32; 2] = [26, 30];
const NO_SUCH_STATEMENT: u32 = 866;
const MARKED_FOR_KILL: i32 = -31;

impl ActivityDialect for OracleDialect {
    // Oracle hands a session's id to the next login with another serial number, and counts both for each instance. A
    // wait outside the Idle class holds the statement up. V$SQL has a row for each way the statement was planned.
    fn processes_sql(&self) -> String {
        let text = |id: &str| {
            format!(
                "(SELECT SUBSTR(q.sql_fulltext, 1, {QUERY_TEXT_LIMIT}) FROM sys.v_$sql q WHERE q.sql_id = s.{id} \
                 AND ROWNUM = 1)"
            )
        };
        format!(
            "SELECT TO_CHAR(s.sid) AS process_id, \
             s.serial# || ' ' || SYS_CONTEXT('USERENV', 'INSTANCE') || ' ' || \
             TO_CHAR(s.logon_time, 'YYYYMMDDHH24MISS') AS session_key, \
             NVL2(s.sql_id, s.sql_id || ' ' || s.sql_exec_id || ' ' || \
             TO_CHAR(s.sql_exec_start, 'YYYYMMDDHH24MISS'), NULL) AS statement_key, \
             s.username AS user_name, s.schemaname AS database_name, s.machine AS client, \
             s.program AS application, c.command_name AS command, \
             CASE WHEN s.status = 'ACTIVE' AND s.state = 'WAITING' AND s.wait_class <> 'Idle' THEN s.event \
             ELSE s.status END AS state, \
             NVL2(s.taddr, '1', '0') AS open_transactions, TO_CHAR(s.last_call_et) AS seconds, \
             COALESCE({}, {}) AS query_text \
             FROM sys.v_$session s \
             LEFT JOIN sys.v_$sqlcommand c ON c.command_type = s.command \
             WHERE s.type = 'USER' AND s.sid <> SYS_CONTEXT('USERENV', 'SID') \
             ORDER BY s.last_call_et DESC, s.sid",
            text("sql_id"),
            text("prev_sql_id")
        )
    }

    fn process_actions(&self) -> &'static [ProcessAction] {
        match self.major_version() >= CANCELS_SQL {
            true => &[ProcessAction::Cancel, ProcessAction::Terminate],
            false => &[ProcessAction::Terminate],
        }
    }

    fn process_action_sql(&self, action: ProcessAction, process: &ServerProcess) -> Result<String, ProcessUnsupported> {
        let serial = first_word(process.session_key.as_deref()).ok_or(ProcessUnsupported(action))?;
        let id: i64 = process.id.parse().map_err(|_| ProcessUnsupported(action))?;
        match action {
            ProcessAction::Cancel if self.major_version() < CANCELS_SQL => Err(ProcessUnsupported(action)),
            ProcessAction::Cancel => {
                let statement = first_word(process.statement_key.as_deref()).ok_or(ProcessUnsupported(action))?;
                let target = string_literal(&format!("{id}, {serial}, {statement}"));
                Ok(format!("ALTER SYSTEM CANCEL SQL {target}"))
            }
            // Ending a session in the middle of a call answers that it is marked for kill, and it goes a moment later.
            ProcessAction::Terminate => {
                let kill = format!("ALTER SYSTEM KILL SESSION '{id},{serial}' IMMEDIATE");
                Ok(format!(
                    "BEGIN\n  EXECUTE IMMEDIATE {};\nEXCEPTION\n  WHEN OTHERS THEN\n    \
                     IF SQLCODE != {MARKED_FOR_KILL} THEN\n      RAISE;\n    END IF;\nEND;",
                    string_literal(&kill)
                ))
            }
        }
    }

    fn process_action_missed(&self, error: &DriverError) -> bool {
        oracle_number(error).is_some_and(|number| NO_SUCH_SESSION.contains(&number) || number == NO_SUCH_STATEMENT)
    }

    fn process_activity(&self, state: Option<&str>, _command: Option<&str>) -> ProcessActivity {
        match state {
            Some("ACTIVE") => ProcessActivity::Running,
            Some("INACTIVE") => ProcessActivity::Idle,
            Some("KILLED" | "CACHED" | "SNIPED") | None => ProcessActivity::Other,
            // The event an active session waits for.
            Some(_) => ProcessActivity::Waiting,
        }
    }

    // Wrap numeric columns in TO_CHAR so Oracle's unprecised NUMBER values do not decode as Decimal, which integer_of
    // ignores.
    fn lock_waits_sql(&self) -> Option<String> {
        Some(format!(
            "SELECT TO_CHAR(s.sid), \
             TO_CHAR(s.blocking_session), \
             CASE WHEN s.row_wait_obj# > 0 THEN o.object_name END, \
             s.wait_class, \
             s.event, \
             TO_CHAR(s.seconds_in_wait), \
             s.username, \
             s.schemaname, \
             (SELECT SUBSTR(q.sql_fulltext, 1, {QUERY_TEXT_LIMIT}) FROM sys.v_$sql q \
             WHERE q.sql_id = s.sql_id AND ROWNUM = 1) \
             FROM sys.v_$session s \
             LEFT JOIN sys.all_objects o ON o.object_id = s.row_wait_obj# AND s.row_wait_obj# > 0 \
             WHERE s.type = 'USER' \
             AND s.blocking_session IS NOT NULL \
             AND s.blocking_session > 0 \
             AND s.blocking_session_status = 'VALID' \
             AND s.sid <> SYS_CONTEXT('USERENV', 'SID') \
             ORDER BY s.seconds_in_wait DESC, s.sid"
        ))
    }

    fn uptime_sql(&self) -> Option<&'static str> {
        Some("SELECT TO_CHAR(FLOOR((SYSDATE - startup_time) * 86400)) FROM sys.v_$instance")
    }
}

fn first_word(key: Option<&str>) -> Option<&str> {
    key?.split(' ').next().filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process() -> ServerProcess {
        ServerProcess {
            session_key: Some("8872 1 20261226092734".to_owned()),
            statement_key: Some("81pnrc6x8jn4u 16777216 20261226092733".to_owned()),
            ..ServerProcess::new("58")
        }
    }

    #[test]
    fn a_cancel_names_the_statement_so_it_cannot_reach_the_next_one() {
        let dialect = OracleDialect::new(19);

        assert_eq!(
            dialect.process_action_sql(ProcessAction::Cancel, &process()).as_deref(),
            Ok("ALTER SYSTEM CANCEL SQL '58, 8872, 81pnrc6x8jn4u'")
        );
        assert_eq!(
            dialect.process_actions(),
            [ProcessAction::Cancel, ProcessAction::Terminate]
        );
    }

    #[test]
    fn a_server_before_18_only_ends_a_session() {
        let dialect = OracleDialect::new(12);

        assert_eq!(dialect.process_actions(), [ProcessAction::Terminate]);
        assert_eq!(
            dialect.process_action_sql(ProcessAction::Cancel, &process()),
            Err(ProcessUnsupported(ProcessAction::Cancel))
        );
    }

    #[test]
    fn a_session_marked_for_kill_is_ended() {
        let sql = OracleDialect::new(12)
            .process_action_sql(ProcessAction::Terminate, &process())
            .unwrap();

        assert!(sql.contains("EXECUTE IMMEDIATE 'ALTER SYSTEM KILL SESSION ''58,8872'' IMMEDIATE';"));
        assert!(sql.contains("IF SQLCODE != -31 THEN"));
    }

    #[test]
    fn a_session_without_its_serial_number_takes_no_action() {
        assert_eq!(
            OracleDialect::new(19).process_action_sql(ProcessAction::Terminate, &ServerProcess::new("58")),
            Err(ProcessUnsupported(ProcessAction::Terminate))
        );
    }

    #[test]
    fn a_non_numeric_process_id_is_rejected() {
        let dialect = OracleDialect::new(19);
        for id in ["", "58,8872' OR '1'='1", "18f4a2"] {
            let process = ServerProcess {
                id: id.to_owned(),
                ..process()
            };
            for action in [ProcessAction::Cancel, ProcessAction::Terminate] {
                assert_eq!(
                    dialect.process_action_sql(action, &process),
                    Err(ProcessUnsupported(action)),
                    "{action:?} {id:?}"
                );
            }
        }
    }

    #[test]
    fn a_session_held_up_shows_what_it_waits_for() {
        let activity = |state| OracleDialect::new(19).process_activity(state, None);

        assert_eq!(activity(Some("ACTIVE")), ProcessActivity::Running);
        assert_eq!(activity(Some("INACTIVE")), ProcessActivity::Idle);
        assert_eq!(
            activity(Some("enq: TX - row lock contention")),
            ProcessActivity::Waiting
        );
        assert_eq!(activity(Some("KILLED")), ProcessActivity::Other);
        assert_eq!(activity(None), ProcessActivity::Other);
    }

    #[test]
    fn lock_waits_and_uptime_qualify_views_and_format_numbers_as_text() {
        let dialect = OracleDialect::new(19);
        let locks = dialect.lock_waits_sql().expect("lock waits sql");
        assert!(locks.contains("sys.v_$session"));
        assert!(locks.contains("sys.v_$sql"));
        assert!(locks.contains("sys.all_objects"));
        assert!(locks.contains("s.blocking_session_status = 'VALID'"));
        assert!(locks.contains("TO_CHAR(s.sid)"));
        assert!(locks.contains("TO_CHAR(s.blocking_session)"));
        assert!(locks.contains("TO_CHAR(s.seconds_in_wait)"));
        assert!(locks.contains("s.blocking_session > 0"));

        assert_eq!(
            dialect.uptime_sql(),
            Some("SELECT TO_CHAR(FLOOR((SYSDATE - startup_time) * 86400)) FROM sys.v_$instance")
        );
    }
}
