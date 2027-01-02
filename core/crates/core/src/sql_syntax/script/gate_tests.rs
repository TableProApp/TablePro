use std::collections::BTreeSet;

use crate::sql_syntax::script::ScriptPlan;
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
        .filter(|grammar| grammar.lexes_like() != SqlGrammar::MsSql)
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

// The code each reading of `sql` leaves, a `;` for what ends a statement.
fn read_as(sql: &str, grammar: SqlGrammar) -> Vec<String> {
    let readings: BTreeSet<String> = ScriptPlan::server_readings(sql, grammar)
        .expect("few readings")
        .map(|plan| {
            let code: Vec<&str> = plan
                .tokens(0..sql.len())
                .filter(|token| !token.kind.is_trivia())
                .map(|token| &sql[token.range])
                .collect();
            code.join(" ")
        })
        .collect();
    readings.into_iter().collect()
}

#[test]
fn block_comments_nest_only_where_the_server_nests_them() {
    let sql = "SELECT 1 /* /* */ + 2 -- */";
    for grammar in [SqlGrammar::PostgreSql, SqlGrammar::CockroachDb, SqlGrammar::KingbaseEs] {
        assert_eq!(read_as(sql, grammar), ["SELECT 1"], "{grammar:?}");
    }
    for grammar in [SqlGrammar::Trino, SqlGrammar::BigQuery, SqlGrammar::Hana] {
        assert_eq!(read_as(sql, grammar), ["SELECT 1 + 2"], "{grammar:?}");
    }
    assert_eq!(read_as(sql, SqlGrammar::Snowflake), ["SELECT 1", "SELECT 1 + 2"]);
}

#[test]
fn a_carriage_return_ends_a_line_comment_where_the_server_ends_it() {
    let sql = "SELECT 1 -- one\r+ 2";
    for grammar in [SqlGrammar::PostgreSql, SqlGrammar::Trino, SqlGrammar::Hana] {
        assert_eq!(read_as(sql, grammar), ["SELECT 1 + 2"], "{grammar:?}");
    }
    assert_eq!(read_as(sql, SqlGrammar::CockroachDb), ["SELECT 1"]);
    for grammar in [SqlGrammar::MySql, SqlGrammar::Snowflake, SqlGrammar::BigQuery] {
        assert_eq!(read_as(sql, grammar), ["SELECT 1", "SELECT 1 + 2"], "{grammar:?}");
    }
}

#[test]
fn bigquery_reads_dashes_hashes_and_triple_quotes_as_googlesql_does() {
    let read = |sql| read_as(sql, SqlGrammar::BigQuery);
    assert_eq!(read("SELECT 1 --1"), ["SELECT 1"]);
    assert_eq!(read("SELECT 1 # one"), ["SELECT 1"]);
    assert_eq!(read("SELECT 1 /*! + 1 */"), ["SELECT 1"]);
    assert_eq!(read("SELECT '''it's''' + 1"), ["SELECT '''it's''' + 1"]);
    assert_eq!(
        read("SELECT \"\"\"a\" \\\"\"\"\", 1"),
        ["SELECT \"\"\"a\" \\\"\"\"\" , 1"]
    );
    assert_eq!(read(r"SELECT `a\`b`, 1"), [r"SELECT `a\`b` , 1"]);
    assert_eq!(read("SELECT 1;\nDELIMITER //"), ["SELECT 1 ; DELIMITER / /"]);
}

#[test]
fn snowflake_reads_double_slashes_as_a_comment_and_an_arrow_as_a_chain() {
    let read = |sql| read_as(sql, SqlGrammar::Snowflake);
    assert_eq!(read("SELECT 1 // one"), ["SELECT 1"]);
    assert_eq!(read(r"SELECT 'it\'s', 1"), [r"SELECT 'it\'s' , 1"]);
    assert_eq!(read("SELECT $$it's$$, 1"), ["SELECT $$it's$$ , 1"]);

    let chain = "SHOW TABLES ->> SELECT 1";
    let counts: BTreeSet<usize> = ScriptPlan::server_readings(chain, SqlGrammar::Snowflake)
        .expect("few readings")
        .map(|plan| plan.statements().len())
        .collect();
    assert_eq!(counts, BTreeSet::from([1, 2]));
    let ends = |sql: &str| -> BTreeSet<usize> {
        ScriptPlan::server_readings(sql, SqlGrammar::Snowflake)
            .expect("few readings")
            .map(|plan| plan.batches().iter().filter(|batch| !plan.chains_on(batch)).count())
            .collect()
    };
    assert_eq!(ends(chain), BTreeSet::from([1]));
    assert_eq!(ends("SHOW TABLES ->> SELECT 1; SELECT 2"), BTreeSet::from([2]));
    assert_eq!(access(chain, SqlGrammar::Snowflake), StatementAccess::Read);
    assert_eq!(
        access("SHOW TABLES ->> INSERT INTO t VALUES (1)", SqlGrammar::Snowflake),
        StatementAccess::Write
    );
}

#[test]
fn basin_sql_runs_a_marked_comment_and_nests_the_others() {
    let read = |sql| read_as(sql, SqlGrammar::CloudflareR2Sql);
    assert_eq!(read("SELECT 1 /*! + 1 */"), ["SELECT 1 /*! + 1 */"]);
    assert_eq!(read("SELECT 1 /* /* */ + 2 -- */"), ["SELECT 1"]);
    assert_eq!(read("SELECT 1 -- one\r+ 2"), ["SELECT 1"]);
    assert_eq!(read(r"SELECT 'it\', E'it\'s', 1"), [r"SELECT 'it\' , E'it\'s' , 1"]);
    for gated in ["SELECT 1 /*M! + 1 */", "SELECT 1 /*!50000 + 1 */"] {
        assert_eq!(read(gated), ["SELECT 1", gated]);
    }
}

#[test]
fn cockroachdb_escapes_in_a_bytes_literal_and_not_in_a_string() {
    let read = |sql| read_as(sql, SqlGrammar::CockroachDb);
    assert_eq!(read(r"SELECT b'\'', '\', 1"), [r"SELECT b'\'' , '\' , 1"]);
    assert_eq!(read(r"SELECT E'\'', 1"), [r"SELECT E'\'' , 1"]);
}

#[test]
fn a_statement_in_brackets_writes_on_cockroachdb() {
    assert_ne!(
        access(
            "SELECT * FROM [UPDATE t SET a = 1 WHERE id = 1 RETURNING a]",
            SqlGrammar::CockroachDb
        ),
        StatementAccess::Read
    );
}

#[test]
fn kingbasees_may_take_oracles_quotes() {
    assert_eq!(
        read_as("SELECT q'[a]', 1", SqlGrammar::KingbaseEs),
        ["SELECT q '[a]' , 1", "SELECT q'[a]' , 1"]
    );
}

#[test]
fn a_bracket_indexes_an_array_on_sap_hana() {
    assert_eq!(
        read_as("SELECT a[1] FROM t", SqlGrammar::Hana),
        ["SELECT a [ 1 ] FROM t"]
    );
}
