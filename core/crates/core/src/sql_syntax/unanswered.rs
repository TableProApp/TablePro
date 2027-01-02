use super::SqlGrammar;
use super::keyword_letters::with_ascii_letters;
use super::script::{ScriptPlan, ScriptTokenKind};
use super::statement_access::{StatementAccess, statement_access};

/// First words that commit an open transaction by running, on MySQL and Oracle.
const COMMITTING_VERBS: [&str; 10] = [
    "CREATE", "ALTER", "DROP", "RENAME", "TRUNCATE", "GRANT", "REVOKE", "ANALYZE", "LOCK", "COMMENT",
];

/// The same on MySQL alone. A procedure may commit, and so does the start of another transaction.
const MYSQL_COMMITTING: [&str; 5] = ["START", "BEGIN", "CALL", "XA", "UNLOCK"];

/// A block or a procedure on Oracle, which may commit inside.
const ORACLE_COMMITTING: [&str; 5] = ["BEGIN", "DECLARE", "CALL", "EXEC", "EXECUTE"];

/// Whether the server may have kept what `text` does when the connection went before it answered. Inside a transaction
/// only what commits it can last, or what may do so out of sight, and outside of one every write can. A batch counts when any of its statements does.
pub fn may_last_unanswered(text: &str, grammar: SqlGrammar, in_transaction: bool) -> bool {
    if !in_transaction {
        return statement_access(text, grammar) != StatementAccess::Read;
    }
    commits_as_written(text, grammar)
        || with_ascii_letters(text, grammar).is_some_and(|read| commits_as_written(&read, grammar))
}

fn commits_as_written(text: &str, grammar: SqlGrammar) -> bool {
    ScriptPlan::server_readings(text, grammar).is_none_or(|mut plans| {
        plans.any(|plan| {
            plan.statements().iter().any(|statement| {
                let mut words = plan
                    .tokens(statement.range.clone())
                    .filter(|token| token.kind == ScriptTokenKind::Word)
                    .filter_map(|token| text.get(token.range));
                may_commit(&mut words, grammar)
            })
        })
    })
}

fn may_commit<'a>(words: &mut impl Iterator<Item = &'a str>, grammar: SqlGrammar) -> bool {
    let is = |word: &str, set: &[&str]| set.iter().any(|verb| word.eq_ignore_ascii_case(verb));
    // A batch needs no `;` between its statements, and a procedure in it may commit.
    if grammar.lexes_like() == SqlGrammar::MsSql {
        return words.any(|word| is(word, &["COMMIT", "EXEC", "EXECUTE"]));
    }
    let Some(first) = words.next() else { return false };
    match grammar.lexes_like() {
        SqlGrammar::Redis => is(first, &["EXEC"]),
        SqlGrammar::MySql => {
            is(first, &["COMMIT"])
                || is(first, &COMMITTING_VERBS)
                || is(first, &MYSQL_COMMITTING)
                || (is(first, &["SET"]) && words.any(|word| is(word, &["AUTOCOMMIT"])))
        }
        SqlGrammar::Oracle => is(first, &["COMMIT"]) || is(first, &COMMITTING_VERBS) || is(first, &ORACLE_COMMITTING),
        // A prepared transaction outlives its connection.
        SqlGrammar::PostgreSql => {
            is(first, &["COMMIT", "END"])
                || (is(first, &["PREPARE"]) && words.next().is_some_and(|word| is(word, &["TRANSACTION"])))
        }
        _ => is(first, &["COMMIT", "END"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_outside_a_transaction_may_last_and_a_read_may_not() {
        for (sql, may) in [
            ("UPDATE t SET a = 1 WHERE id = 1", true),
            ("DELETE FROM t", true),
            ("CREATE TABLE t (id int)", true),
            ("SELECT * FROM t", false),
        ] {
            assert_eq!(may_last_unanswered(sql, SqlGrammar::PostgreSql, false), may, "{sql}");
        }
        assert!(may_last_unanswered("SET a 1", SqlGrammar::Redis, false));
        assert!(!may_last_unanswered("GET a", SqlGrammar::Redis, false));
    }

    #[test]
    fn in_a_transaction_only_what_commits_it_may_last() {
        for (sql, grammar, may) in [
            ("commit", SqlGrammar::PostgreSql, true),
            ("END", SqlGrammar::Sqlite, true),
            ("COMMIT AND CHAIN", SqlGrammar::MySql, true),
            ("ROLLBACK", SqlGrammar::PostgreSql, false),
            ("UPDATE t SET a = 1", SqlGrammar::PostgreSql, false),
            ("SELECT 'COMMIT'", SqlGrammar::PostgreSql, false),
            ("ALTER TABLE t ADD b int", SqlGrammar::PostgreSql, false),
            ("ALTER TABLE t ADD b int", SqlGrammar::MySql, true),
            ("UPDATE t SET a = 1 COMMIT", SqlGrammar::MsSql, true),
            ("UPDATE t SET a = 1", SqlGrammar::MsSql, false),
            ("EXEC dbo.close_month", SqlGrammar::MsSql, true),
            ("PREPARE TRANSACTION 'a'", SqlGrammar::PostgreSql, true),
            ("PREPARE a AS SELECT 1", SqlGrammar::PostgreSql, false),
            ("START TRANSACTION", SqlGrammar::MySql, true),
            ("BEGIN", SqlGrammar::MySql, true),
            ("CALL close_month()", SqlGrammar::MySql, true),
            ("SET autocommit = 1", SqlGrammar::MySql, true),
            ("SET @@session.autocommit = 1", SqlGrammar::MySql, true),
            ("SET @a = 1", SqlGrammar::MySql, false),
            ("UPDATE t SET autocommit = 1", SqlGrammar::MySql, false),
            ("BEGIN UPDATE t SET a = 1; COMMIT; END;", SqlGrammar::Oracle, true),
            ("CALL close_month()", SqlGrammar::Oracle, true),
            ("UPDATE t SET a = 1", SqlGrammar::Oracle, false),
            ("EXEC", SqlGrammar::Redis, true),
            ("SET a 1", SqlGrammar::Redis, false),
        ] {
            assert_eq!(may_last_unanswered(sql, grammar, true), may, "{grammar:?}: {sql}");
        }
    }
}
