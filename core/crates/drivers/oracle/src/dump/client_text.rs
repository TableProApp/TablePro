use tablepro_core::dump::{DumpStatement, TableScript};
use tablepro_core::meta::{ObjectInfo, ObjectKind};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};
use tablepro_core::{DriverError, UnsupportedFeature};

use super::{MATERIALIZED_VIEW_INDEX, ViewText, qualified, view_definition};
use crate::catalog::{indexes, object_definition};
use crate::server::{Relation, Server};
use crate::session::Session;

// One object that is no table, with the indexes of a materialized view after it.
pub(crate) fn read_object_script(
    session: &Session<'_>,
    server: &Server,
    object: &ObjectInfo,
) -> Result<Option<TableScript>, DriverError> {
    let relation = Relation {
        owner: server.owner(object.schema.as_deref()),
        name: object.name.clone(),
    };
    let view = match object.kind {
        ObjectKind::View => Some(ViewText::View),
        ObjectKind::MaterializedView => Some(ViewText::MaterializedAlone),
        _ => None,
    };
    let create = match view {
        Some(what) => view_definition(session, server, &relation, what)?.map(|view| {
            let create = DumpStatement::new(view.sql);
            std::iter::once(create).chain(view.comments).collect()
        }),
        None => object_definition(session, server, object)?
            .map(|definition| statements(object.kind, definition.sql, &relation)),
    };
    let Some(create): Option<Vec<_>> = create else {
        return Ok(None);
    };
    let mut after = Vec::new();
    if object.kind == ObjectKind::MaterializedView {
        for index in indexes(session, &relation)? {
            match index.definition {
                _ if index.name.starts_with(MATERIALIZED_VIEW_INDEX) => {}
                Some(create) => after.push(DumpStatement::new(create)),
                None if index.constraint.is_some() => {}
                None => return Err(unsupported(UnsupportedFeature::IncompleteTableScript)),
            }
        }
    }
    let safe = |statements: &[DumpStatement]| {
        let safe = statements.iter().map(safe_for_client).collect::<Option<Vec<_>>>();
        safe.ok_or_else(|| unsupported(UnsupportedFeature::ScriptRunsCommands))
    };
    Ok(Some(TableScript {
        create: safe(&create)?,
        after_rows: safe(&after)?,
        foreign_keys: Vec::new(),
    }))
}

fn unsupported(feature: UnsupportedFeature) -> DriverError {
    DriverError::Unsupported { feature }
}

// A definition is one text, with a disabled trigger's ALTER after a line of its own.
fn statements(kind: ObjectKind, sql: String, object: &Relation) -> Vec<DumpStatement> {
    match kind {
        ObjectKind::Function | ObjectKind::Procedure => vec![DumpStatement::body(sql)],
        ObjectKind::Trigger => {
            let disable = format!("ALTER TRIGGER {} DISABLE", qualified(&object.owner, &object.name));
            match sql.strip_suffix(&format!("\n/\n{disable};")) {
                Some(create) => vec![DumpStatement::body(create), DumpStatement::new(disable)],
                None => vec![DumpStatement::body(sql)],
            }
        }
        _ => vec![DumpStatement::new(sql.strip_suffix(';').unwrap_or(&sql))],
    }
}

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
    fn a_disabled_trigger_is_two_statements_and_a_view_has_no_semicolon() {
        let object = Relation {
            owner: "SHOP".to_owned(),
            name: "T".to_owned(),
        };
        let trigger = "CREATE OR REPLACE TRIGGER t BEFORE INSERT ON o\nBEGIN NULL; END;";
        let disable = "ALTER TRIGGER \"SHOP\".\"T\" DISABLE";

        assert_eq!(
            statements(ObjectKind::Trigger, format!("{trigger}\n/\n{disable};"), &object),
            [DumpStatement::body(trigger), DumpStatement::new(disable)]
        );
        assert_eq!(
            statements(ObjectKind::Trigger, trigger.to_owned(), &object),
            [DumpStatement::body(trigger)]
        );
        assert_eq!(
            statements(ObjectKind::Sequence, "CREATE SEQUENCE s;".to_owned(), &object),
            [DumpStatement::new("CREATE SEQUENCE s")]
        );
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
