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
        let uptime = self.uptime();
        format!(
            "SELECT ID AS process_id, \
             IF(LENGTH(HOST) > 0, CONCAT(HOST, ' ', @@hostname, ':', @@port, ' ', UNIX_TIMESTAMP() - \
             ({uptime})), NULL) AS session_key, \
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

    // InnoDB says which session waits for a row or a table, and the session's state says it for a metadata, global or
    // user lock. Only MySQL 8.0 and later say who holds one of those. A prepared XA transaction is thread 0, or a
    // metadata lock whose owner has no thread. trx_wait_started is in the system's zone, whatever the session's is.
    fn lock_waits_sql(&self) -> Option<String> {
        if self.flavour().is_starrocks() {
            return None;
        }
        let LockSource {
            blockers,
            relation,
            lock_type,
            mode,
            joins,
        } = match self.mysql_at_least((8, 0, 1)) {
            true => performance_schema_locks(),
            false => information_schema_locks(),
        };
        Some(format!(
            "SELECT p.ID, {blockers}, {relation}, \
             COALESCE({lock_type}, IF(t.trx_id IS NULL, REPLACE(p.STATE, 'Waiting for ', ''), NULL)), {mode}, \
             COALESCE(GREATEST(TIMESTAMPDIFF(SECOND, t.trx_wait_started, \
             CONVERT_TZ(UTC_TIMESTAMP(), '+00:00', 'SYSTEM')), 0), p.TIME) AS waited, \
             p.USER, p.DB, LEFT(p.INFO, {QUERY_TEXT_LIMIT}) \
             FROM information_schema.PROCESSLIST p \
             LEFT JOIN information_schema.INNODB_TRX t ON t.trx_mysql_thread_id = p.ID AND t.trx_state = 'LOCK WAIT' \
             {joins} \
             WHERE (t.trx_id IS NOT NULL OR p.STATE LIKE 'Waiting for % lock' OR p.STATE = 'User lock') \
             AND p.ID <> CONNECTION_ID() \
             ORDER BY waited DESC, p.ID"
        ))
    }

    fn uptime_sql(&self) -> Option<&'static str> {
        Some(self.uptime())
    }
}

impl MySqlDialect {
    fn uptime(&self) -> &'static str {
        match self.mysql_at_least((5, 7, 6)) {
            true => "SELECT VARIABLE_VALUE FROM performance_schema.global_status WHERE VARIABLE_NAME = 'Uptime'",
            false => "SELECT VARIABLE_VALUE FROM information_schema.GLOBAL_STATUS WHERE VARIABLE_NAME = 'Uptime'",
        }
    }
}

/// What `lock_waits_sql` reads about a wait beside `p`, its session, and `t`, its InnoDB transaction.
struct LockSource {
    blockers: String,
    relation: &'static str,
    lock_type: &'static str,
    mode: &'static str,
    joins: &'static str,
}

// A metadata lock waits for each granted lock it conflicts with, and behind an exclusive one still asked for.
fn performance_schema_locks() -> LockSource {
    const EXCLUSIVE: &str = "('EXCLUSIVE', 'SHARED_NO_READ_WRITE')";
    const CONFLICTS: &str = "(('SHARED_WRITE', 'SHARED_READ_ONLY'), ('SHARED_READ_ONLY', 'SHARED_WRITE'), \
         ('SHARED_WRITE', 'SHARED_NO_WRITE'), ('SHARED_NO_WRITE', 'SHARED_WRITE'), \
         ('SHARED_UPGRADABLE', 'SHARED_NO_WRITE'), ('SHARED_NO_WRITE', 'SHARED_UPGRADABLE'), \
         ('SHARED_UPGRADABLE', 'SHARED_UPGRADABLE'), ('SHARED_NO_WRITE', 'SHARED_NO_WRITE'), \
         ('INTENTION_EXCLUSIVE', 'SHARED'), ('SHARED', 'INTENTION_EXCLUSIVE'))";
    LockSource {
        blockers: format!(
            "COALESCE(\
             (SELECT GROUP_CONCAT(DISTINCT b.trx_mysql_thread_id) FROM performance_schema.data_lock_waits w \
             JOIN information_schema.INNODB_TRX b ON b.trx_id = w.BLOCKING_ENGINE_TRANSACTION_ID \
             WHERE w.REQUESTING_ENGINE_TRANSACTION_ID = t.trx_id), \
             (SELECT GROUP_CONCAT(DISTINCT COALESCE(h.PROCESSLIST_ID, 0)) FROM performance_schema.metadata_locks b \
             LEFT JOIN performance_schema.threads h ON h.THREAD_ID = b.OWNER_THREAD_ID \
             WHERE b.OBJECT_TYPE = m.OBJECT_TYPE AND b.OBJECT_SCHEMA <=> m.OBJECT_SCHEMA \
             AND b.OBJECT_NAME <=> m.OBJECT_NAME AND NOT b.OWNER_THREAD_ID <=> m.OWNER_THREAD_ID \
             AND IF(b.LOCK_STATUS = 'GRANTED', \
             b.LOCK_TYPE IN {EXCLUSIVE} OR m.LOCK_TYPE IN {EXCLUSIVE} OR (m.LOCK_TYPE, b.LOCK_TYPE) IN {CONFLICTS}, \
             b.LOCK_TYPE IN {EXCLUSIVE} AND m.LOCK_TYPE NOT IN {EXCLUSIVE})))"
        ),
        relation: "COALESCE(CONCAT(l.OBJECT_SCHEMA, '.', l.OBJECT_NAME), \
                   IF(m.OBJECT_TYPE = 'TABLE', CONCAT(m.OBJECT_SCHEMA, '.', m.OBJECT_NAME), NULL))",
        lock_type: "l.LOCK_TYPE",
        mode: "COALESCE(l.LOCK_MODE, m.LOCK_TYPE)",
        joins: "LEFT JOIN performance_schema.data_locks l ON l.ENGINE_LOCK_ID = t.trx_requested_lock_id \
                LEFT JOIN performance_schema.threads o ON o.PROCESSLIST_ID = p.ID \
                LEFT JOIN performance_schema.metadata_locks m \
                ON m.OWNER_THREAD_ID = o.THREAD_ID AND m.LOCK_STATUS = 'PENDING'",
    }
}

// MySQL before 8.0, and every MariaDB.
fn information_schema_locks() -> LockSource {
    LockSource {
        blockers: "(SELECT GROUP_CONCAT(DISTINCT b.trx_mysql_thread_id) FROM information_schema.INNODB_LOCK_WAITS w \
                   JOIN information_schema.INNODB_TRX b ON b.trx_id = w.blocking_trx_id \
                   WHERE w.requesting_trx_id = t.trx_id)"
            .to_owned(),
        relation: "REPLACE(l.lock_table, '`', '')",
        lock_type: "l.lock_type",
        mode: "l.lock_mode",
        joins: "LEFT JOIN information_schema.INNODB_LOCKS l ON l.lock_id = t.trx_requested_lock_id",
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

    fn of_release(flavour: MySqlFlavour, (major, minor, patch): (u32, u32, u32)) -> MySqlDialect {
        MySqlDialect::new(flavour, &ServerInfo::new("", "", major, minor, patch))
    }

    #[test]
    fn the_uptime_is_read_where_the_release_keeps_it() {
        for (flavour, version, table) in [
            (MySqlFlavour::MySql, (5, 7, 6), "performance_schema.global_status"),
            (MySqlFlavour::MySql, (8, 4, 0), "performance_schema.global_status"),
            (MySqlFlavour::MySql, (5, 6, 51), "information_schema.GLOBAL_STATUS"),
            (MySqlFlavour::MariaDb, (11, 4, 0), "information_schema.GLOBAL_STATUS"),
        ] {
            let dialect = of_release(flavour, version);
            assert!(dialect.processes_sql().contains(table), "{flavour:?} {version:?}");
            assert!(
                dialect.uptime_sql().is_some_and(|sql| sql.contains(table)),
                "{flavour:?} {version:?}"
            );
        }
    }

    #[test]
    fn lock_waits_are_read_where_the_release_keeps_them() {
        let waits = |flavour, version| of_release(flavour, version).lock_waits_sql();
        for (flavour, version, kept, removed) in [
            (MySqlFlavour::MySql, (8, 0, 36), "data_lock_waits", "INNODB_LOCK_WAITS"),
            (MySqlFlavour::MySql, (5, 7, 44), "INNODB_LOCK_WAITS", "data_lock_waits"),
            (
                MySqlFlavour::MariaDb,
                (11, 4, 0),
                "INNODB_LOCK_WAITS",
                "data_lock_waits",
            ),
        ] {
            let sql = waits(flavour, version).expect("a statement");
            assert!(sql.contains(kept), "{flavour:?} {version:?}");
            assert!(!sql.contains(removed), "{flavour:?} {version:?}");
        }
        assert_eq!(waits(MySqlFlavour::StarRocks, (5, 1, 0)), None);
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
