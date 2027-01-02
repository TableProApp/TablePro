use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::keyword_letters::with_ascii_letters;
use crate::sql_syntax::script::{ScriptPlan, ScriptToken};
use crate::sql_syntax::statement_access::{
    CLIENT_SPLITS, Code, Kind, code_of, decodes_unicode_names, is, may_be_space, spelled_in_escapes, split_at_blanks,
};
use crate::unicode_blank::is_blank;

// `tx_read_only` is the name MariaDB and MySQL before 8.0 also take.
const READ_ONLY_SETTINGS: [&str; 3] = ["transaction_read_only", "default_transaction_read_only", "tx_read_only"];

// A statement that makes a transaction or the session read-write, or sets or resets a read-only setting. A function
// it calls is out of sight, so a session read-only only by its default can still be turned off.
pub fn turns_read_write(sql: &str, grammar: SqlGrammar) -> bool {
    grammar.is_sql()
        && (turns_as_written(sql, grammar)
            || with_ascii_letters(sql, grammar).is_some_and(|read| turns_as_written(&read, grammar)))
}

fn turns_as_written(sql: &str, grammar: SqlGrammar) -> bool {
    if turns_as_sent(sql, grammar, CLIENT_SPLITS) {
        return true;
    }
    let letters = matches!(grammar.lexes_like(), SqlGrammar::PostgreSql | SqlGrammar::Sqlite);
    !letters && sql.contains(may_be_space) && turns_as_sent(&sql.replace(may_be_space, " "), grammar, CLIENT_SPLITS)
}

fn turns_as_sent(sql: &str, grammar: SqlGrammar, splits: u8) -> bool {
    turns_every_way(sql, grammar)
        || (splits > 0
            && ScriptPlan::client_pieces(sql, grammar)
                .into_iter()
                .any(|piece| turns_as_sent(piece, grammar, splits - 1)))
}

fn turns_every_way(sql: &str, grammar: SqlGrammar) -> bool {
    let Some(mut plans) = ScriptPlan::server_readings(sql, grammar) else {
        return true;
    };
    plans.any(|plan| {
        plan.statements().iter().any(|statement| {
            let tokens: Vec<ScriptToken> = plan.tokens(statement.range.clone()).collect();
            let code = code_of(sql, &tokens);
            let blanks_inside = code
                .iter()
                .any(|token| token.kind == Kind::Word && token.text.contains(is_blank));
            turns(&code, grammar) || (blanks_inside && turns(&split_at_blanks(&code), grammar))
        })
    })
}

fn turns(code: &[Code<'_>], grammar: SqlGrammar) -> bool {
    code.split(|token| token.kind == Kind::End)
        .filter(|part| !part.is_empty())
        .any(|part| {
            let Some(opener) = part.first().filter(|first| first.kind == Kind::Word) else {
                return false;
            };
            let sets = is(opener.text, &["SET", "RESET"]);
            (is(opener.text, &["SET", "BEGIN", "START"]) && says_read_write(part))
                // A PL/SQL block can set the transaction after an IF or a LOOP.
                || (grammar == SqlGrammar::Oracle && says_read_write(part))
                || (sets && part.iter().any(names_read_only_setting))
                || (sets && decodes_unicode_names(grammar) && (0..part.len()).any(|at| spelled_in_escapes(part, at)))
        })
}

fn says_read_write(part: &[Code<'_>]) -> bool {
    part.windows(2)
        .any(|pair| pair[0].is_word(&["READ"]) && pair[1].is_word(&["WRITE"]))
}

// MySQL names a variable `@@session.transaction_read_only`, `SESSION transaction_read_only`, in backquotes, or in
// double quotes under ANSI_QUOTES, which an editor session takes from the server's global sql_mode.
fn names_read_only_setting(token: &Code<'_>) -> bool {
    let text = match token.kind {
        Kind::Word | Kind::Quoted => token.text,
        Kind::Literal => match token.text.strip_prefix('"').and_then(|text| text.strip_suffix('"')) {
            Some(text) => text,
            None => return false,
        },
        _ => return false,
    };
    let name = text
        .rsplit('.')
        .next()
        .unwrap_or(text)
        .trim_start_matches('@')
        .trim_end_matches(' ');
    READ_ONLY_SETTINGS.iter().any(|setting| spells(name, setting))
}

// MySQL looks a variable up under utf8mb3_general_ci, which folds accents and ignores trailing spaces: 8.4.13 took `SET
// SESSION tránsaction_read_only = 0` and a backquoted name ending in spaces (measured). So a non-ASCII letter may stand
// for any letter of the name.
fn spells(word: &str, name: &str) -> bool {
    word.chars().count() == name.len()
        && word.chars().zip(name.chars()).all(|(written, letter)| {
            written.eq_ignore_ascii_case(&letter) || (!written.is_ascii() && written.is_alphabetic())
        })
}

// Words after SET that make it write past the session: to the server (GLOBAL), or to a principal's password, roles or
// properties. A bare `GLOBAL` names the server scope; `@@global.x` names it inside one token, caught below.
const SET_REACHES_BEYOND_SESSION: [&str; 5] = ["GLOBAL", "PASSWORD", "PROPERTY", "ROLE", "DEFAULT"];

/// Whether `sql` only points the session at another database (USE) or sets a session or user variable (SET), so a
/// read-only editor may run it even though StarRocks opens no read-only transaction to hold it. A SET that reaches the
/// server or a principal is a write and is not one of these. Read every way the server may; one statement that is
/// neither makes the whole false.
pub fn only_changes_the_session(sql: &str, grammar: SqlGrammar) -> bool {
    grammar.is_sql()
        && only_the_session_as_written(sql, grammar)
        && with_ascii_letters(sql, grammar).is_none_or(|read| only_the_session_as_written(&read, grammar))
}

fn only_the_session_as_written(sql: &str, grammar: SqlGrammar) -> bool {
    let Some(mut plans) = ScriptPlan::server_readings(sql, grammar) else {
        return false;
    };
    let mut any = false;
    let every = plans.all(|plan| {
        plan.statements().iter().all(|statement| {
            any = true;
            let tokens: Vec<ScriptToken> = plan.tokens(statement.range.clone()).collect();
            let code = code_of(sql, &tokens);
            let blanks_inside = code
                .iter()
                .any(|token| token.kind == Kind::Word && token.text.contains(is_blank));
            session_only(&code) && (!blanks_inside || session_only(&split_at_blanks(&code)))
        })
    });
    any && every
}

fn session_only(code: &[Code<'_>]) -> bool {
    code.split(|token| token.kind == Kind::End)
        .filter(|part| !part.is_empty())
        .all(part_changes_only_session)
}

fn part_changes_only_session(part: &[Code<'_>]) -> bool {
    let Some(first) = part.first().filter(|first| first.kind == Kind::Word) else {
        return false;
    };
    if first.is_word(&["USE"]) {
        return true;
    }
    first.is_word(&["SET"])
        && !part.iter().any(|token| token.is_word(&SET_REACHES_BEYOND_SESSION))
        && !names_server_scope(part)
}

// `@@global.x` names the server scope. A blank or comment between the two @ (`@ @global.x`) reads as `@@global` on the
// server; code_of drops the trivia, so the two @ land in adjacent tokens. Join the part's tokens, skipping string
// literals so a value like `'@@global'` does not count, and look for the two @ before `global`.
fn names_server_scope(part: &[Code<'_>]) -> bool {
    let joined: String = part
        .iter()
        .filter(|token| token.kind != Kind::Literal)
        .map(|token| token.text)
        .collect();
    joined.to_ascii_uppercase().contains("@@GLOBAL")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_that_turn_a_postgresql_transaction_or_session_read_write() {
        for sql in [
            "SET TRANSACTION READ WRITE",
            "set transaction isolation level serializable, read write",
            "SET SESSION TRANSACTION READ WRITE",
            "SET LOCAL transaction_read_only = off",
            "SET transaction_read_only TO 'false'",
            "SET \"transaction_read_only\" = 0",
            "RESET transaction_read_only",
            "SET default_transaction_read_only = off",
            "RESET default_transaction_read_only",
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            "BEGIN READ WRITE",
            "BEGIN ISOLATION LEVEL READ COMMITTED READ WRITE",
            "begin transaction read write",
            "START TRANSACTION READ WRITE",
            "START TRANSACTION ISOLATION LEVEL SERIALIZABLE, READ WRITE",
            "SET U&\"transaction\\005fread_only\" = off",
            "SET /* why */ TRANSACTION READ -- \n WRITE",
            "SELECT 1; SET TRANSACTION READ WRITE",
        ] {
            assert!(turns_read_write(sql, SqlGrammar::PostgreSql), "{sql}");
        }
    }

    #[test]
    fn statements_that_turn_a_mysql_transaction_or_session_read_write() {
        for sql in [
            "START TRANSACTION READ WRITE",
            "START TRANSACTION WITH CONSISTENT SNAPSHOT, READ WRITE",
            "SET TRANSACTION READ WRITE",
            "SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED, READ WRITE",
            "SET GLOBAL TRANSACTION READ WRITE",
            "SET SESSION transaction_read_only = 0",
            "SET @@transaction_read_only = OFF",
            "SET @@session.transaction_read_only = DEFAULT",
            "SET @@LOCAL.tx_read_only = 0",
            "SET @x = 1, `transaction_read_only` = OFF",
            "SET PERSIST transaction_read_only = 0",
            "SET STATEMENT transaction_read_only = 0 FOR SELECT 1",
            "/*!50000 SET SESSION TRANSACTION READ WRITE */",
            "SET\u{3000}TRANSACTION READ WRITE",
            "SET SESSION tr\u{e1}nsaction_read_only = 0",
            "SET SESSION \"transaction_read_only\" = 0",
            "SET SESSION `transaction_read_only  ` = 0",
        ] {
            assert!(turns_read_write(sql, SqlGrammar::MySql), "{sql}");
        }
    }

    #[test]
    fn statements_that_turn_an_oracle_transaction_read_write() {
        for sql in [
            "SET TRANSACTION READ WRITE",
            "BEGIN COMMIT; SET TRANSACTION READ WRITE; END;",
            "BEGIN IF a = 1 THEN SET TRANSACTION READ WRITE; END IF; END;",
        ] {
            assert!(turns_read_write(sql, SqlGrammar::Oracle), "{sql}");
        }
        for sql in ["SET TRANSACTION READ ONLY", "SELECT 'READ WRITE' FROM dual"] {
            assert!(!turns_read_write(sql, SqlGrammar::Oracle), "{sql}");
        }
    }

    #[test]
    fn isolation_levels_reads_and_read_only_modes_are_not_read_write() {
        for grammar in [SqlGrammar::PostgreSql, SqlGrammar::MySql] {
            for sql in [
                "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
                "SET TRANSACTION READ ONLY",
                "SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED",
                "BEGIN",
                "BEGIN ISOLATION LEVEL REPEATABLE READ",
                "START TRANSACTION READ ONLY",
                "START TRANSACTION WITH CONSISTENT SNAPSHOT",
                "COMMIT",
                "SELECT 'SET TRANSACTION READ WRITE'",
                "SELECT read, write FROM t",
                "SELECT current_setting('transaction_read_only')",
                "SET search_path = public",
                "SHOW transaction_read_only",
            ] {
                assert!(!turns_read_write(sql, grammar), "{grammar:?}: {sql}");
            }
        }
    }

    #[test]
    fn engines_without_these_statements_answer_no() {
        assert!(!turns_read_write("SET TRANSACTION READ WRITE", SqlGrammar::Redis));
        assert!(!turns_read_write("db.t.find()", SqlGrammar::Mongo));
    }

    #[test]
    fn use_and_a_session_set_change_only_the_session() {
        for sql in [
            "USE analytics",
            "use `my db`",
            "SET query_timeout = 5",
            "SET SESSION query_timeout = 5",
            "SET @@session.query_timeout = 5",
            "SET @x = 1",
            "SET NAMES utf8",
            "SET CHARACTER SET utf8",
            "SET time_zone = '+00:00'",
            "USE analytics; SET query_timeout = 5",
        ] {
            assert!(only_changes_the_session(sql, SqlGrammar::StarRocks), "{sql}");
        }
    }

    #[test]
    fn a_write_or_a_server_wide_set_does_not() {
        for sql in [
            "SELECT 1",
            "SET GLOBAL query_timeout = 5",
            "SET @@global.query_timeout = 5",
            // A blank or comment between the two @ does not make it session-only; the ambiguous form is refused.
            "SET @ @global.query_timeout = 5",
            "SET @/* */@global.query_timeout = 5",
            "SET PASSWORD = PASSWORD('x')",
            "SET DEFAULT ROLE ALL TO u",
            "SET PROPERTY FOR 'u' 'max_user_connections' = '100'",
            "INSERT INTO t VALUES (1)",
            "USE analytics; DROP TABLE t",
            "SET query_timeout = 5; DELETE FROM t",
        ] {
            assert!(!only_changes_the_session(sql, SqlGrammar::StarRocks), "{sql}");
        }
    }
}
