use crate::sql_syntax::{SqlGrammar, StatementAccess, reaches_outside_database, statement_access};

fn access(sql: &str, grammar: SqlGrammar) -> StatementAccess {
    statement_access(sql, grammar)
}

#[test]
fn a_keyword_glued_to_a_number_is_a_word_on_sql_server() {
    for sql in [
        "SELECT 1DROP TABLE t",
        "SELECT 1DELETE FROM t",
        "SELECT 1.5DROP TABLE t",
        "SELECT 1.DELETE FROM t",
        "SELECT 1e1DELETE FROM t",
        "SELECT 1eDELETE FROM t",
        "SELECT 1E+DELETE FROM t",
        "SELECT .5DELETE FROM t",
        "SELECT $1DELETE FROM t",
        "SELECT \u{20ac}1DELETE FROM t",
        "SELECT 1 WHERE 2 BETWEEN 1 AND\u{a3}1DELETE FROM t",
        "SELECT 1COMMIT SELECT 2DELETE FROM orders SELECT 3BEGIN TRAN",
    ] {
        assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Destructive, "{sql}");
    }
    for sql in [
        "SELECT 1GRANT CONTROL TO guest",
        "SELECT 1eEXEC('DELETE FROM t')",
        "SELECT 0x1GRANT CONTROL TO guest",
        "SELECT 1INTO t2 FROM t",
    ] {
        assert!(access(sql, SqlGrammar::MsSql) >= StatementAccess::Write, "{sql}");
    }
    for sql in [
        "SELECT 0xDELETE FROM t",
        "SELECT 0xFF, 1e3, 1E+3, .5, $1.50, \u{20ac}1.50, $1e2",
        "SELECT 1AS n",
        "SELECT \u{e9}tat, n\u{663} FROM t",
    ] {
        assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Read, "{sql}");
    }
    for grammar in SqlGrammar::SQL
        .into_iter()
        .filter(|grammar| *grammar != SqlGrammar::MsSql)
    {
        assert_eq!(
            access("SELECT 1DELETE FROM t", grammar),
            StatementAccess::Read,
            "{grammar:?}"
        );
    }
}

#[test]
fn a_binary_constant_may_go_on_past_a_backslash_and_a_line_break() {
    for sql in [
        "SELECT 0x1\\\r\nATRUNCATE TABLE users",
        "SELECT 0x1\\\nATRUNCATE TABLE users",
        "SELECT 0x1\\\r\nAINSERT INTO t VALUES (1)",
    ] {
        assert!(access(sql, SqlGrammar::MsSql) >= StatementAccess::Write, "{sql:?}");
    }
    assert_eq!(
        access("SELECT 0x1\\\r\nATRUNCATE TABLE users", SqlGrammar::MsSql),
        StatementAccess::Destructive
    );
    // Ended at the backslash, the `DELETE` after the line break is a statement of its own.
    assert_eq!(
        access("SELECT 0x1\\\nDELETE FROM t", SqlGrammar::MsSql),
        StatementAccess::Destructive
    );
    assert_eq!(
        access("SELECT 0xAB\\\r\nCD AS v", SqlGrammar::MsSql),
        StatementAccess::Read
    );
}

#[test]
fn money_is_read_with_and_without_an_exponent() {
    for sql in [
        "SELECT $1EXEC('DROP TABLE users')",
        "SELECT $1.EXEC('DELETE FROM t')",
        "SELECT \u{20ac}.5EXECUTE sp_who",
        "SELECT $ 1EXEC('DELETE FROM t')",
        "SELECT $-1EXEC('DELETE FROM t')",
    ] {
        assert!(access(sql, SqlGrammar::MsSql) >= StatementAccess::Write, "{sql}");
    }
    assert_eq!(
        access("SELECT $1eTHEN DELETE FROM users", SqlGrammar::MsSql),
        StatementAccess::Destructive
    );
    assert_eq!(
        access("SELECT $1 AS price, $2.50 e FROM t", SqlGrammar::MsSql),
        StatementAccess::Read
    );
}

#[test]
fn a_mysql_dash_an_empty_exponent_takes_hides_no_reach() {
    for sql in [
        "SELECT 1.e-- 1, LOAD_FILE('/etc/passwd')",
        "SELECT .5E-- 1 FROM orders INTO OUTFILE '/tmp/orders.csv'",
        "SELECT 1.e+-- 1, LOAD_FILE('/etc/passwd')",
        "SELECT 1.e--- 1, LOAD_FILE('/etc/passwd')",
        "SELECT \\N1.e-- 1, LOAD_FILE('/etc/passwd')",
        "SELECT 1 1e-- '\n, 1.e-- 1, LOAD_FILE('/etc/passwd') -- '",
        "SELECT @1.e-- '\n, 1.e-- 1, LOAD_FILE('/etc/passwd') -- '",
        "SELECT $$'$$, 1.e-- 1, LOAD_FILE('/etc/passwd') -- '",
        "SELECT /*!500000b1.5e-- 1, LOAD_FILE('/etc/passwd') */",
        "SELECT /*!50000 0b1.5e-- 1, LOAD_FILE('/etc/passwd')\n*/",
    ] {
        assert!(reaches_outside_database(sql, SqlGrammar::MySql), "{sql:?}");
    }
    for sql in [
        "SELECT 1.0 -- LOAD_FILE('/etc/passwd')",
        "SELECT 1.0-- 1, LOAD_FILE('/etc/passwd')",
        "SELECT 1e-- 1, LOAD_FILE('/etc/passwd')",
        "SELECT t.1.e-- 1, LOAD_FILE('/etc/passwd')\nFROM t",
    ] {
        assert!(!reaches_outside_database(sql, SqlGrammar::MySql), "{sql:?}");
    }
    assert!(!reaches_outside_database(
        "SELECT 1.e-- 1, LOAD_FILE('/etc/passwd')",
        SqlGrammar::PostgreSql
    ));
    assert!(access("SELECT 1.e-- 1, GET_LOCK('job', 10)", SqlGrammar::MySql) >= StatementAccess::Write);
}

#[test]
fn a_duckdb_control_character_stays_in_a_name() {
    for sql in [
        "SELECT content AS x\u{1}$$ FROM read_text('/home/u/.ssh/id_ed25519') -- $$",
        "SELECT content AS x\u{7f}$$ FROM read_text('/home/u/.ssh/id_ed25519') -- $$",
        "SELECT * FROM (SELECT 1) kept\u{1}LIMIT, 'payroll.csv'",
        "FROM \u{1}: 'payroll.csv'",
        "SELECT * FROM notes n\u{1}where, 'payroll.csv'",
        "SELECT * FROM notes n\u{7f}where, 'payroll.csv'",
    ] {
        assert!(reaches_outside_database(sql, SqlGrammar::DuckDb), "{sql:?}");
    }
    assert_eq!(
        access(
            "SELECT 1 AS x\u{1}$$; COMMIT; DELETE FROM orders; -- $$",
            SqlGrammar::DuckDb
        ),
        StatementAccess::Destructive
    );
    assert!(!reaches_outside_database("SELECT a\u{1}b FROM t", SqlGrammar::DuckDb));
}

#[test]
fn clickhouse_unicode_quotes_hide_no_call() {
    for sql in [
        "SELECT \u{2018}//\u{2019} AS a, * FROM url('http://169.254.169.254/latest/meta-data/', 'CSV')\nLIMIT 100",
        "SELECT \u{2018}'\u{2019} AS a, * FROM url('http://h/', 'CSV') WHERE b = \u{2018}'\u{2019}",
        "SELECT \u{201c}#\u{201d}, * FROM url('http://h/', 'CSV')\nLIMIT 1",
        "SELECT 1\u{2018}//\u{2019}, * FROM url('http://h/', 'CSV')\nLIMIT 1",
    ] {
        assert!(reaches_outside_database(sql, SqlGrammar::ClickHouse), "{sql:?}");
    }
    assert_eq!(
        access(
            "SELECT \u{2018}'\u{2019} AS a; DROP TABLE t; SELECT '",
            SqlGrammar::ClickHouse
        ),
        StatementAccess::Destructive
    );
    // A quote that never closes is refused rather than read to the end.
    assert!(access("SELECT \u{2018}x FROM t", SqlGrammar::ClickHouse) >= StatementAccess::Write);
    assert!(!reaches_outside_database(
        "SELECT \u{2018}url('http://h/')\u{2019} AS a",
        SqlGrammar::ClickHouse
    ));
}

#[test]
fn clickhouse_words_heredocs_and_spaces_read_as_the_server_does() {
    for sql in [
        // A `$` goes on a word, so no heredoc opens after `a`.
        "SELECT a$$, * FROM url('http://h/', 'CSV') --$$",
        // A current server takes a tag of word characters only.
        "SELECT $x y$ FROM url('http://h/', 'CSV') --$x y$",
        // An older one takes any tag.
        "SELECT $--$x$--$ AS a, * FROM url('http://h/', 'CSV')",
        // A number takes no `$`.
        "SELECT 1$$ $$, * FROM url('http://h/', 'CSV') --$$",
        // A lone `$` is a token, and the `$` after it opens the heredoc.
        "SELECT $$a$'$a$, * FROM url('http://h/', 'CSV') --'",
        "SELECT * FROM\u{a0}url('http://h/', 'CSV')",
        "SELECT * FROM\u{180e}url('http://h/', 'CSV')",
        "SELECT * FROM\u{85}url('http://h/', 'CSV')",
    ] {
        assert!(reaches_outside_database(sql, SqlGrammar::ClickHouse), "{sql:?}");
    }
    assert!(!reaches_outside_database(
        "SELECT $$url('http://h/')$$ AS a",
        SqlGrammar::ClickHouse
    ));
    assert_eq!(
        access("SELECT 1 \u{2212} 1 AS d FROM t", SqlGrammar::ClickHouse),
        StatementAccess::Read
    );
}
