//! An editor script goes one statement per round trip. Sent whole, the
//! server starts each next statement once the last one's result is
//! written, read or not, so a KILL that misses lets the rest run.

use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, mysql_statements};

/// Split where the client splits a script of this grammar (`mysql_statements`
/// reads the plan's tokens), or the whole text where only the server can.
pub(crate) fn texts(sql: &str, grammar: SqlGrammar) -> Vec<&str> {
    let plan = ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar));
    match mysql_statements(sql, &plan) {
        Some(units) => units.into_iter().filter_map(|unit| sql.get(unit)).collect(),
        None => vec![sql],
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::app_sql::one_statement;
    use tablepro_core::script_run::plan_script;
    use tablepro_core::sql_syntax::SqlGrammar;

    // The cases below pin the MySQL split; StarRocks has its own test.
    fn texts(sql: &str) -> Vec<&str> {
        super::texts(sql, SqlGrammar::MySql)
    }

    // The editor run splits by the session's grammar, so its parts agree with the gate for that grammar. MySQL
    // needs a blank after `--`, so `--;` is not a comment and the `;` splits; StarRocks reads `--;` as a comment.
    #[test]
    fn the_run_splits_a_dash_dash_comment_by_grammar() {
        assert_eq!(super::texts("SELECT 1 --; SELECT 2", SqlGrammar::MySql).len(), 2);
        assert_eq!(
            super::texts("SELECT 1 --; SELECT 2", SqlGrammar::StarRocks),
            ["SELECT 1 --; SELECT 2"]
        );
        for grammar in [SqlGrammar::MySql, SqlGrammar::StarRocks] {
            for sql in ["SELECT 1 --; SELECT 2", "SELECT 1; SELECT 2", "SELECT 1"] {
                let one_part = super::texts(sql, grammar).len() == 1;
                assert_eq!(one_part, one_statement(sql, grammar).is_ok(), "{grammar:?} {sql:?}");
            }
        }
    }

    // `the_editor_the_caret_and_safe_mode_split_a_text_alike` compares the other readers of a text.
    #[test]
    fn the_driver_splits_a_text_as_run_all_does() {
        for grammar in [SqlGrammar::MySql, SqlGrammar::StarRocks] {
            for sql in [
                "SELECT 1 # one; two\n;SELECT 2",
                "SELECT 1 --1; SELECT 2\n;SELECT 3",
                "SELECT 1 -- one\n;SELECT 2",
                "SELECT 1 /*! ; SELECT 2 */;SELECT 3",
            ] {
                let plan = plan_script(sql, grammar, 0);
                let run_all: Vec<&str> = plan.batches.iter().map(|planned| planned.batch.text.as_str()).collect();
                let driver: Vec<&str> = super::texts(sql, grammar).into_iter().map(str::trim).collect();
                assert_eq!(driver, run_all, "{grammar:?} {sql:?}");
            }
        }
    }

    #[test]
    fn a_plain_script_goes_one_statement_at_a_time() {
        assert_eq!(texts("SELECT 1; SELECT 2"), ["SELECT 1", "SELECT 2"]);
        assert_eq!(
            texts("BEGIN;\nINSERT INTO t VALUES (';');\n-- done\nCOMMIT;"),
            ["BEGIN", "INSERT INTO t VALUES (';')", "COMMIT"]
        );
        assert_eq!(texts("BEGIN WORK; SELECT 1"), ["BEGIN WORK", "SELECT 1"]);
        assert_eq!(texts("XA BEGIN 'x'; SELECT 1"), ["XA BEGIN 'x'", "SELECT 1"]);
        assert_eq!(
            texts("SET @a := -1; SELECT @@session.sql_mode, j->>'$.x' FROM t WHERE a <> 2 OR b IS NULL"),
            [
                "SET @a := -1",
                "SELECT @@session.sql_mode, j->>'$.x' FROM t WHERE a <> 2 OR b IS NULL"
            ]
        );
        assert_eq!(
            texts("CREATE TABLE t (id int); DROP PROCEDURE p"),
            ["CREATE TABLE t (id int)", "DROP PROCEDURE p"]
        );
        assert_eq!(
            texts(
                "CREATE TABLE x (event int); CREATE DEFINER = admin@localhost SQL SECURITY INVOKER VIEW v AS SELECT 1"
            ),
            [
                "CREATE TABLE x (event int)",
                "CREATE DEFINER = admin@localhost SQL SECURITY INVOKER VIEW v AS SELECT 1"
            ]
        );
    }

    #[test]
    fn one_statement_goes_as_written() {
        for script in [
            "-- note\n/* plain */ ;;",
            "SELECT 1;\n-- trailing",
            "SELECT 'a\\'; SELECT 'b -- ';",
            "/*M!100100 SET @a = 1 */",
        ] {
            assert_eq!(texts(script), [script], "{script}");
        }
    }

    #[test]
    fn delimiter_scripts_split_where_the_client_would() {
        let script = "DELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END//\nDELIMITER ;\nCALL p();";

        assert_eq!(
            texts(script),
            ["CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END", "CALL p()"]
        );
    }

    /// mysqldump writes a trigger as a run of `/*!` comments, which the
    /// server runs.
    #[test]
    fn executable_comments_are_sent() {
        let dump = "DELIMITER ;;\n/*!50003 CREATE*/ /*!50003 TRIGGER t1 BEFORE INSERT ON t FOR EACH ROW \
                    BEGIN SET NEW.a = 1; END */;;\nDELIMITER ;\n/*!40101 SET NAMES utf8mb4 */;";

        assert_eq!(
            texts(dump),
            [
                "/*!50003 CREATE*/ /*!50003 TRIGGER t1 BEFORE INSERT ON t FOR EACH ROW BEGIN SET NEW.a = 1; END */",
                "/*!40101 SET NAMES utf8mb4 */"
            ]
        );
    }

    #[test]
    fn a_body_only_the_server_can_end_goes_whole() {
        let whole = [
            "CREATE TABLE tt (a int); CREATE TRIGGER b BEFORE INSERT ON tt FOR EACH ROW BEGIN SET NEW.a = 1; END",
            "CREATE DEFINER = admin@localhost PROCEDURE p() IF 1 THEN SELECT 1; END IF",
            "ALTER EVENT e DO BEGIN DELETE FROM t; END",
            "CREATE OR REPLACE DEFINER = 'a'@'%' AGGREGATE FUNCTION f(x int) RETURNS int BEGIN RETURN 1; END",
            "CREATE DEFINER = CURRENT_USER() TRIGGER g BEFORE INSERT ON t FOR EACH ROW BEGIN SET NEW.id = 1; END",
            "CREATE DEFINER=root@127.0.0.1 PROCEDURE p() BEGIN SELECT 1; END",
            "CREATE DEFINER = CURRENT_USER( ) PROCEDURE p() BEGIN SELECT 1; SELECT 2; END",
            "CREATE DEFINER = 'a' @ 'b' EVENT e ON SCHEDULE EVERY 1 DAY DO BEGIN DELETE FROM t; END",
            "CREATE DEFINER = user@localhost PROCEDURE p() BEGIN SELECT 1; END",
            "/*!40101 SET NAMES utf8mb4 */; SELECT 1",
            "BEGIN NOT ATOMIC SELECT 1; END",
            "IF 1 THEN SELECT 1; END IF",
            "WHILE @a < 3 DO SET @a = @a + 1; END WHILE",
            "l1: LOOP LEAVE l1; END LOOP",
            "`l1`: BEGIN NOT ATOMIC SELECT 1; END",
            "SELECT 1 /*! ; DELETE FROM t */; SELECT 2",
            "SELECT 'a\\'; DELETE FROM t; SELECT \\''; SELECT 1",
            "SELECT 1 AS [a;b]; SELECT 2",
            "SELECT $$a;b$$; SELECT 1",
            "SELECT {d '2020-01-01'}; SELECT 1",
            "BEGIN \"p\"(); END",
            "(SELECT 1); DELETE FROM t",
        ];

        for script in whole {
            assert_eq!(texts(script), [script], "{script}");
        }
    }

    #[test]
    fn unterminated_text_goes_whole() {
        assert_eq!(texts("SELECT 1; SELECT 'open"), ["SELECT 1; SELECT 'open"]);
    }
}
