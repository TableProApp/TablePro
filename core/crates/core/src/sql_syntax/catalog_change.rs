use super::SqlGrammar;
use super::keyword_letters::with_ascii_letters;
use super::script::{ScriptPlan, ScriptTokenKind};
use super::statement_access::{StatementAccess, statement_access};
use super::statement_tokens::lex_statements;

/// Words that add, rename or remove what the sidebar lists. They count
/// anywhere in a statement: a SQL Server batch needs no `;` between its
/// statements, and these words appear in no other kind of statement.
const SCHEMA_VERBS: [&str; 7] = ["CREATE", "ALTER", "DROP", "RENAME", "ATTACH", "DETACH", "IMPORT"];

/// DDL run inside a transaction reaches the window's own connection only
/// once it commits.
const TRANSACTION_ENDS: [&str; 2] = ["COMMIT", "END"];

// A PL/SQL block or a procedure can run any DDL through EXECUTE IMMEDIATE, and FLASHBACK brings a dropped table back.
const ORACLE_VERBS: [&str; 4] = ["BEGIN", "DECLARE", "CALL", "FLASHBACK"];

/// Whether running `text` can change the tables the catalog lists, read
/// every way the server may read it. A commit counts as the statement's
/// first word, and `SELECT … INTO` counts too, since PostgreSQL and SQL
/// Server create its target table.
///
/// On an engine of keys every write can add or remove one, so the keys
/// are listed again after any command that writes, or that commits a
/// transaction.
pub fn changes_catalog(text: &str, grammar: SqlGrammar) -> bool {
    changes_as_written(text, grammar)
        || with_ascii_letters(text, grammar).is_some_and(|read| changes_as_written(&read, grammar))
}

fn changes_as_written(text: &str, grammar: SqlGrammar) -> bool {
    match grammar {
        SqlGrammar::Redis => return super::redis::may_change_keys(text),
        SqlGrammar::Mongo => return super::mongo::may_change_catalog(text),
        // The other non-SQL engines have no structure to alter: a write can add or
        // remove a key, a collection or an index, so the sidebar is read again after any.
        SqlGrammar::Surreal
        | SqlGrammar::Cypher
        | SqlGrammar::Etcd
        | SqlGrammar::Elasticsearch
        | SqlGrammar::Influx
        | SqlGrammar::Typesense => return statement_access(text, grammar) >= StatementAccess::Write,
        _ => {}
    }
    ScriptPlan::server_readings(text, grammar)
        .is_none_or(|mut plans| plans.any(|plan| plan_changes(text, &plan, grammar)))
}

/// Whether running `text` can leave the session in another database. A
/// `USE` anywhere counts, since a SQL Server batch needs no `;` between
/// its statements; an index hint's `USE` only costs a question.
pub fn may_change_database(text: &str, grammar: SqlGrammar) -> bool {
    let uses = |text: &str| {
        lex_statements(text, grammar)
            .statements
            .iter()
            .flatten()
            .any(|token| token.is_word("USE"))
    };
    uses(text) || with_ascii_letters(text, grammar).is_some_and(|read| uses(&read))
}

/// The database the last `USE <name>` in `text` names, for an engine
/// whose client, not its server, keeps the database a request runs in. A
/// name that would need unescaping is left out.
pub fn used_database(text: &str, grammar: SqlGrammar) -> Option<String> {
    lex_statements(text, grammar)
        .statements
        .iter()
        .rev()
        .find_map(|statement| match statement.as_slice() {
            [first, name] if first.is_word("USE") => name.name(),
            _ => None,
        })
        .filter(|name| !name.is_empty() && !name.contains(['`', '"', '\\']))
        .map(str::to_owned)
}

fn plan_changes(text: &str, plan: &ScriptPlan, grammar: SqlGrammar) -> bool {
    let is = |word: &str, set: &[&str]| set.iter().any(|verb| word.eq_ignore_ascii_case(verb));
    plan.statements().iter().any(|statement| {
        let words: Vec<&str> = plan
            .tokens(statement.range.clone())
            .filter(|token| token.kind == ScriptTokenKind::Word)
            .filter_map(|token| text.get(token.range))
            .collect();
        let Some(first) = words.first() else {
            return false;
        };
        words.iter().any(|word| is(word, &SCHEMA_VERBS))
            || (grammar == SqlGrammar::Oracle && words.iter().any(|word| is(word, &ORACLE_VERBS)))
            || is(first, &TRANSACTION_ENDS)
            || (is(first, &["SELECT", "WITH"]) && words.iter().any(|word| is(word, &["INTO"])))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_use_names_its_database() {
        let grammar = SqlGrammar::ClickHouse;
        assert_eq!(used_database("USE analytics", grammar).as_deref(), Some("analytics"));
        assert_eq!(used_database("use `my db`;", grammar).as_deref(), Some("my db"));
        assert_eq!(used_database("USE a; USE b", grammar).as_deref(), Some("b"));
        assert_eq!(used_database("SELECT 1", grammar), None);
        assert_eq!(used_database("USE `a``b`", grammar), None, "a name to unescape");
    }

    #[test]
    fn a_use_can_change_the_database() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "USE analytics",
                "SELECT 1; use `a b`",
                "SELECT 1 USE analytics SELECT 2",
            ] {
                assert!(may_change_database(sql, grammar), "{grammar:?}: {sql}");
            }
            for sql in ["SELECT 'USE x'", "-- USE x\nSELECT 1", "SELECT used FROM t"] {
                assert!(!may_change_database(sql, grammar), "{grammar:?}: {sql}");
            }
        }
    }

    #[test]
    fn ddl_changes_the_catalog_in_every_grammar() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "CREATE TABLE orders (id int)",
                "create view v as select 1",
                "ALTER TABLE orders ADD note text",
                "DROP TABLE orders",
                "-- a note first\nCREATE INDEX i ON orders (id)",
                "SELECT 1; DROP TABLE orders",
            ] {
                assert!(changes_catalog(sql, grammar), "{grammar:?}: {sql}");
            }
        }
    }

    #[test]
    fn every_write_changes_the_keys() {
        for text in ["SET k 1", "DEL k", "RENAME a b", "GET k\nFLUSHDB", "EXEC"] {
            assert!(changes_catalog(text, SqlGrammar::Redis), "{text}");
        }
        for text in ["GET k", "SCAN 0", "HGETALL h"] {
            assert!(!changes_catalog(text, SqlGrammar::Redis), "{text}");
        }
    }

    #[test]
    fn reads_and_row_writes_leave_it_alone() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "SELECT * FROM orders",
                "INSERT INTO orders VALUES (1)",
                "UPDATE orders SET id = 2",
                "DELETE FROM orders",
                "SELECT 'CREATE TABLE x' AS text",
                "-- DROP TABLE orders\nSELECT 1",
                "",
            ] {
                assert!(!changes_catalog(sql, grammar), "{grammar:?}: {sql}");
            }
        }
    }

    #[test]
    fn ddl_after_another_statement_in_a_sql_server_batch_counts() {
        assert!(changes_catalog(
            "INSERT INTO log VALUES (1)\nCREATE TABLE orders (id int)",
            SqlGrammar::MsSql
        ));
    }

    #[test]
    fn an_oracle_block_or_flashback_may_change_the_tables() {
        for sql in [
            "BEGIN EXECUTE IMMEDIATE 'DROP TABLE t'; END;",
            "<<l>> DECLARE a NUMBER; BEGIN p; END;",
            "CALL p()",
            "FLASHBACK TABLE t TO BEFORE DROP",
        ] {
            assert!(changes_catalog(sql, SqlGrammar::Oracle), "{sql}");
        }
    }

    #[test]
    fn a_case_end_is_not_a_commit() {
        assert!(!changes_catalog(
            "SELECT CASE WHEN id > 1 THEN 'a' END FROM orders",
            SqlGrammar::PostgreSql
        ));
    }

    #[test]
    fn a_commit_publishes_ddl_run_in_a_transaction() {
        assert!(changes_catalog("COMMIT", SqlGrammar::PostgreSql));
        assert!(changes_catalog("END", SqlGrammar::PostgreSql));
        assert!(changes_catalog("COMMIT TRANSACTION", SqlGrammar::MsSql));
        assert!(!changes_catalog("BEGIN", SqlGrammar::PostgreSql));
    }

    #[test]
    fn select_into_creates_its_target() {
        assert!(changes_catalog("SELECT * INTO archive FROM orders", SqlGrammar::MsSql));
        assert!(changes_catalog(
            "SELECT id INTO TEMP t FROM orders",
            SqlGrammar::PostgreSql
        ));
        assert!(!changes_catalog("SELECT id FROM orders", SqlGrammar::PostgreSql));
    }

    #[test]
    fn ddl_only_some_mysql_server_versions_run_counts() {
        for sql in [
            "/*!50001 CREATE VIEW v AS SELECT 1 */",
            "SELECT 1 /*!99999 /* */ ' */ ; DROP TABLE orders; -- '",
            r"SELECT 'C:\'; DROP TABLE orders; -- '",
        ] {
            assert!(changes_catalog(sql, SqlGrammar::MySql), "{sql}");
        }
    }

    #[test]
    fn sqlite_attach_and_rename_count() {
        assert!(changes_catalog("ATTACH DATABASE 'x.db' AS x", SqlGrammar::Sqlite));
        assert!(changes_catalog("RENAME TABLE a TO b", SqlGrammar::MySql));
    }
}
