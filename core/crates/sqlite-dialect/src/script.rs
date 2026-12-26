use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{
    LexicalSettings, OpenConstruct, ScriptDiagnostic, ScriptPlan, ScriptTokenKind,
};

/// The statements of a script, split where SQLite itself would end one
/// (a trigger body's semicolons do not end it).
///
/// An unterminated string, identifier or comment runs to the end of the
/// text. The statements before it still run one at a time, and the one
/// it opens goes to SQLite as it stands, so the error is SQLite's own.
/// Sent whole, the script would run as one statement under the first
/// statement's columns. SQLite reads an open comment as a comment, so
/// only the text before one is sent.
pub fn split_statements(sql: &str) -> Vec<&str> {
    let plan = script_plan(sql);
    let open = plan
        .diagnostics()
        .iter()
        .map(|ScriptDiagnostic::Unterminated { construct, start }| (*start, *construct))
        .min_by_key(|(start, _)| *start);
    let (open_at, tail_end) = match open {
        Some((start, OpenConstruct::BlockComment)) => (start, start),
        Some((start, _)) => (start, sql.len()),
        None => (sql.len(), sql.len()),
    };
    let mut statements = Vec::with_capacity(plan.statements().len());
    for statement in plan.statements() {
        if statement.range.end <= open_at {
            statements.push(statement.text(sql));
            continue;
        }
        let tail = sql.get(statement.range.start..tail_end).unwrap_or_default().trim_end();
        if !tail.is_empty() {
            statements.push(tail);
        }
        break;
    }
    statements
}

/// Whether SQLite's change count describes this statement. It counts
/// only INSERT, UPDATE and DELETE, and after anything else still holds
/// the count of the last one of those.
pub fn reports_changes(sql: &str) -> bool {
    first_word(sql).is_some_and(|word| {
        ["INSERT", "UPDATE", "DELETE", "REPLACE", "WITH"]
            .iter()
            .any(|keyword| word.eq_ignore_ascii_case(keyword))
    })
}

/// Where each statement and token of `sql` starts and ends, as SQLite reads it.
pub fn script_plan(sql: &str) -> ScriptPlan {
    ScriptPlan::build(
        sql,
        SqlGrammar::Sqlite,
        LexicalSettings::default_for(SqlGrammar::Sqlite),
    )
}

/// The statement's first word, past comments.
pub fn first_word(sql: &str) -> Option<&str> {
    script_plan(sql)
        .tokens(0..sql.len())
        .find(|token| !token.kind.is_trivia())
        .filter(|token| token.kind == ScriptTokenKind::Word)
        .and_then(|token| sql.get(token.range))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trigger_body_stays_one_statement() {
        let script = "CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; SELECT 2; END; SELECT 3;";

        let statements = split_statements(script);

        assert_eq!(statements.len(), 2, "{statements:?}");
        assert!(statements[0].starts_with("CREATE TRIGGER"));
        assert!(statements[1].starts_with("SELECT 3"));
    }

    #[test]
    fn an_unfinished_script_goes_to_sqlite_whole() {
        assert_eq!(split_statements("SELECT 'open"), ["SELECT 'open"]);
        assert!(split_statements("  -- only a comment\n").is_empty());
    }

    #[test]
    fn statements_before_an_unfinished_one_still_run_alone() {
        assert_eq!(
            split_statements("SELECT 1 AS a; SELECT 2 AS b, 3 AS c /* open"),
            ["SELECT 1 AS a", "SELECT 2 AS b, 3 AS c"]
        );
        assert_eq!(
            split_statements("SELECT 1; SELECT 'open; still open"),
            ["SELECT 1", "SELECT 'open; still open"]
        );
        assert_eq!(split_statements("SELECT 1; /* open"), ["SELECT 1"]);
    }

    #[test]
    fn only_row_changes_report_a_change_count() {
        assert!(reports_changes("  INSERT INTO t VALUES (1)"));
        assert!(reports_changes("with x AS (SELECT 1) DELETE FROM t"));
        assert!(reports_changes("/* why */ update t SET a = 1"));
        assert!(!reports_changes("CREATE TABLE t (a)"));
        assert!(!reports_changes("PRAGMA foreign_keys = ON"));
    }
}
