use super::SqlGrammar;
use super::script::{ScriptPlan, ScriptTokenKind};
use super::statement_access::{StatementAccess, statement_access};

/// Words that commit an open transaction by running, on the engines that do so.
const COMMITTING_VERBS: [&str; 10] = [
    "CREATE", "ALTER", "DROP", "RENAME", "TRUNCATE", "GRANT", "REVOKE", "ANALYZE", "LOCK", "COMMENT",
];

/// Whether the server may have kept what `text` does when the connection went before it answered. Inside a transaction
/// only what commits it can last, and outside of one every write can. A batch counts when any of its statements does.
pub fn may_last_unanswered(text: &str, grammar: SqlGrammar, in_transaction: bool) -> bool {
    if !in_transaction {
        return statement_access(text, grammar) != StatementAccess::Read;
    }
    let commits: &[&str] = match grammar {
        SqlGrammar::Redis => &["EXEC"],
        _ => &["COMMIT", "END"],
    };
    let commits_by_itself = matches!(grammar, SqlGrammar::MySql | SqlGrammar::Oracle);
    ScriptPlan::server_readings(text, grammar).is_none_or(|mut plans| {
        plans.any(|plan| {
            plan.statements().iter().any(|statement| {
                let mut words = plan
                    .tokens(statement.range.clone())
                    .filter(|token| token.kind == ScriptTokenKind::Word)
                    .filter_map(|token| text.get(token.range));
                let is = |word: &str, set: &[&str]| set.iter().any(|verb| word.eq_ignore_ascii_case(verb));
                match grammar {
                    // A batch needs no `;` between its statements.
                    SqlGrammar::MsSql => words.any(|word| is(word, &["COMMIT"])),
                    _ => words
                        .next()
                        .is_some_and(|first| is(first, commits) || (commits_by_itself && is(first, &COMMITTING_VERBS))),
                }
            })
        })
    })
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
            ("EXEC", SqlGrammar::Redis, true),
            ("SET a 1", SqlGrammar::Redis, false),
        ] {
            assert_eq!(may_last_unanswered(sql, grammar, true), may, "{grammar:?}: {sql}");
        }
    }
}
