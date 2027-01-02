use super::AppSqlError;
use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind, mysql_statements};

// What a statement of MySQL's that holds other statements opens with. Only the server knows where such a one ends.
const MYSQL_BODY_OPENERS: [&str; 9] = [
    "CREATE", "ALTER", "BEGIN", "DECLARE", "IF", "CASE", "LOOP", "REPEAT", "WHILE",
];

// An app asks its own lexer what a text does before it sends it. Text the engine reads as more statements than the app
// did would run ones nobody was asked about.
pub fn one_statement(sql: &str, grammar: SqlGrammar) -> Result<(), AppSqlError> {
    let plan = plan(sql, grammar);
    let runs: u64 = plan.batches().iter().map(|batch| u64::from(batch.repeat.get())).sum();
    let ends_on_the_server = || grammar.lexes_like() == SqlGrammar::MySql && mysql_statements(sql, &plan).is_none();
    if runs <= 1 || (ends_on_the_server() && opens_mysql_body(sql, &plan)) {
        return Ok(());
    }
    Err(AppSqlError::SeveralStatements)
}

// `condition` where it will stand, since what a text is hangs on what comes before it.
pub(super) fn goes_on_after(condition: &str, grammar: SqlGrammar) -> Result<(), AppSqlError> {
    let ends = |kind| matches!(kind, ScriptTokenKind::Semicolon | ScriptTokenKind::Directive);
    let sql = format!("SELECT * FROM t WHERE {condition}");
    match plan(&sql, grammar).tokens(0..sql.len()).any(|token| ends(token.kind)) {
        true => Err(AppSqlError::ConditionEndsStatement),
        false => Ok(()),
    }
}

pub(crate) fn ends_in_line_comment(sql: &str, grammar: SqlGrammar) -> bool {
    let last = plan(sql, grammar).tokens(0..sql.len()).last();
    last.is_some_and(|token| token.kind == ScriptTokenKind::LineComment)
}

fn opens_mysql_body(sql: &str, plan: &ScriptPlan) -> bool {
    let first = plan
        .tokens(0..sql.len())
        .find(|token| !token.kind.is_trivia() && token.kind != ScriptTokenKind::ExecutableMarker);
    let word = first.and_then(|token| sql.get(token.range)).unwrap_or_default();
    MYSQL_BODY_OPENERS
        .iter()
        .any(|opener| word.eq_ignore_ascii_case(opener))
}

fn plan(sql: &str, grammar: SqlGrammar) -> ScriptPlan {
    ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [SqlGrammar; 8] = [
        SqlGrammar::PostgreSql,
        SqlGrammar::MySql,
        SqlGrammar::Sqlite,
        SqlGrammar::MsSql,
        SqlGrammar::ClickHouse,
        SqlGrammar::DuckDb,
        SqlGrammar::Cql,
        SqlGrammar::Oracle,
    ];

    fn refused(sql: &str, grammar: SqlGrammar) -> bool {
        one_statement(sql, grammar) == Err(AppSqlError::SeveralStatements)
    }

    #[test]
    fn a_statement_only_the_engine_sees_is_refused() {
        for sql in [
            "SELECT 1 FROM dual \u{ff0f}*'*/; DROP TABLE t --'",
            "SELECT 1 FROM dual\n\u{c}/\nDROP TABLE t",
            "SELECT 1 FROM dual \u{ff0d}-'\n; DROP TABLE t --'",
            "BEGIN NULL; END;\n/\nDROP TABLE t",
            "SELECT 1 FROM dual; SELECT 'open",
        ] {
            assert!(refused(sql, SqlGrammar::Oracle), "{sql:?}");
        }
    }

    #[test]
    fn a_second_statement_is_refused_on_every_engine() {
        for grammar in ALL {
            let sql = match grammar {
                SqlGrammar::MsSql => "SELECT 1\nGO\nDROP TABLE t",
                _ => "SELECT 1; DROP TABLE t",
            };
            assert!(refused(sql, grammar), "{grammar:?}");
        }
        assert!(refused("INSERT INTO t VALUES (1)\nGO 100", SqlGrammar::MsSql));
        assert!(refused("GET a\nDEL a", SqlGrammar::Redis));
        assert!(refused("db.a.find(); db.a.drop()", SqlGrammar::Mongo));
    }

    #[test]
    fn one_statement_runs_with_what_stands_around_it() {
        for grammar in ALL {
            for sql in [
                "",
                "SELECT 1",
                "SELECT 1;",
                "SELECT 1;;\n",
                "SELECT ';' -- a; b",
                "/* a; b */ SELECT 1; -- c; d\n",
            ] {
                assert_eq!(one_statement(sql, grammar), Ok(()), "{grammar:?} {sql:?}");
            }
        }
        for (sql, grammar) in [
            ("BEGIN\n  NULL;\n  NULL;\nEND;\n/\n", SqlGrammar::Oracle),
            (
                "CREATE FUNCTION f RETURN NUMBER AS BEGIN RETURN 1; END;\n/",
                SqlGrammar::Oracle,
            ),
            ("SELECT 1 FROM dual\n/", SqlGrammar::Oracle),
            ("CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END", SqlGrammar::MySql),
            ("SELECT 1\nGO", SqlGrammar::MsSql),
            (
                "CREATE TRIGGER g AFTER INSERT ON t BEGIN DELETE FROM u; END;",
                SqlGrammar::Sqlite,
            ),
            ("DO $$ BEGIN PERFORM 1; END $$;", SqlGrammar::PostgreSql),
        ] {
            assert_eq!(one_statement(sql, grammar), Ok(()), "{grammar:?} {sql:?}");
        }
    }

    // StarRocks reads /*! */ and -- as comments, so a ; inside one does not split the read; a plain ; does.
    #[test]
    fn starrocks_splits_only_on_a_plain_semicolon() {
        assert!(refused("SELECT 1; SELECT 2", SqlGrammar::StarRocks));
        assert_eq!(
            one_statement("SELECT 1 /*! ; SELECT 2 */", SqlGrammar::StarRocks),
            Ok(())
        );
        assert_eq!(one_statement("SELECT 1 -- ; SELECT 2\n", SqlGrammar::StarRocks), Ok(()));
    }

    // The mysql client's split is not the server's here, so the driver sends the text whole and the server splits it.
    #[test]
    fn mysql_text_only_the_server_splits_is_one_only_where_it_has_a_body() {
        for sql in [
            "SELECT 1 AS [a;b]; DROP TABLE t",
            "SELECT 1 /*! ; DROP TABLE t */",
            "SELECT 1; SELECT 'open",
        ] {
            assert!(refused(sql, SqlGrammar::MySql), "{sql:?}");
        }
    }
}
