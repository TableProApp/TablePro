use super::SqlGrammar;

// Letters whose upper or lower case is an ASCII letter. Presto, Doris, StarRocks and CockroachDB read some of them as
// that letter in a keyword, each its own set. PostgreSQL, MySQL and Trino read none, but a second reading costs them
// nothing. SQL Server was measured to read keywords in ASCII alone, and goes without.
const LETTERS: [(char, &str); 4] = [('\u{17f}', "S"), ('\u{131}', "I"), ('\u{130}', "I"), ('\u{212a}', "K")];

/// `text` as a server that folds those letters reads its words, for a check
/// to read beside the text itself. `None` when that is the same text.
pub fn with_ascii_letters(text: &str, grammar: SqlGrammar) -> Option<String> {
    let folds = |c: char| LETTERS.iter().find(|(letter, _)| *letter == c).map(|(_, ascii)| *ascii);
    if grammar == SqlGrammar::MsSql || !text.contains(|c| folds(c).is_some()) {
        return None;
    }
    let names = |c: char| c == '$' || c == '_' || c.is_alphanumeric();
    let mut read = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find(|c| !names(c)).unwrap_or(rest.len());
        let (run, after) = rest.split_at(end);
        // A `$tag$` is compared as written, so `$ſ$` and `$s$` stay apart.
        let last = run.matches('$').count();
        for (at, piece) in run.split('$').enumerate() {
            if at > 0 {
                read.push('$');
            }
            match at > 0 && at < last {
                true => read.push_str(piece),
                false => piece.chars().for_each(|c| match folds(c) {
                    Some(ascii) => read.push_str(ascii),
                    None => read.push(c),
                }),
            }
        }
        let code = after.find(names).unwrap_or(after.len());
        read.push_str(&after[..code]);
        rest = &after[code..];
    }
    (read != text).then_some(read)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::sql_syntax::{
        HistoryRecording, StatementAccess, changes_catalog, may_last_unanswered, only_changes_the_session,
        reaches_outside_database, session_state_after, statement_access, turns_read_write,
    };

    fn spellings(sql: &str) -> Vec<String> {
        let mut spelled = Vec::new();
        for (letter, ascii) in LETTERS {
            for (at, _) in sql.match_indices(ascii) {
                spelled.push(format!("{}{letter}{}", &sql[..at], &sql[at + 1..]));
            }
        }
        spelled
    }

    #[test]
    fn a_word_reads_as_its_ascii_letters_and_a_tag_stays() {
        let read = |sql| with_ascii_letters(sql, SqlGrammar::PostgreSql);
        assert_eq!(
            read("\u{17f}ELECT 1 L\u{131}MIT 1").as_deref(),
            Some("SELECT 1 LIMIT 1")
        );
        assert_eq!(read("L\u{130}\u{212a}E").as_deref(), Some("LIKE"));
        assert_eq!(
            read("DO $\u{17f}$ \u{131}F $\u{17f}$").as_deref(),
            Some("DO $\u{17f}$ IF $\u{17f}$")
        );
        assert_eq!(read("SELECT $\u{17f}$a$\u{17f}$"), None);
        assert_eq!(read("SELECT 'é'"), None);
        assert_eq!(with_ascii_letters("\u{17f}ELECT 1", SqlGrammar::MsSql), None);
    }

    #[test]
    fn a_statement_grades_no_lower_by_how_its_keywords_are_spelled() {
        for grammar in SqlGrammar::SQL {
            if grammar == SqlGrammar::MsSql {
                continue;
            }
            for sql in [
                "INSERT INTO T SELECT 1",
                "WITH X AS (SELECT 1) INSERT INTO T SELECT 1",
                "EXPLAIN ANALYZE INSERT INTO T SELECT 1",
                "SELECT 1; INSERT INTO T SELECT 1",
                "SELECT * INTO KEPT FROM T",
                "TRUNCATE TABLE SKI",
                "DELETE FROM T",
            ] {
                let plain = statement_access(sql, grammar);
                for spelled in spellings(sql) {
                    assert!(statement_access(&spelled, grammar) >= plain, "{grammar:?} {spelled}");
                }
            }
        }
    }

    #[test]
    fn a_read_stays_a_read_beside_a_name_in_these_letters() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "SELECT \"\u{131}l\" FROM T WHERE A = 'D\u{130}YARBAKIR'",
                "SELECT 1 -- \u{130}stanbul",
            ] {
                assert_eq!(
                    statement_access(sql, grammar),
                    StatementAccess::Read,
                    "{grammar:?} {sql}"
                );
            }
        }
    }

    #[test]
    fn the_other_checks_read_these_letters_too() {
        let (postgres, starrocks, mysql) = (SqlGrammar::PostgreSql, SqlGrammar::StarRocks, SqlGrammar::MySql);
        assert!(reaches_outside_database(
            "SELECT * FROM F\u{131}LES('path' = 'x')",
            starrocks
        ));
        assert!(changes_catalog(
            "\u{131}MPORT FOREIGN SCHEMA S FROM SERVER R INTO P",
            postgres
        ));
        assert!(turns_read_write(
            "\u{17f}ET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            postgres
        ));
        assert!(!only_changes_the_session(
            "SET PAS\u{17f}WORD = PASSWORD('x')",
            starrocks
        ));
        assert_ne!(
            mysql.history_recording("CREATE U\u{17f}ER a \u{131}DENTIFIED BY 'x'"),
            HistoryRecording::Record
        );
        let none = BTreeSet::new();
        assert!(may_last_unanswered("COMM\u{131}T", SqlGrammar::CockroachDb, true));
        assert!(!session_state_after("\u{17f}ET A = 1", postgres, &none, true).is_empty());
    }
}
