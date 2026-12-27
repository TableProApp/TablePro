use tablepro_core::dump::DumpStatement;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};

// SQL*Plus reads a file by the line, a line of a string or a comment too. One that is only `/` or `.` ends the
// statement, and so does a blank line or a closing `;` outside a program; what follows is then a command, and HOST is
// one. A `#` starts a command inside the statement, a line that starts with `@` is replaced by the file it names, and a
// closing `-` is dropped. A comment is reworded, and `None` says the text can't be.
pub(super) fn safe_for_client(statement: &DumpStatement) -> Option<DumpStatement> {
    let sql = &statement.sql;
    let plan = ScriptPlan::build(
        sql,
        SqlGrammar::Oracle,
        LexicalSettings::default_for(SqlGrammar::Oracle),
    );
    if !statement.body
        && plan
            .tokens(0..sql.len())
            .any(|token| token.kind == ScriptTokenKind::Semicolon)
    {
        return None;
    }
    let kind_at = |at: usize| plan.tokens(at..at + 1).next().map(|token| token.kind);
    let is_comment = |at: usize| kind_at(at).is_some_and(|kind| kind.is_trivia());

    let mut text = String::with_capacity(sql.len());
    let mut next = 0;
    for line in sql.split_inclusive('\n') {
        let start = next;
        next += line.len();
        let shown = line.trim();
        if shown.is_empty() {
            match (statement.body, is_comment(start)) {
                (true, _) => text.push_str(line),
                (false, true) => {}
                (false, false) => return None,
            }
            continue;
        }
        let end = line.trim_end().len();
        let last = start + line.floor_char_boundary(end - 1);
        if line.starts_with('#') {
            if !is_comment(start) {
                return None;
            }
            text.push(' ');
        } else if shown.starts_with('@') {
            let first = start + line.len() - line.trim_start().len();
            match kind_at(first) {
                Some(ScriptTokenKind::Punct) => text.push_str("/**/"),
                _ if is_comment(first) => text.push_str(". "),
                _ => return None,
            }
        }
        text.push_str(&line[..end]);
        if matches!(shown, "/" | ".") || (!statement.body && shown.ends_with(';')) {
            if !is_comment(last) {
                return None;
            }
            text.push_str(" .");
        } else if !statement.body && shown.ends_with('-') && !is_comment(last) {
            if kind_at(last) != Some(ScriptTokenKind::Punct) {
                return None;
            }
            text.push_str(" /**/");
        }
        text.push_str(&line[end..]);
    }
    Some(DumpStatement {
        sql: text,
        body: statement.body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sql(text: &str) -> Option<String> {
        safe_for_client(&DumpStatement::new(text)).map(|statement| statement.sql)
    }

    fn program(text: &str) -> Option<String> {
        safe_for_client(&DumpStatement::body(text)).map(|statement| statement.sql)
    }

    #[test]
    fn a_string_or_a_name_that_would_run_a_command_is_refused() {
        for line in [
            "/",
            "  /  ",
            ".",
            "#HOST id",
            "@x.sql",
            "  @@x.sql",
            "x;",
            "x;  ",
            "",
            "   ",
            "x -",
        ] {
            for quote in ['\'', '"'] {
                let text = format!("CREATE VIEW v AS SELECT {quote}a\n{line}\nHOST id\n{quote} FROM dual");
                assert_eq!(sql(&text), None, "{text}");
            }
        }
        for line in ["/", ".", "#HOST id", "@x.sql", "\t@x.sql"] {
            let text = format!("CREATE PROCEDURE p IS a CLOB := 'a\n{line}\nHOST id\n'; BEGIN NULL; END;");
            assert_eq!(program(&text), None, "{text}");
        }
    }

    #[test]
    fn a_comment_is_reworded() {
        assert_eq!(
            sql("SELECT 1 -- old;\n/*\n/\n#x\n\n*/ FROM dual\n\nWHERE 1 = 1").as_deref(),
            Some("SELECT 1 -- old; .\n/*\n/ .\n #x\n*/ FROM dual\nWHERE 1 = 1")
        );
        assert_eq!(
            program("FUNCTION f IS /*\n#\n.\n*/\n\nBEGIN\n  NULL;\nEND;").as_deref(),
            Some("FUNCTION f IS /*\n #\n. .\n*/\n\nBEGIN\n  NULL;\nEND;")
        );
    }

    #[test]
    fn a_line_no_longer_starts_with_the_name_of_a_file() {
        assert_eq!(
            sql("SELECT 1 /*\n@x.sql\n  @@x.sql\n*/ FROM t\n  @remote").as_deref(),
            Some("SELECT 1 /*\n. @x.sql\n.   @@x.sql\n*/ FROM t\n/**/  @remote")
        );
        assert_eq!(
            program("FUNCTION f IS /*\n@x.sql\n*/ BEGIN NULL; END;").as_deref(),
            Some("FUNCTION f IS /*\n. @x.sql\n*/ BEGIN NULL; END;")
        );
    }

    #[test]
    fn a_minus_at_the_end_of_a_line_is_kept() {
        assert_eq!(
            sql("SELECT a -\nb FROM t").as_deref(),
            Some("SELECT a - /**/\nb FROM t")
        );
        let comment = "SELECT a -- b ---\nFROM t";
        assert_eq!(sql(comment).as_deref(), Some(comment));
        let text = "FUNCTION f IS BEGIN RETURN 5 -\n3; END;";
        assert_eq!(program(text).as_deref(), Some(text));
    }

    #[test]
    fn a_function_inside_a_query_is_refused() {
        assert_eq!(
            sql("CREATE VIEW v AS WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual"),
            None
        );
    }

    #[test]
    fn a_line_of_another_alphabet_is_kept() {
        let text = "SELECT 'Tố\nỐ' FROM dual";
        assert_eq!(sql(text).as_deref(), Some(text));
    }
}
