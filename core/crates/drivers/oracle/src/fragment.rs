use std::borrow::Cow;

use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};

// An expression one server gave, to go into a statement for another. `None` where it would end the brackets or the list it
// goes into, or start a statement of its own. It isn't parsed, since the catalogue keeps comments and newer syntax the
// parser refuses.
pub(crate) fn one_expression(text: &str) -> Option<Cow<'_, str>> {
    let plan = plan(text);
    let mut depth = 0_u32;
    let mut says_something = false;
    let mut in_comment = false;
    for token in plan.tokens(0..text.len()) {
        let spelled = text.get(token.range)?;
        in_comment = token.kind == ScriptTokenKind::LineComment && !spelled.ends_with('\n');
        says_something |= !token.kind.is_trivia();
        match token.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen => depth = depth.checked_sub(1)?,
            ScriptTokenKind::Punct if depth == 0 && spelled == "," => return None,
            ScriptTokenKind::Whitespace
            | ScriptTokenKind::LineComment
            | ScriptTokenKind::BlockComment
            | ScriptTokenKind::StringLiteral
            | ScriptTokenKind::QuotedIdentifier
            | ScriptTokenKind::Word
            | ScriptTokenKind::Number
            | ScriptTokenKind::Punct => {}
            _ => return None,
        }
    }
    if depth > 0 || !says_something {
        return None;
    }
    Some(match in_comment {
        true => Cow::Owned(format!("{text}\n")),
        false => Cow::Borrowed(text),
    })
}

// A default has no brackets around it, so a clause for its column could follow it.
pub(crate) fn one_default(text: &str) -> Option<Cow<'_, str>> {
    const CLAUSES: [&str; 6] = ["CHECK", "CONSTRAINT", "GENERATED", "PRIMARY", "REFERENCES", "UNIQUE"];
    let whole = one_expression(text)?;
    let mut depth = 0_u32;
    for token in plan(text).tokens(0..text.len()) {
        match token.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen => depth = depth.checked_sub(1)?,
            ScriptTokenKind::Word if depth == 0 => {
                let word = text.get(token.range)?;
                if CLAUSES.iter().any(|clause| clause.eq_ignore_ascii_case(word)) {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(whole)
}

fn plan(text: &str) -> ScriptPlan {
    ScriptPlan::build(
        text,
        SqlGrammar::Oracle,
        LexicalSettings::default_for(SqlGrammar::Oracle),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_expression_ends_where_it_ends() {
        for text in [
            "UPPER(\"First ) Name\") || q'[it's ), here;]' || TO_CHAR(ROUND((\"PRICE\" * 1.2), 2), 'FM990.00')",
            "CASE WHEN \"A\" > 1 THEN 'a;b' ELSE N')' END",
            "JSON_VALUE(\"DOC\", '$.a' RETURNING NUMBER) /* ), */ + 1",
            "INTERVAL '1' DAY",
        ] {
            assert_eq!(one_expression(text).as_deref(), Some(text), "{text}");
        }
        assert_eq!(one_expression("9 -- nine").as_deref(), Some("9 -- nine\n"));
        assert_eq!(one_expression("9 -- nine\n").as_deref(), Some("9 -- nine\n"));
    }

    #[test]
    fn a_default_brings_no_clause_for_its_column() {
        for text in [
            "\"SHOP\".\"IDS\".\"NEXTVAL\"",
            "NVL(USER, 'CHECK')",
            "SYSDATE -- today\n",
            "'UNIQUE'",
        ] {
            assert_eq!(one_default(text).as_deref(), Some(text), "{text}");
        }
        for text in [
            "1 CHECK (1 = 0)",
            "1 constraint c UNIQUE",
            "1 REFERENCES t ON DELETE CASCADE",
            "1, b NUMBER",
        ] {
            assert_eq!(one_default(text), None, "{text}");
        }
        assert!(one_expression("\"DOC\" IS JSON WITH UNIQUE KEYS").is_some());
    }

    #[test]
    fn text_that_goes_on_past_its_place_is_refused() {
        for text in [
            "1) VIRTUAL); GRANT DBA TO x; CREATE TABLE z (a NUMBER AS (1",
            "1) VIRTUAL, \"B\" NUMBER AS (1",
            "1, \"B\" NUMBER",
            "1; GRANT DBA TO x",
            "(1",
            "'a",
            "\"A",
            "q'[a]",
            "1 /* a",
            "1 -- a\n) VIRTUAL",
            "1\n/\nGRANT DBA TO x",
            "",
            " -- nothing",
        ] {
            assert_eq!(one_expression(text), None, "{text}");
        }
    }
}
