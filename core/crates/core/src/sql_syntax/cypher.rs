//! Neo4j's Cypher as the editor takes it. A Cypher query is a chain of
//! clauses, not statements a `;` ends, so what it does is read from the
//! clause words it holds, and a password is found the same way, the way
//! the Redis and MongoDB modules read a command.

use crate::sql_syntax::{HistoryRecording, StatementAccess, WithholdReason};

/// Clause and keyword words that write.
const WRITE_WORDS: &[&str] = &[
    "CREATE", "MERGE", "SET", "DELETE", "REMOVE", "DETACH", "FOREACH", "DROP", "LOAD", "CALL", "GRANT", "REVOKE",
    "DENY", "RENAME", "ALTER", "START", "STOP", "ENABLE",
];

/// Words that remove nodes, relationships or a definition.
const DESTRUCTIVE_WORDS: &[&str] = &["DELETE", "DROP", "REMOVE"];

/// The administration clauses and procedures that set a password.
const CREDENTIAL_PHRASES: &[&str] = &[
    "set password",
    "set plaintext password",
    "set encrypted password",
    "create user",
    "alter user",
    "alter current user",
    "dbms.security.createuser",
    "dbms.security.changepassword",
];

/// Whether Cypher text may go into the query history. A statement that
/// creates or alters a user, or sets a password, keeps the whole text out.
/// Text whose quotes do not balance is withheld too.
pub fn history_recording(text: &str) -> HistoryRecording {
    if super::console_split::quotes_unbalanced(text) {
        return HistoryRecording::Withhold(WithholdReason::Untokenizable);
    }
    let lower = text.to_ascii_lowercase();
    let folded = collapse_whitespace(&lower);
    if CREDENTIAL_PHRASES.iter().any(|phrase| folded.contains(phrase)) {
        return HistoryRecording::Withhold(WithholdReason::CredentialStatement);
    }
    HistoryRecording::Record
}

/// The access of `text`: destructive if it removes anything, a write if a
/// write clause or a procedure call is present, otherwise a read. A
/// procedure call counts as a write, since whether it writes is the
/// procedure's own, which core cannot know.
pub fn script_access(text: &str) -> StatementAccess {
    if super::console_split::quotes_unbalanced(text) {
        return StatementAccess::Write;
    }
    let words: Vec<String> = keywords(text);
    let has = |set: &[&str]| words.iter().any(|word| set.contains(&word.as_str()));
    if has(DESTRUCTIVE_WORDS) {
        StatementAccess::Destructive
    } else if has(WRITE_WORDS) {
        StatementAccess::Write
    } else {
        StatementAccess::Read
    }
}

/// The upper-cased words of `text` that are outside a quoted string.
fn keywords(text: &str) -> Vec<String> {
    fn flush(current: &mut String, words: &mut Vec<String>) {
        if !current.is_empty() {
            words.push(std::mem::take(current).to_ascii_uppercase());
        }
    }
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => {
                flush(&mut current, &mut words);
                quote = Some(ch);
            }
            c if c.is_alphanumeric() || c == '_' || c == '.' => current.push(c),
            _ => flush(&mut current, &mut words),
        }
    }
    flush(&mut current, &mut words);
    words
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITHHELD: HistoryRecording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);

    #[test]
    fn a_statement_that_sets_a_password_is_withheld() {
        for text in [
            "CREATE USER alice SET PASSWORD 'secret'",
            "ALTER CURRENT USER SET PASSWORD FROM 'a' TO 'b'",
            "ALTER USER alice SET PLAINTEXT PASSWORD 'x'",
            "CALL dbms.security.createUser('alice', 'secret')",
            "MATCH (n) RETURN n;\nCREATE USER bob SET PASSWORD 'x'",
        ] {
            assert_eq!(history_recording(text), WITHHELD, "{text}");
        }
    }

    #[test]
    fn everyday_statements_are_kept() {
        for text in [
            "MATCH (n:Person) RETURN n LIMIT 25",
            "CREATE (n:Person {name: 'ann'})",
            "MATCH (n) WHERE n.note = 'a quiet note' RETURN n",
        ] {
            assert_eq!(history_recording(text), HistoryRecording::Record, "{text}");
        }
    }

    #[test]
    fn an_open_quote_is_not_kept() {
        assert_eq!(
            history_recording("MATCH (n) WHERE n.name = 'open RETURN n"),
            HistoryRecording::Withhold(WithholdReason::Untokenizable)
        );
    }

    #[test]
    fn reads_writes_and_removals_are_told_apart() {
        assert_eq!(script_access("MATCH (n:Person) RETURN n"), StatementAccess::Read);
        assert_eq!(
            script_access("MATCH (n) WHERE n.k = 'DELETE' RETURN n"),
            StatementAccess::Read
        );
        assert_eq!(script_access("CREATE (n:Person {name: 'ann'})"), StatementAccess::Write);
        assert_eq!(script_access("MATCH (n) SET n.v = 1"), StatementAccess::Write);
        assert_eq!(script_access("CALL db.labels()"), StatementAccess::Write);
        assert_eq!(script_access("MATCH (n) DETACH DELETE n"), StatementAccess::Destructive);
    }
}
