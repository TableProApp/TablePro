//! InfluxDB's InfluxQL as the editor takes it. InfluxQL looks like SQL
//! but the driver parses none of it in core, so the history redaction and
//! the read-only guard read the leading word of each statement.

use crate::sql_syntax::{HistoryRecording, StatementAccess, WithholdReason};

/// Words that open a statement that only reads.
const READ_VERBS: &[&str] = &["SELECT", "SHOW", "EXPLAIN"];

/// Words that open a statement that drops or deletes.
const DESTRUCTIVE_VERBS: &[&str] = &["DROP", "DELETE"];

/// Whether InfluxQL text may go into the query history. InfluxQL sets a
/// password in `CREATE USER ... WITH PASSWORD '...'` and in
/// `SET PASSWORD FOR ... = '...'`, so such a statement keeps the whole
/// text out. Text whose quotes do not balance is withheld too.
pub fn history_recording(text: &str) -> HistoryRecording {
    let Some(statements) = super::console_split::split_on_semicolons(text) else {
        return HistoryRecording::Withhold(WithholdReason::Untokenizable);
    };
    for statement in statements {
        let words: Vec<String> = statement
            .split_whitespace()
            .map(|word| word.to_ascii_lowercase())
            .collect();
        let leading: Vec<&str> = words.iter().map(String::as_str).collect();
        if matches!(leading.as_slice(), ["create", "user", ..] | ["set", "password", ..]) {
            return HistoryRecording::Withhold(WithholdReason::CredentialStatement);
        }
    }
    HistoryRecording::Record
}

/// The strictest access among the statements of `text`. A statement whose
/// first word is not a known read counts as a write.
pub fn script_access(text: &str) -> StatementAccess {
    let Some(statements) = super::console_split::split_on_semicolons(text) else {
        return StatementAccess::Write;
    };
    statements
        .iter()
        .filter(|statement| !statement.trim().is_empty())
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

#[cfg(test)]
mod tests {
    use super::*;

    const WITHHELD: HistoryRecording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);

    #[test]
    fn a_statement_that_sets_a_password_is_withheld() {
        for text in [
            "CREATE USER \"ada\" WITH PASSWORD 's3cret'",
            "set password for \"ada\" = 's3cret'",
            "SHOW DATABASES;\nCREATE USER ann WITH PASSWORD 'x'",
        ] {
            assert_eq!(history_recording(text), WITHHELD, "{text}");
        }
    }

    #[test]
    fn everyday_statements_are_kept() {
        for text in ["SELECT * FROM cpu", "SHOW DATABASES", "SHOW MEASUREMENTS"] {
            assert_eq!(history_recording(text), HistoryRecording::Record, "{text}");
        }
    }

    #[test]
    fn an_open_quote_is_not_kept() {
        assert_eq!(
            history_recording("SELECT * FROM cpu WHERE host = 'open"),
            HistoryRecording::Withhold(WithholdReason::Untokenizable)
        );
    }

    #[test]
    fn reads_writes_and_removals_are_told_apart() {
        assert_eq!(script_access("SELECT * FROM cpu"), StatementAccess::Read);
        assert_eq!(script_access("SHOW DATABASES"), StatementAccess::Read);
        assert_eq!(script_access("CREATE DATABASE mydb"), StatementAccess::Write);
        assert_eq!(script_access("DROP MEASUREMENT cpu"), StatementAccess::Destructive);
        assert_eq!(script_access("DELETE FROM cpu"), StatementAccess::Destructive);
        assert_eq!(script_access("SELECT 1;\nCREATE DATABASE d"), StatementAccess::Write);
    }
}
