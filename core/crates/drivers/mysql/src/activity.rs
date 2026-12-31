//! MySQL's and MariaDB's sessions, from `information_schema.PROCESSLIST`.

use tablepro_core::DriverError;
use tablepro_core::admin::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessUnsupported, QUERY_TEXT_LIMIT, ServerProcess,
};

use crate::cancel::NO_SUCH_THREAD;
use crate::dialect::MySqlDialect;
use crate::errors::server_number;
use crate::flavour::MySqlFlavour;

/// ER_NO_SUCH_QUERY, MariaDB's answer to a KILL QUERY ID whose statement has ended.
const NO_SUCH_QUERY: u16 = 1957;

impl ActivityDialect for MySqlDialect {
    // A login without PROCESS reads its own account's sessions alone. The ids start over with the server, and every
    // client on its own socket has the host `localhost`, so a session's key ends with the server's name, its port and
    // the second it started: one statement reads both clocks, so each read gives the same second. A replication thread
    // has no host, so it has no key and takes no action. The host is asked by its length, since MariaDB's Oracle mode
    // joins past a NULL and can read '' as one. MariaDB numbers every statement. MySQL says only for how many whole
    // seconds one has run, so its key is the second it began: a read that crosses a second's edge can date it a second
    // off, and a cancel then answers that the session changed. A thread with no statement, as the event scheduler's,
    // has no key and so nothing to cancel.
    fn processes_sql(&self) -> String {
        let statement_key = match self.flavour() {
            MySqlFlavour::MariaDb => "QUERY_ID",
            // StarRocks numbers no statement, so it takes the MySQL key.
            MySqlFlavour::MySql | MySqlFlavour::StarRocks => "UNIX_TIMESTAMP() - TIME",
        };
        let status = self.status_table();
        format!(
            "SELECT ID AS process_id, \
             IF(LENGTH(HOST) > 0, CONCAT(HOST, ' ', @@hostname, ':', @@port, ' ', UNIX_TIMESTAMP() - \
             (SELECT VARIABLE_VALUE FROM {status} WHERE VARIABLE_NAME = 'Uptime')), NULL) AS session_key, \
             IF(INFO IS NULL, NULL, CAST({statement_key} AS CHAR)) AS statement_key, \
             USER AS user_name, DB AS database_name, HOST AS client, \
             COMMAND AS command, STATE AS state, TIME AS seconds, LEFT(INFO, {QUERY_TEXT_LIMIT}) AS query_text \
             FROM information_schema.PROCESSLIST \
             WHERE ID <> CONNECTION_ID() \
             ORDER BY TIME DESC, ID"
        )
    }

    fn process_actions(&self) -> &'static [ProcessAction] {
        &[ProcessAction::Cancel, ProcessAction::Terminate]
    }

    // MariaDB's number names one statement and no later one. MySQL takes the session alone.
    fn process_action_sql(&self, action: ProcessAction, process: &ServerProcess) -> Result<String, ProcessUnsupported> {
        let statement: Option<u64> = match self.flavour() {
            MySqlFlavour::MariaDb => process.statement_key.as_deref().and_then(|key| key.parse().ok()),
            MySqlFlavour::MySql | MySqlFlavour::StarRocks => None,
        };
        let id: u64 = process.id.parse().map_err(|_| ProcessUnsupported(action))?;
        Ok(match (action, statement) {
            (ProcessAction::Terminate, _) => format!("KILL CONNECTION {id}"),
            (ProcessAction::Cancel, Some(statement)) => format!("KILL QUERY ID {statement}"),
            (ProcessAction::Cancel, None) => format!("KILL QUERY {id}"),
        })
    }

    fn process_action_missed(&self, error: &DriverError) -> bool {
        matches!(server_number(error), Some(NO_SUCH_THREAD | NO_SUCH_QUERY))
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

    // MySQL 8.0 removed information_schema.INNODB_LOCKS and INNODB_LOCK_WAITS in favor of performance_schema.
    // Group solely by requesting thread id so every waiting session yields one row even under ONLY_FULL_GROUP_BY.
    fn lock_waits_sql(&self) -> Option<String> {
        if self.mysql_at_least((8, 0, 0)) {
            Some(format!(
                "SELECT rt.trx_mysql_thread_id, \
                 CAST(GROUP_CONCAT(DISTINCT bt.trx_mysql_thread_id ORDER BY bt.trx_mysql_thread_id SEPARATOR ',') AS CHAR), \
                 MIN(CONCAT_WS('.', dl.OBJECT_SCHEMA, dl.OBJECT_NAME)), \
                 MIN(dl.LOCK_TYPE), \
                 MIN(dl.LOCK_MODE), \
                 TIMESTAMPDIFF(SECOND, MIN(rt.trx_wait_started), CONVERT_TZ(NOW(), @@session.time_zone, 'SYSTEM')), \
                 MIN(p.USER), \
                 MIN(p.DB), \
                 LEFT(COALESCE(MIN(p.INFO), MIN(rt.trx_query)), {QUERY_TEXT_LIMIT}) \
                 FROM performance_schema.data_lock_waits w \
                 JOIN information_schema.INNODB_TRX rt ON rt.trx_id = w.REQUESTING_ENGINE_TRANSACTION_ID \
                 JOIN information_schema.INNODB_TRX bt ON bt.trx_id = w.BLOCKING_ENGINE_TRANSACTION_ID \
                 LEFT JOIN performance_schema.data_locks dl \
                 ON dl.ENGINE = w.ENGINE \
                 AND dl.ENGINE_LOCK_ID = w.REQUESTING_ENGINE_LOCK_ID \
                 AND dl.ENGINE_TRANSACTION_ID = w.REQUESTING_ENGINE_TRANSACTION_ID \
                 LEFT JOIN information_schema.PROCESSLIST p ON p.ID = rt.trx_mysql_thread_id \
                 WHERE rt.trx_mysql_thread_id <> CONNECTION_ID() \
                 AND bt.trx_mysql_thread_id > 0 \
                 GROUP BY rt.trx_mysql_thread_id \
                 ORDER BY MIN(rt.trx_wait_started) IS NULL, MIN(rt.trx_wait_started) ASC, rt.trx_mysql_thread_id"
            ))
        } else {
            Some(format!(
                "SELECT rt.trx_mysql_thread_id, \
                 CAST(GROUP_CONCAT(DISTINCT bt.trx_mysql_thread_id ORDER BY bt.trx_mysql_thread_id SEPARATOR ',') AS CHAR), \
                 MIN(dl.lock_table), \
                 MIN(dl.lock_type), \
                 MIN(dl.lock_mode), \
                 TIMESTAMPDIFF(SECOND, MIN(rt.trx_wait_started), CONVERT_TZ(NOW(), @@session.time_zone, 'SYSTEM')), \
                 MIN(p.USER), \
                 MIN(p.DB), \
                 LEFT(COALESCE(MIN(p.INFO), MIN(rt.trx_query)), {QUERY_TEXT_LIMIT}) \
                 FROM information_schema.INNODB_LOCK_WAITS w \
                 JOIN information_schema.INNODB_TRX rt ON rt.trx_id = w.requesting_trx_id \
                 JOIN information_schema.INNODB_TRX bt ON bt.trx_id = w.blocking_trx_id \
                 LEFT JOIN information_schema.INNODB_LOCKS dl ON dl.lock_id = w.requested_lock_id \
                 LEFT JOIN information_schema.PROCESSLIST p ON p.ID = rt.trx_mysql_thread_id \
                 WHERE rt.trx_mysql_thread_id <> CONNECTION_ID() \
                 AND bt.trx_mysql_thread_id > 0 \
                 GROUP BY rt.trx_mysql_thread_id \
                 ORDER BY MIN(rt.trx_wait_started) IS NULL, MIN(rt.trx_wait_started) ASC, rt.trx_mysql_thread_id"
            ))
        }
    }

    fn uptime_sql(&self) -> Option<&'static str> {
        Some(if self.mysql_at_least((5, 7, 6)) {
            "SELECT VARIABLE_VALUE FROM performance_schema.global_status WHERE VARIABLE_NAME = 'Uptime'"
        } else {
            "SELECT VARIABLE_VALUE FROM information_schema.GLOBAL_STATUS WHERE VARIABLE_NAME = 'Uptime'"
        })
    }
}

impl MySqlDialect {
    fn status_table(&self) -> &'static str {
        if self.mysql_at_least((5, 7, 6)) {
            "performance_schema.global_status"
        } else {
            "information_schema.GLOBAL_STATUS"
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerInfo;

    use super::*;

    fn dialect_of(flavour: MySqlFlavour) -> MySqlDialect {
        MySqlDialect::new(flavour, &ServerInfo::new(flavour.product(), "8.4.0", 8, 4, 0))
    }

    fn dialect() -> MySqlDialect {
        dialect_of(MySqlFlavour::MySql)
    }

    fn sql(flavour: MySqlFlavour, action: ProcessAction, statement_key: &str) -> String {
        let process = ServerProcess {
            statement_key: Some(statement_key.to_owned()),
            ..ServerProcess::new("7")
        };
        dialect_of(flavour)
            .process_action_sql(action, &process)
            .expect("a statement")
    }

    #[test]
    fn the_uptime_is_read_where_the_release_keeps_it() {
        let dialect =
            |flavour, (major, minor, patch)| MySqlDialect::new(flavour, &ServerInfo::new("", "", major, minor, patch));
        for version in [(5, 7, 6), (8, 4, 0)] {
            let d = dialect(MySqlFlavour::MySql, version);
            assert!(d.processes_sql().contains("performance_schema.global_status"));
            assert_eq!(
                d.uptime_sql(),
                Some("SELECT VARIABLE_VALUE FROM performance_schema.global_status WHERE VARIABLE_NAME = 'Uptime'")
            );
        }
        for (flavour, version) in [(MySqlFlavour::MySql, (5, 6, 51)), (MySqlFlavour::MariaDb, (11, 4, 0))] {
            let d = dialect(flavour, version);
            assert!(d.processes_sql().contains("information_schema.GLOBAL_STATUS"));
            assert_eq!(
                d.uptime_sql(),
                Some("SELECT VARIABLE_VALUE FROM information_schema.GLOBAL_STATUS WHERE VARIABLE_NAME = 'Uptime'")
            );
        }
    }

    #[test]
    fn lock_waits_use_data_lock_waits_on_mysql_8_and_innodb_lock_waits_otherwise() {
        let mysql8 = MySqlDialect::new(MySqlFlavour::MySql, &ServerInfo::new("", "", 8, 0, 36))
            .lock_waits_sql()
            .expect("lock waits sql");
        assert!(mysql8.contains("performance_schema.data_lock_waits"));
        assert!(mysql8.contains("dl.ENGINE = w.ENGINE"));
        assert!(mysql8.contains("CONVERT_TZ(NOW(), @@session.time_zone, 'SYSTEM')"));
        assert!(mysql8.contains("GROUP BY rt.trx_mysql_thread_id"));

        for (flavour, version) in [(MySqlFlavour::MySql, (5, 7, 44)), (MySqlFlavour::MariaDb, (11, 4, 0))] {
            let sql = MySqlDialect::new(flavour, &ServerInfo::new("", "", version.0, version.1, version.2))
                .lock_waits_sql()
                .expect("lock waits sql");
            assert!(sql.contains("information_schema.INNODB_LOCK_WAITS"), "{flavour:?}");
            assert!(sql.contains("GROUP BY rt.trx_mysql_thread_id"), "{flavour:?}");
        }
    }

    #[test]
    fn a_cancel_kills_the_statement_and_a_terminate_the_connection() {
        for flavour in [MySqlFlavour::MySql, MySqlFlavour::MariaDb] {
            assert_eq!(sql(flavour, ProcessAction::Terminate, "912"), "KILL CONNECTION 7");
        }
        assert_eq!(sql(MySqlFlavour::MySql, ProcessAction::Cancel, "912"), "KILL QUERY 7");
        assert_eq!(
            sql(MySqlFlavour::MariaDb, ProcessAction::Cancel, "912"),
            "KILL QUERY ID 912"
        );
    }

    #[test]
    fn a_statement_key_reaches_the_sql_as_a_number_or_not_at_all() {
        assert_eq!(
            sql(MySqlFlavour::MariaDb, ProcessAction::Cancel, "1; DROP TABLE orders"),
            "KILL QUERY 7"
        );
    }

    #[test]
    fn a_non_numeric_process_id_is_rejected() {
        for flavour in [MySqlFlavour::MySql, MySqlFlavour::MariaDb] {
            for id in ["", "7; DROP TABLE orders", "-1", "abc"] {
                for action in [ProcessAction::Cancel, ProcessAction::Terminate] {
                    assert_eq!(
                        dialect_of(flavour).process_action_sql(action, &ServerProcess::new(id)),
                        Err(ProcessUnsupported(action)),
                        "{flavour:?} {action:?} {id:?}"
                    );
                }
            }
        }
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
