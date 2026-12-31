//! SurrealDB's SurrealQL as the editor takes it. SurrealQL looks like SQL
//! but the driver parses none of it in core, so the history redaction and
//! the read-only guard read the leading word of each statement rather
//! than a parse, the way the Redis and MongoDB modules read a command.

use crate::sql_syntax::{HistoryRecording, StatementAccess, WithholdReason};

/// Words that open a statement that only reads.
const READ_VERBS: &[&str] = &["SELECT", "INFO", "SHOW", "RETURN", "LIVE"];

/// Words that open a statement that removes a record or a definition.
const DESTRUCTIVE_VERBS: &[&str] = &["DELETE", "REMOVE"];

/// Whether SurrealQL text may go into the query history. A statement that
/// defines a user, an access method or a token carries a secret, and so
/// does any whose words name a password, so the whole text is withheld.
/// Text whose quotes do not balance is withheld too, since where its
/// statements end is a guess.
pub fn history_recording(text: &str) -> HistoryRecording {
    let Some(statements) = split_statements(text) else {
        return HistoryRecording::Withhold(WithholdReason::Untokenizable);
    };
    for statement in statements {
        if carries_secret(&statement) {
            return HistoryRecording::Withhold(WithholdReason::CredentialStatement);
        }
    }
    HistoryRecording::Record
}

fn carries_secret(statement: &str) -> bool {
    let words: Vec<String> = statement
        .split_whitespace()
        .map(|word| word.to_ascii_uppercase())
        .collect();
    if words
        .iter()
        .any(|word| matches!(word.as_str(), "PASSWORD" | "PASSHASH"))
    {
        return true;
    }
    matches!(
        words.as_slice(),
        [define, kind, ..] if define.as_str() == "DEFINE" && matches!(kind.as_str(), "USER" | "ACCESS" | "TOKEN")
    )
}

/// The strictest access among the statements of `text`. A statement whose
/// first word is not a known read counts as a write, so a read-only
/// connection refuses anything it cannot prove is a read.
pub fn script_access(text: &str) -> StatementAccess {
    let Some(statements) = split_statements(text) else {
        return StatementAccess::Write;
    };
    statements
        .iter()
        .map(|statement| statement_access(statement))
        .max()
        .unwrap_or(StatementAccess::Read)
}

fn statement_access(statement: &str) -> StatementAccess {
    let Some(first) = statement.split_whitespace().next() else {
        return StatementAccess::Read;
    };
    let verb = first.to_ascii_uppercase();
    if DESTRUCTIVE_VERBS.contains(&verb.as_str()) {
        StatementAccess::Destructive
    } else if READ_VERBS.contains(&verb.as_str()) {
        StatementAccess::Read
    } else {
        StatementAccess::Write
    }
}

/// `text` split on the `;` that end statements, skipping the ones inside a
/// string or a backtick-quoted name. `None` when a quote never closes.
fn split_statements(text: &str) -> Option<Vec<String>> {
    let pieces = super::console_split::split_on_semicolons(text)?;
    Some(pieces.into_iter().filter(|piece| !piece.trim().is_empty()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITHHELD: HistoryRecording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);

    #[test]
    fn a_statement_that_sets_a_password_is_withheld() {
        for text in [
            "DEFINE USER root ON ROOT PASSWORD 's3cret' ROLES OWNER",
            "DEFINE USER ann ON DATABASE PASSHASH '$argon2id$...'",
            "DEFINE ACCESS app ON DATABASE TYPE RECORD",
            "DEFINE TOKEN tok ON DATABASE TYPE HS512 VALUE 's3cret'",
            "SELECT * FROM person;\nDEFINE USER ann ON ROOT PASSWORD 'x'",
        ] {
            assert_eq!(history_recording(text), WITHHELD, "{text}");
        }
    }

    #[test]
    fn everyday_statements_are_kept() {
        for text in [
            "SELECT * FROM person WHERE age > 18",
            "CREATE person SET name = 'ann'",
            "INFO FOR DB",
            "UPDATE person:ann SET verified = true",
        ] {
            assert_eq!(history_recording(text), HistoryRecording::Record, "{text}");
        }
    }

    #[test]
    fn an_open_quote_is_not_kept() {
        assert_eq!(
            history_recording("SELECT * FROM person WHERE name = 'open"),
            HistoryRecording::Withhold(WithholdReason::Untokenizable)
        );
    }

    #[test]
    fn a_script_is_as_strict_as_its_strictest_statement() {
        assert_eq!(script_access("SELECT * FROM person"), StatementAccess::Read);
        assert_eq!(script_access("INFO FOR DB;\nSELECT 1"), StatementAccess::Read);
        assert_eq!(
            script_access("SELECT 1;\nCREATE person SET a = 1"),
            StatementAccess::Write
        );
        assert_eq!(
            script_access("SELECT 1;\nREMOVE TABLE person"),
            StatementAccess::Destructive
        );
        assert_eq!(script_access("DELETE person"), StatementAccess::Destructive);
        // A statement the module cannot read is a write.
        assert_eq!(script_access("FROBNICATE person"), StatementAccess::Write);
        assert_eq!(
            script_access("SELECT * FROM t WHERE name = 'open"),
            StatementAccess::Write
        );
    }
}
