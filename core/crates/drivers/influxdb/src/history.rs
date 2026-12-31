//! Whether an InfluxQL statement may go in the history.
//!
//! A statement that carries a password must never reach disk. InfluxQL
//! puts one in `CREATE USER ... WITH PASSWORD '...'` and in
//! `SET PASSWORD FOR ... = '...'`. This logic belongs in core beside the
//! other engines' credential rules (`sql_syntax::engine_credentials`); it
//! lives here until the `influxql` grammar module is added there.

use tablepro_core::sql_syntax::{HistoryRecording, WithholdReason};

pub(crate) fn history_recording(sql: &str) -> HistoryRecording {
    if carries_password(sql) {
        return HistoryRecording::Withhold(WithholdReason::CredentialStatement);
    }
    HistoryRecording::Record
}

fn carries_password(sql: &str) -> bool {
    let lower = sql.to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    matches!(words.as_slice(), ["create", "user", ..] | ["set", "password", ..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn withheld(sql: &str) -> bool {
        matches!(history_recording(sql), HistoryRecording::Withhold(_))
    }

    #[test]
    fn a_statement_with_a_password_is_withheld() {
        assert!(withheld("CREATE USER \"ada\" WITH PASSWORD 's3cret'"));
        assert!(withheld("set password for \"ada\" = 's3cret'"));
    }

    #[test]
    fn a_read_is_recorded() {
        assert_eq!(history_recording("SELECT * FROM cpu"), HistoryRecording::Record);
        assert_eq!(history_recording("SHOW DATABASES"), HistoryRecording::Record);
    }
}
