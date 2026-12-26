use tablepro_core::SafeModeLevel;
use tablepro_core::plan::{self, ExplainVariant};
use tablepro_core::sql_syntax::SqlGrammar;

// What Safe Mode lets an editor run do before it is sent. The editor sends its text whole, so one refused statement
// keeps the whole run back.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct RunGate {
    pub refused: bool,
    // The statements to ask about first, each as it would run.
    pub confirm: Vec<String>,
    // One of them drops or empties a table, or changes every row of one.
    pub destructive: bool,
}

impl From<plan::RunGate> for RunGate {
    fn from(gate: plan::RunGate) -> Self {
        Self {
            refused: gate.refused,
            confirm: gate.confirm,
            destructive: gate.destructive,
        }
    }
}

// Each batch is judged on its own, as the Linux app judges the batches it sends.
pub(crate) fn gate(sql: &str, grammar: SqlGrammar, level: SafeModeLevel) -> RunGate {
    plan::gate_sql(sql, grammar, level).into()
}

// A prefix variant is judged as the text it sends, a driver variant that runs the statement as the statement, and one
// that only plans it reads, unless the server runs part of it while planning. An unknown variant is the statement.
pub(crate) fn gate_explain(
    statement: &str,
    variant: Option<&ExplainVariant>,
    grammar: SqlGrammar,
    level: SafeModeLevel,
) -> RunGate {
    plan::gate_explain(statement, variant, grammar, level).into()
}

#[cfg(test)]
mod tests {
    use tablepro_core::plan::ExplainPlanFormat;

    use super::*;

    #[test]
    fn an_explain_is_judged_by_what_it_runs() {
        let format = ExplainPlanFormat::PLAIN_TEXT;
        let explain = ExplainVariant::prefix("e", "EXPLAIN", "EXPLAIN", format);
        let analyze = ExplainVariant::prefix("a", "EXPLAIN ANALYZE", "EXPLAIN ANALYZE", format);
        let estimated = ExplainVariant::driver("p", "Estimated", format, false);
        let actual = ExplainVariant::driver("r", "Actual", format, true);
        let delete = "DELETE FROM t WHERE id = 1";
        let asks = |variant: Option<&ExplainVariant>, statement: &str, grammar| {
            !gate_explain(statement, variant, grammar, SafeModeLevel::Alert)
                .confirm
                .is_empty()
        };

        assert!(!asks(Some(&explain), delete, SqlGrammar::PostgreSql));
        assert!(asks(Some(&analyze), delete, SqlGrammar::PostgreSql));
        assert!(!asks(Some(&estimated), delete, SqlGrammar::MsSql));
        assert!(asks(
            Some(&estimated),
            "SET IMPLICIT_TRANSACTIONS ON",
            SqlGrammar::MsSql
        ));
        assert!(asks(
            Some(&estimated),
            "SELECT 1\nSET IMPLICIT_TRANSACTIONS ON",
            SqlGrammar::MsSql
        ));
        assert!(!asks(Some(&estimated), "UPDATE t SET a = 1", SqlGrammar::MsSql));
        assert!(asks(Some(&actual), delete, SqlGrammar::MsSql));
        assert!(asks(None, delete, SqlGrammar::MsSql));
        assert!(
            gate_explain(delete, Some(&analyze), SqlGrammar::PostgreSql, SafeModeLevel::ReadOnly).refused,
            "read only refuses a plan that runs a write"
        );
    }

    #[test]
    fn confirm_writes_asks_about_an_update_and_runs_a_select_at_once() {
        let update = gate(
            "UPDATE t SET a = 1 WHERE id = 2",
            SqlGrammar::PostgreSql,
            SafeModeLevel::Alert,
        );
        let select = gate("SELECT * FROM t", SqlGrammar::PostgreSql, SafeModeLevel::Alert);

        assert_eq!(update.confirm, ["UPDATE t SET a = 1 WHERE id = 2"]);
        assert!(!update.destructive);
        assert!(!update.refused);
        assert_eq!(select, RunGate::default());
    }

    #[test]
    fn each_statement_of_a_script_is_asked_about_on_its_own() {
        let run = gate(
            "SELECT 1; INSERT INTO t VALUES (1); SELECT 2; DELETE FROM t",
            SqlGrammar::MySql,
            SafeModeLevel::Alert,
        );

        assert_eq!(run.confirm.len(), 2);
        assert!(run.confirm[0].starts_with("INSERT"));
        assert!(run.confirm[1].starts_with("DELETE"));
        assert!(run.destructive);
    }

    #[test]
    fn off_asks_only_before_a_destructive_statement() {
        let write = gate("INSERT INTO t VALUES (1)", SqlGrammar::Sqlite, SafeModeLevel::Silent);
        let drop = gate("DROP TABLE t", SqlGrammar::Sqlite, SafeModeLevel::Silent);

        assert_eq!(write, RunGate::default());
        assert_eq!(drop.confirm, ["DROP TABLE t"]);
        assert!(drop.destructive);
    }

    #[test]
    fn a_byte_order_mark_does_not_hide_a_sqlite_statement_from_the_question() {
        let drop = gate("\u{feff}DROP TABLE t", SqlGrammar::Sqlite, SafeModeLevel::Silent);

        assert_eq!(drop.confirm.len(), 1);
        assert!(drop.destructive);
    }

    #[test]
    fn a_repeated_batch_shows_how_many_times_it_runs() {
        let run = gate(
            "UPDATE accounts SET balance = balance - 10 WHERE id = 1\nGO 100",
            SqlGrammar::MsSql,
            SafeModeLevel::Alert,
        );

        assert_eq!(
            run.confirm,
            ["UPDATE accounts SET balance = balance - 10 WHERE id = 1\nGO 100"]
        );
    }

    #[test]
    fn read_only_keeps_back_a_script_with_one_write_and_asks_nothing() {
        let script = gate(
            "SELECT 1\nGO\nUPDATE t SET a = 1 WHERE id = 1\nGO\nSELECT 2",
            SqlGrammar::MsSql,
            SafeModeLevel::ReadOnly,
        );
        let read = gate("SELECT 1\nGO\nSELECT 2", SqlGrammar::MsSql, SafeModeLevel::ReadOnly);

        assert!(script.refused);
        assert!(script.confirm.is_empty());
        assert_eq!(read, RunGate::default());
    }

    #[test]
    fn read_only_keeps_back_a_statement_that_turns_read_only_off() {
        for (grammar, sql) in [
            (
                SqlGrammar::PostgreSql,
                "BEGIN; SET TRANSACTION READ WRITE; DELETE FROM t",
            ),
            (
                SqlGrammar::PostgreSql,
                "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            ),
            (
                SqlGrammar::PostgreSql,
                "SELECT set_config('default_transaction_read_only', 'off', false)",
            ),
            (SqlGrammar::MySql, "SET SESSION transaction_read_only = 0"),
            (SqlGrammar::MySql, "START TRANSACTION READ WRITE"),
        ] {
            assert!(
                gate(sql, grammar, SafeModeLevel::ReadOnly).refused,
                "{grammar:?}: {sql}"
            );
        }
    }

    #[test]
    fn a_mysql_executable_comment_is_read_as_the_server_reads_it() {
        // MySQL 8.0 skips the second comment past its nested `/* */` and runs the DROP after it.
        let script = "/*!40103 SET TIME_ZONE='+00:00' */;\nSELECT 1 /*!99999 /* */ ' */ ; DROP TABLE orders; -- '";

        let off = gate(script, SqlGrammar::MySql, SafeModeLevel::Silent);
        let read_only = gate(script, SqlGrammar::MySql, SafeModeLevel::ReadOnly);

        assert_eq!(off.confirm, ["SELECT 1 /*!99999 /* */ ' */ ; DROP TABLE orders; -- '"]);
        assert!(off.destructive);
        assert!(read_only.refused);
    }

    #[test]
    fn a_text_only_the_whole_reading_shows_a_drop_in_is_asked_about_as_it_is_sent() {
        // A PostgreSQL session can turn backslash escapes on, and then the first string runs on and DROP is code.
        let sql = "SELECT 'x\\'; SELECT '; DROP TABLE t; --'";

        let run = gate(sql, SqlGrammar::PostgreSql, SafeModeLevel::Alert);

        assert_eq!(run.confirm, [sql]);
        assert!(run.destructive);
    }

    #[test]
    fn a_mysql_read_script_with_delimiter_lines_runs_at_every_level_that_lets_reads_through() {
        let script = "DELIMITER //\nSELECT 1//\nDELIMITER ;\nSELECT 2;";

        for level in SafeModeLevel::ALL {
            let run = gate(script, SqlGrammar::MySql, level);
            match level.confirms_reads() {
                true => assert!(!run.confirm.is_empty() && !run.refused, "{level:?}"),
                false => assert_eq!(run, RunGate::default(), "{level:?}"),
            }
        }
    }
}
