// Whether the text of a query plan can hold a secret. A plan is no statement of its engine: it holds pieces of one, such
// as a view's filter with its key, inside JSON strings, XML attributes or quoted names. So nothing in it is taken for a
// quote or a comment that would hide the rest, and what cannot be read for certain counts as a secret.

use super::credential_rules::CredentialRules;
use super::{HistoryRecording, SqlGrammar, WithholdReason};

const WITHHELD: HistoryRecording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);
const UNREADABLE: HistoryRecording = HistoryRecording::Withhold(WithholdReason::Untokenizable);

/// Whether a plan of an engine of `grammar` may be kept, by the same
/// words as its statements (`SqlGrammar::history_recording`).
pub(super) fn plan_recording(grammar: SqlGrammar, rules: &CredentialRules, plan: &str) -> HistoryRecording {
    if !SqlGrammar::SQL.contains(&grammar) {
        return grammar.history_recording(plan);
    }
    let Some(plan) = unescaped(&plan.to_lowercase()) else {
        return UNREADABLE;
    };
    // `\n` is a line break to JSON and a backslash before an `n` to SQL, so the text is read both ways.
    let carries = [line_escapes_dropped(&plan), plan.replace('\\', " ")]
        .iter()
        .any(|text| carries_secret(grammar, rules, text))
        || names_a_login_in_a_url(&plan.replace('\\', ""));
    if carries { WITHHELD } else { HistoryRecording::Record }
}

fn carries_secret(grammar: SqlGrammar, rules: &CredentialRules, text: &str) -> bool {
    let words: Vec<&str> = text
        .split(|c: char| !is_word_char(c))
        .filter(|word| !word.is_empty())
        .collect();
    let holds_in_order = |wanted: &[&str]| {
        let mut words = words.iter();
        wanted
            .iter()
            .all(|wanted| words.any(|word| word.eq_ignore_ascii_case(wanted)))
    };
    rules
        .statement_prefixes
        .iter()
        .any(|prefix| holds_in_order(prefix))
        || rules.conditional_prefixes.iter().any(|(prefix, triggers)| {
            triggers
                .iter()
                .any(|trigger| holds_in_order(&[*prefix, &[*trigger]].concat()))
        })
        || rules.carriers.iter().any(|carrier| names_a_call(grammar, text, carrier))
        || rules
            .secret_parameters
            .iter()
            .any(|secret| names_a_secret_argument(grammar, text, secret))
        // The command line `file_fdw` runs, which a plan prints whole.
        || (grammar.lexes_like() == SqlGrammar::PostgreSql && text.contains("foreign program"))
        // A name written in Unicode escapes may be any of them.
        || (matches!(grammar.lexes_like(), SqlGrammar::PostgreSql | SqlGrammar::DuckDb) && text.contains("u& "))
        || (grammar == SqlGrammar::Sqlite && text.contains("file:") && text.contains('?'))
}

// A column or a table can have a carrier's name, so the name counts unless what follows shows that it is no call. T-SQL
// runs a procedure without parentheses, and no column is called `sp_addlogin`.
fn names_a_call(grammar: SqlGrammar, text: &str, carrier: &str) -> bool {
    let carrier = carrier.to_ascii_lowercase();
    text.match_indices(&carrier).any(|(at, _)| {
        let rest = &text[at + carrier.len()..];
        if rest.starts_with(is_word_char) {
            return false;
        }
        if grammar.lexes_like() == SqlGrammar::MsSql && carrier.contains('_') {
            return true;
        }
        match rest.trim_start().chars().next() {
            None => false,
            Some(next) => !is_word_char(next) && !",)=<>!;:.+*|}".contains(next),
        }
    })
}

// T-SQL's `@monitor_server_password`, and Oracle's `password => 'p'` and `l_password := 'p'`.
fn names_a_secret_argument(grammar: SqlGrammar, text: &str, secret: &str) -> bool {
    let secret = secret.to_ascii_lowercase();
    text.match_indices(&secret).any(|(at, _)| {
        if grammar.lexes_like() == SqlGrammar::MsSql {
            let name = text[..at].trim_end_matches(|c| is_word_char(c) || c == '$' || c == '#');
            return name.ends_with('@');
        }
        let rest = text[at..].trim_start_matches(is_word_char).trim_start();
        rest.starts_with("=>") || rest.starts_with(":=")
    })
}

// `https://ann:pw@host`, to the end of the host part.
fn names_a_login_in_a_url(text: &str) -> bool {
    text.split("://").skip(1).any(|rest| {
        let host = rest
            .split(|c: char| c.is_whitespace() || c == '/' || c == '?')
            .next()
            .unwrap_or_default();
        host.rsplit_once('@').is_some_and(|(login, _)| login.contains(':'))
    })
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

// The quotes of JSON, XML and SQL as spaces, and the entities and `\u` escapes as what they stand for. None where one
// spells a letter, a digit or a parenthesis, which no engine escapes, so a name may be hidden in it.
fn unescaped(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let (read, length) = match c {
            '&' => entity(rest)?,
            '\\' => json_escape(rest)?,
            _ => (c, c.len_utf8()),
        };
        out.push(match read {
            '"' | '\'' | '`' | '[' | ']' => ' ',
            read if read.is_whitespace() || read.is_control() => ' ',
            read => read,
        });
        rest = &rest[length..];
    }
    Some(out)
}

fn entity(text: &str) -> Option<(char, usize)> {
    for (name, c) in [
        ("&quot;", '"'),
        ("&apos;", '\''),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&amp;", '&'),
    ] {
        if text.starts_with(name) {
            return Some((c, name.len()));
        }
    }
    let Some(number) = text.strip_prefix("&#") else {
        return Some(('&', 1));
    };
    let (digits, _) = number.split_once(';')?;
    let code = match digits.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => digits.parse(),
    };
    plain(code.ok()?).map(|c| (c, "&#;".len() + digits.len()))
}

fn json_escape(text: &str) -> Option<(char, usize)> {
    let Some(code) = text.strip_prefix("\\u") else {
        return Some(('\\', 1));
    };
    // A path such as `C:\users` has no number there, and a backslash in JSON always does.
    let Some(code) = code.get(..4).and_then(|hex| u32::from_str_radix(hex, 16).ok()) else {
        return Some(('\\', 1));
    };
    plain(code).map(|c| (c, 6))
}

fn plain(code: u32) -> Option<char> {
    char::from_u32(code).filter(|c| !is_word_char(*c) && *c != '(' && *c != '@')
}

fn line_escapes_dropped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut escaped = false;
    for c in text.chars() {
        match c {
            '\\' => escaped = true,
            'n' | 'r' | 't' | 'b' | 'f' if escaped => {
                out.push(' ');
                escaped = false;
            }
            c => {
                if escaped {
                    out.push(' ');
                }
                out.push(c);
                escaped = false;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(grammar: SqlGrammar, plan: &str) -> bool {
        grammar.plan_recording(plan) == HistoryRecording::Record
    }

    #[test]
    fn no_mark_inside_a_plan_hides_a_key_behind_it() {
        let call = "pgp_sym_decrypt(secret, 'key'::text)";
        for mark in ["--", "#", "/*", "*/", "$", "$$", "$a$", "'", "\"", "\\", "q'[", "N'"] {
            for plan in [
                format!("  Filter: ((path <> '/api/{mark}'::text) AND ({call} = 'x'::text))"),
                format!("{{\"Filter\": \"((path <> '/api/{mark}') AND ({call} = 'x'))\"}}"),
                format!("  Output: \"{mark}\", {call}"),
            ] {
                assert!(!kept(SqlGrammar::PostgreSql, &plan), "{plan}");
            }
        }
    }

    #[test]
    fn a_showplan_on_one_line_is_read_to_its_end() {
        for mark in ["--", "/*", "$$", "&apos;", "&quot;", "[", "--&#xa;", "--&#xA;"] {
            for call in [
                "DecryptByPassPhrase(&apos;key&apos;,[t].[c])",
                "decryptbypassphrase&#xa;(&apos;key&apos;,c)",
                "[DecryptByPassPhrase](&apos;key&apos;,c)",
                "DecryptByPassPhrase /* note */ (&apos;key&apos;,c)",
                "EXEC sp_addlogin &apos;ann&apos;, &apos;pw&apos;",
                "EXEC dbo.add_server @remote_password = N&apos;pw&apos;",
                "CREATE /* new */ LOGIN ann WITH PASSWORD = &apos;pw&apos;",
            ] {
                let plan = format!(
                    "<ShowPlanXML><StmtSimple StatementText=\"SELECT 1 {mark} x\"/><ScalarOperator ScalarString=\"{call}\"/></ShowPlanXML>"
                );
                assert!(!kept(SqlGrammar::MsSql, &plan), "{plan}");
            }
        }
    }

    #[test]
    fn a_key_behind_an_escaped_line_break_is_seen() {
        for plan in [
            r#"{"attached_condition": "(1 = 1) and\nAES_DECRYPT(`t`.`c`,'key')"}"#,
            r#"{"attached_condition": "aes_decrypt\n(`t`.`c`,'key')"}"#,
            r#"{"attached_condition": "aes_decrypt /* x */ (`t`.`c`,'key')"}"#,
            r#"{"attached_condition": "aes_decrypt -- x\n(`t`.`c`,'key')"}"#,
            r#"{"attached_condition": "a\\\\naes_decrypt(`t`.`c`,'key')"}"#,
        ] {
            assert!(!kept(SqlGrammar::MySql, plan), "{plan}");
        }
    }

    #[test]
    fn a_name_spelled_in_escapes_is_withheld() {
        assert!(!kept(SqlGrammar::MySql, r#"{"c": "\u0061es_decrypt(c, 'key')"}"#));
        assert!(!kept(SqlGrammar::MySql, r#"{"c": "aes_decrypt\u0028c, 'key')"}"#));
        assert!(!kept(SqlGrammar::MsSql, "<S T=\"decryptbypassphrase&#40;'k', c)\"/>"));
        assert!(!kept(SqlGrammar::MsSql, "<S T=\"&#nonsense;\"/>"));
        assert!(!kept(SqlGrammar::PostgreSql, r#"Filter: (U&"\0070gp"(c))"#));
    }

    #[test]
    fn logins_outside_the_known_calls_are_withheld() {
        for grammar in [SqlGrammar::PostgreSql, SqlGrammar::MySql, SqlGrammar::ClickHouse] {
            assert!(
                !kept(grammar, "Filter: (fetch('https://ann:pw@db.internal/x') = 1)"),
                "{grammar:?}"
            );
            assert!(
                !kept(grammar, r#"{"f": "x(\"https:\/\/ann:pw@db.internal\/x\")"}"#),
                "{grammar:?}"
            );
            assert!(
                kept(grammar, "Filter: (url = 'https://db.internal:8443/a@b:c')"),
                "{grammar:?}"
            );
        }
        assert!(!kept(
            SqlGrammar::PostgreSql,
            "  Foreign Program: curl -u ann:pw example.com"
        ));
        assert!(!kept(
            SqlGrammar::MsSql,
            "<S T=\"EXEC dbo.add @remote$password = 'pw'\"/>"
        ));
        assert!(!kept(
            SqlGrammar::MsSql,
            "<S T=\"EXEC dbo.add @remote#password = 'pw'\"/>"
        ));
    }

    #[test]
    fn plans_of_ordinary_statements_are_kept() {
        for plan in [
            "Index Scan using users_pkey on users  (cost=0.29..8.30 rows=1 width=4)\n  Filter: ((path)::text ~~ '/api/*'::text)",
            r#"[{"Plan": {"Node Type": "Seq Scan", "Filter": "((password)::text = 'x'::text)", "Output": ["id", "encrypt"]}}]"#,
            "Sort  (cost=1.0..2.0)\n  Sort Key: crypt, hmac DESC",
            "Filter: (note = 'it''s -- fine'::text)",
        ] {
            assert!(kept(SqlGrammar::PostgreSql, plan), "{plan}");
        }
        for plan in [
            r#"{"attached_condition": "(`shop`.`users`.`password` is not null)\n"}"#,
            "-> Filter: (users.`password` = 'x')  (cost=0.35 rows=1)",
            r#"{"query": "\u003cb\u003e"}"#,
        ] {
            assert!(kept(SqlGrammar::MySql, plan), "{plan}");
        }
        assert!(kept(
            SqlGrammar::MsSql,
            "<StmtSimple StatementText=\"SELECT [Password] FROM dbo.Users WHERE Id &gt; 1&#xa;\" StatementType=\"SELECT\"/>"
        ));
        assert!(kept(SqlGrammar::Sqlite, "SEARCH people USING INDEX by_name (name=?)"));
        assert!(kept(
            SqlGrammar::ClickHouse,
            "ReadFromMergeTree (default.url)\nFilter column: remote = 1"
        ));
    }
}
