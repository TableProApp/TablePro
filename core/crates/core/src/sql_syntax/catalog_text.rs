//! SQL text a server's catalogue printed, compared and moved to another
//! schema by its tokens rather than by its characters.

use std::ops::Range;

use super::SqlGrammar;
use super::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};

/// The tokens of `sql` that are not blanks or comments.
pub(crate) fn tokens(sql: &str, grammar: SqlGrammar) -> Vec<(ScriptTokenKind, Range<usize>)> {
    ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar))
        .tokens(0..sql.len())
        .filter(|token| !token.kind.is_trivia())
        .map(|token| (token.kind, token.range))
        .collect()
}

/// The name a quoted identifier spells, its doubled quote read as one.
pub(crate) fn unquote(text: &str) -> String {
    let mut chars = text.chars();
    let close = match (chars.next(), chars.next_back()) {
        (Some('"'), Some('"')) => '"',
        (Some('`'), Some('`')) => '`',
        (Some('['), Some(']')) => ']',
        _ => return text.to_owned(),
    };
    let inner = text.get(1..text.len() - 1).unwrap_or(text);
    inner.replace(&format!("{close}{close}"), &close.to_string())
}

/// One token, spelled the same however the text cased a word or quoted a
/// name that needs no quotes. `fold` reads quoted names without case too.
pub(crate) fn spelled(kind: ScriptTokenKind, text: &str, grammar: SqlGrammar, fold: bool) -> String {
    match kind {
        ScriptTokenKind::Word => text.to_lowercase(),
        ScriptTokenKind::QuotedIdentifier => {
            let name = unquote(text);
            let name = if fold { name.to_lowercase() } else { name };
            let folded = |c: char| match grammar {
                SqlGrammar::Oracle if !fold => c.is_uppercase() || matches!(c, '$' | '#'),
                _ => c.is_lowercase(),
            };
            let plain = name.chars().all(|c| c == '_' || c.is_ascii_digit() || folded(c));
            match plain && !name.is_empty() {
                true => name.to_lowercase(),
                false => format!("\"{}\"", name.replace('"', "\"\"")),
            }
        }
        _ => text.to_owned(),
    }
}

/// `sql` with each token as `spelled` writes it and one space between
/// two, so two texts that say the same compare equal.
pub(crate) fn normal_form(sql: &str, grammar: SqlGrammar, fold: bool) -> String {
    tokens(sql, grammar)
        .into_iter()
        .filter_map(|(kind, range)| sql.get(range).map(|text| spelled(kind, text, grammar, fold)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `normal_form` without the schema a name is qualified with: the same
/// type can be installed in another schema on the other side.
pub(crate) fn unqualified_form(sql: &str, grammar: SqlGrammar, fold: bool) -> String {
    let tokens = tokens(sql, grammar);
    let mut parts = Vec::with_capacity(tokens.len());
    for (at, (kind, range)) in tokens.iter().enumerate() {
        let qualifier = is_name(*kind) && is_dot(sql, tokens.get(at + 1));
        let after_qualifier = is_dot(sql, tokens.get(at)) && at > 0 && is_name(tokens[at - 1].0);
        if !qualifier && !after_qualifier {
            parts.extend(sql.get(range.clone()).map(|text| spelled(*kind, text, grammar, fold)));
        }
    }
    parts.join(" ")
}

/// `sql` with every name qualified by the schema `from` qualified by
/// `quoted_to` instead. PostgreSQL names a sequence inside a string,
/// `'app.ids'::regclass`, which is a name as well.
pub(crate) fn moved_to_schema(sql: &str, grammar: SqlGrammar, from: &str, quoted_to: &str) -> String {
    let tokens = tokens(sql, grammar);
    let mut moved = String::with_capacity(sql.len());
    let mut copied = 0;
    for (at, (kind, range)) in tokens.iter().enumerate() {
        let Some(text) = sql.get(range.clone()) else {
            continue;
        };
        let replacement = match kind {
            ScriptTokenKind::Word | ScriptTokenKind::QuotedIdentifier => {
                let first = at == 0 || !is_dot(sql, tokens.get(at - 1));
                let same = match kind {
                    ScriptTokenKind::Word => text.eq_ignore_ascii_case(from),
                    _ => unquote(text) == from,
                };
                (first && same && is_dot(sql, tokens.get(at + 1))).then(|| quoted_to.to_owned())
            }
            ScriptTokenKind::StringLiteral if names_relation(sql.get(range.end..).unwrap_or_default()) => text
                .strip_prefix('\'')
                .and_then(|text| text.strip_suffix('\''))
                .map(|name| moved_to_schema(&name.replace("''", "'"), grammar, from, quoted_to))
                .map(|name| format!("'{}'", name.replace('\'', "''"))),
            _ => None,
        };
        if let Some(replacement) = replacement {
            moved.push_str(sql.get(copied..range.start).unwrap_or_default());
            moved.push_str(&replacement);
            copied = range.end;
        }
    }
    moved.push_str(sql.get(copied..).unwrap_or_default());
    moved
}

/// `sql` with each name `renamed` knows written as it gives, quoted.
pub(crate) fn with_names(sql: &str, grammar: SqlGrammar, renamed: impl Fn(&str) -> Option<String>) -> String {
    let mut text = sql.to_owned();
    for (kind, range) in tokens(sql, grammar)
        .into_iter()
        .rev()
        .filter(|(kind, _)| is_name(*kind))
    {
        let name = sql.get(range.clone()).map(|name| match kind {
            ScriptTokenKind::QuotedIdentifier => unquote(name),
            _ if grammar == SqlGrammar::Oracle => name.to_uppercase(),
            _ => name.to_owned(),
        });
        if let Some(name) = name.and_then(|name| renamed(&name)) {
            text.replace_range(range, &name);
        }
    }
    text
}

fn names_relation(rest: &str) -> bool {
    rest.trim_start().strip_prefix("::").is_some_and(|cast| {
        let cast = cast.trim_start();
        cast.strip_prefix("pg_catalog.").unwrap_or(cast).starts_with("regclass")
    })
}

fn is_name(kind: ScriptTokenKind) -> bool {
    matches!(kind, ScriptTokenKind::Word | ScriptTokenKind::QuotedIdentifier)
}

fn is_dot(sql: &str, token: Option<&(ScriptTokenKind, Range<usize>)>) -> bool {
    token.is_some_and(|(kind, range)| *kind == ScriptTokenKind::Punct && sql.get(range.clone()) == Some("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PG: SqlGrammar = SqlGrammar::PostgreSql;

    #[test]
    fn text_that_says_the_same_has_one_normal_form() {
        assert_eq!(
            normal_form("DELETED_AT   IS NULL", PG, true),
            normal_form("\"deleted_at\" is null", PG, true)
        );
        assert_ne!(normal_form("a = 'X'", PG, true), normal_form("a = 'x'", PG, true));
        assert_ne!(normal_form("\"Email\"", PG, false), normal_form("email", PG, false));
        assert_eq!(normal_form("\"Email\"", PG, true), normal_form("email", PG, true));
    }

    #[test]
    fn oracle_stores_a_bare_name_in_upper_case() {
        let form = |sql: &str| normal_form(sql, SqlGrammar::Oracle, false);

        assert_eq!(form("\"TOTAL$2\" > 0"), form("total$2 > 0"));
        assert_ne!(form("\"total\" > 0"), form("total > 0"));
        assert_eq!(
            normal_form("\"total\" > 0", SqlGrammar::Oracle, true),
            normal_form("TOTAL > 0", SqlGrammar::Oracle, true)
        );
        let renamed = |name: &str| (name == "TOTAL").then(|| "\"SUM\"".to_owned());
        assert_eq!(
            with_names("total > \"total\"", SqlGrammar::Oracle, renamed),
            "\"SUM\" > \"total\""
        );
    }

    #[test]
    fn a_type_reads_the_same_from_any_schema() {
        assert_eq!(
            unqualified_form("public.geometry(Point,4326)", PG, true),
            unqualified_form("\"extensions\".geometry(Point,4326)", PG, true)
        );
        assert_ne!(
            unqualified_form("numeric(10,2)", PG, true),
            unqualified_form("numeric(12,2)", PG, true)
        );
    }

    #[test]
    fn a_name_is_replaced_and_a_string_with_its_letters_is_not() {
        let renamed = |name: &str| (name == "Email").then(|| "\"email\"".to_owned());

        assert_eq!(
            with_names("lower(\"Email\") <> 'Email'", PG, renamed),
            "lower(\"email\") <> 'Email'"
        );
    }

    #[test]
    fn only_the_schema_itself_moves() {
        let moved = |sql: &str| moved_to_schema(sql, PG, "staging", "\"live\"");

        assert_eq!(moved("'new'::staging.status"), "'new'::\"live\".status");
        assert_eq!(moved("\"staging\".\"Status\"[]"), "\"live\".\"Status\"[]");
        assert_eq!(
            moved("nextval('staging.ids'::regclass)"),
            "nextval('\"live\".ids'::regclass)"
        );
        for kept in [
            "'staging.x'::text",
            "public.staging",
            "staging",
            "other.staging.x",
            "staging_2.status",
        ] {
            assert_eq!(moved(kept), kept);
        }
        assert_eq!(
            moved_to_schema("([staging].[next_code]())", SqlGrammar::MsSql, "staging", "[live]"),
            "([live].[next_code]())"
        );
    }
}
