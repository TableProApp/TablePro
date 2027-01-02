use std::num::NonZeroU32;

use proptest::prelude::*;
use sqlparser::dialect::{
    ClickHouseDialect, Dialect, DuckDbDialect, GenericDialect, MsSqlDialect, MySqlDialect, OracleDialect,
    PostgreSqlDialect, SQLiteDialect,
};
use sqlparser::tokenizer::{Token, Tokenizer, TokenizerError};
use tablepro_core::sql_syntax::script::{
    BatchErrorPolicy, LexicalSettings, OpenConstruct, ScriptDiagnostic, ScriptPlan, ScriptReadError, ScriptReader,
    ScriptTokenKind, text_offsets,
};
use tablepro_core::sql_syntax::{SqlGrammar, StatementAccess, statement_access};

fn plan(grammar: SqlGrammar, text: &str) -> ScriptPlan {
    ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar))
}

fn statements(grammar: SqlGrammar, text: &str) -> Vec<&str> {
    plan(grammar, text)
        .statements()
        .iter()
        .map(|statement| statement.text(text))
        .collect()
}

fn batch_texts<'a>(plan: &ScriptPlan, text: &'a str) -> Vec<&'a str> {
    plan.batches()
        .iter()
        .map(|batch| text.get(batch.range.clone()).unwrap_or_default())
        .collect()
}

#[test]
fn the_first_statement_ends_where_its_terminator_starts() {
    let cases = [
        ("CREATE TABLE t (a)", "CREATE TABLE t (a)"),
        ("CREATE TABLE t (a); DROP TABLE t", "CREATE TABLE t (a)"),
        (
            "CREATE TABLE t (a DEFAULT ';', \"b;\" /* ; */, [c;] -- ;\n); SELECT 1",
            "CREATE TABLE t (a DEFAULT ';', \"b;\" /* ; */, [c;] -- ;\n)",
        ),
        (
            "CREATE TRIGGER r AFTER INSERT ON t BEGIN SELECT 1; SELECT 2; END; SELECT 3",
            "CREATE TRIGGER r AFTER INSERT ON t BEGIN SELECT 1; SELECT 2; END",
        ),
        ("CREATE INDEX i ON t (a) /* ; */", "CREATE INDEX i ON t (a) /* ; */"),
        ("CREATE VIEW v AS SELECT 1 -- note", "CREATE VIEW v AS SELECT 1 -- note"),
        (
            "CREATE VIRTUAL TABLE t USING fts4(a;b, tokenize=simple (x;y)); DROP TABLE t",
            "CREATE VIRTUAL TABLE t USING fts4(a;b, tokenize=simple (x;y))",
        ),
        (
            "CREATE VIRTUAL TABLE t USING fts4(a;b)",
            "CREATE VIRTUAL TABLE t USING fts4(a;b)",
        ),
        ("", ""),
    ];
    for (text, first) in cases {
        let end = ScriptPlan::first_statement_end(text, SqlGrammar::Sqlite);
        assert_eq!(text.get(..end), Some(first), "{text}");
    }
}

#[test]
fn dollar_quoted_body_hides_semicolons() {
    let text = "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; SELECT 2; $$ LANGUAGE sql;\nSELECT 3;";
    let plan = plan(SqlGrammar::PostgreSql, text);
    let first = &plan.statements()[0];
    assert_eq!(first.range, 0..73);
    assert_eq!(first.extent, 0..74);
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        [
            "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; SELECT 2; $$ LANGUAGE sql",
            "SELECT 3"
        ]
    );
}

#[test]
fn tagged_dollar_quote_with_inner_double_dollar() {
    let text = "DO $body$ BEGIN RAISE NOTICE '$$;'; END $body$;\nSELECT 1;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        ["DO $body$ BEGIN RAISE NOTICE '$$;'; END $body$", "SELECT 1"]
    );
}

#[test]
fn identifier_with_dollar_is_not_a_quote() {
    let text = "SELECT a$b$c FROM t; SELECT $1;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        ["SELECT a$b$c FROM t", "SELECT $1"]
    );
}

#[test]
fn escape_string_backslash_quote() {
    let text = r"SELECT E'it\'s; fine'; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        [r"SELECT E'it\'s; fine'", "SELECT 2"]
    );
}

/// A string that follows `E'...'` after a line break continues it, and
/// PostgreSQL reads it with backslash escapes on, so `\'` does not end it.
#[test]
fn escape_string_continues_past_a_line_break() {
    for continued in [
        "SELECT E'a'\n'\\'; b'",
        "SELECT E'a'\r'\\'; b'",
        "SELECT E'a' \t\x0c-- note\n\x0b -- note\r\n '\\'; b'",
        "SELECT E'a'\n'b'\n'\\'; c'",
        "SELECT E'a'\x0b\n'\\'; b'",
        "SELECT E'a' \x0b-- note\n'\\'; b'",
    ] {
        let text = format!("{continued}; SELECT 2;");
        assert_eq!(
            statements(SqlGrammar::PostgreSql, &text),
            [continued, "SELECT 2"],
            "{continued:?}"
        );
    }
    // Without a line break, past a block comment, or past anything but a
    // blank or a `--` comment, the server ends the string and so must the
    // lexer. PostgreSQL 17.11 reads a non-ASCII space as part of a name.
    for apart in [
        "SELECT E'a' '\\'",
        "SELECT E'a' /* note */\n'\\'",
        "SELECT E'a'\n, '\\'",
        "SELECT E'a'\u{a0}\n'\\'",
        "SELECT E'a'\n\u{3000}'\\'",
    ] {
        let text = format!("{apart}; SELECT 2;");
        assert_eq!(
            statements(SqlGrammar::PostgreSql, &text),
            [apart, "SELECT 2"],
            "{apart:?}"
        );
    }
    assert_eq!(
        statements(
            SqlGrammar::PostgreSql,
            "SELECT E'x'\x0b\n'\\' || ' || '\\' ; COMMIT; DELETE FROM orders; --'"
        ),
        ["SELECT E'x'\x0b\n'\\' || ' || '\\'", "COMMIT", "DELETE FROM orders"]
    );
    assert_eq!(
        plan(SqlGrammar::PostgreSql, "SELECT E'a'\n'b").diagnostics(),
        [ScriptDiagnostic::Unterminated {
            construct: OpenConstruct::StringLiteral,
            start: 7,
        }]
    );
}

#[test]
fn duckdb_ends_an_escape_string_at_its_quote_whatever_follows() {
    let text = "SELECT E'x'\n'\\'; DELETE FROM orders; --'";
    assert_eq!(
        statements(SqlGrammar::DuckDb, text),
        ["SELECT E'x'\n'\\'", "DELETE FROM orders"]
    );
    assert_eq!(statements(SqlGrammar::PostgreSql, text), [text]);
}

// Measured on DuckDB 2.0.0: each of these spaces ended `varchar` and the DROP ran; each other unit kept the name.
#[test]
fn duckdb_ends_a_name_at_the_spaces_it_blanks_before_lexing() {
    for space in [
        "\u{a0}", "\u{2000}", "\u{2005}", "\u{2009}", "\u{200a}", "\u{200b}", "\u{202f}", "\u{205f}", "\u{2060}",
        "\u{3000}", "\u{feff}",
    ] {
        let text = format!("SELECT varchar{space}E'\\''; DROP TABLE t; --'");
        let first = format!("SELECT varchar{space}E'\\''");
        assert_eq!(
            statements(SqlGrammar::DuckDb, &text),
            [first.as_str(), "DROP TABLE t"],
            "{space:?}"
        );
        assert_eq!(statements(SqlGrammar::PostgreSql, &text), [text.as_str()], "{space:?}");
    }
    for kept in [
        "\u{85}", "\u{1680}", "\u{200c}", "\u{200d}", "\u{2019}", "\u{2028}", "\u{2029}",
    ] {
        let text = format!("SELECT varchar{kept}E'\\''; DROP TABLE t; --'");
        assert_eq!(statements(SqlGrammar::DuckDb, &text), [text.as_str()], "{kept:?}");
    }
    assert_eq!(
        statements(
            SqlGrammar::DuckDb,
            "SELECT 1 AS a,\u{200b}$$'$$; DROP TABLE t; SELECT 'x'"
        ),
        ["SELECT 1 AS a,\u{200b}$$'$$", "DROP TABLE t", "SELECT 'x'"]
    );
    let words: Vec<&str> = {
        let text = "SELECT\u{a0}*\u{a0}FROM\u{3000}t";
        plan(SqlGrammar::DuckDb, text)
            .tokens(0..text.len())
            .filter(|token| token.kind == ScriptTokenKind::Word)
            .map(|token| &text[token.range.clone()])
            .collect()
    };
    assert_eq!(words, ["SELECT", "FROM", "t"]);
}

// Measured on DuckDB 2.0.0. Its pass reads `'`, `"`, `$tag$` and `--` its own way, not block comments or
// backslashes, and keeps a space inside what it takes for a quote: there the space is a name character.
#[test]
fn duckdb_keeps_a_space_where_its_pass_sees_a_quote() {
    for (text, expected) in [
        (
            "SELECT 1 AS a$$, 2 AS b\u{200b}$$, varchar\u{200b}E'\\''; DROP TABLE t; --'x$$",
            vec![
                "SELECT 1 AS a$$, 2 AS b\u{200b}$$, varchar\u{200b}E'\\''",
                "DROP TABLE t",
            ],
        ),
        (
            "SELECT 1 AS a$$, 2 AS b\u{200b}$$; DROP TABLE t; --$$",
            vec!["SELECT 1 AS a$$, 2 AS b\u{200b}$$", "DROP TABLE t"],
        ),
        (
            "SELECT $a\u{200b}$x$a\u{200b}$, varchar\u{200b}E'\\''; DROP TABLE t; --'",
            vec!["SELECT $a\u{200b}$x$a\u{200b}$, varchar\u{200b}E'\\''", "DROP TABLE t"],
        ),
        (
            "-- it's\nSELECT varchar\u{200b}E'\\''; DROP TABLE t; --'",
            vec!["SELECT varchar\u{200b}E'\\''", "DROP TABLE t"],
        ),
    ] {
        assert_eq!(statements(SqlGrammar::DuckDb, text), expected, "{text:?}");
    }
}

// Measured on DuckDB 2.0.0: whole, the pass is inside the comment's quote at the space and keeps it; the second
// statement sent alone, as the driver sends it, has the space blanked and runs the DROP.
#[test]
fn duckdb_reads_each_statement_as_it_is_sent_alone() {
    assert_eq!(
        statements(
            SqlGrammar::DuckDb,
            "/* ' */ SELECT 1; SELECT varchar\u{200b}E'\\''; DROP TABLE t; --'"
        ),
        ["SELECT 1", "SELECT varchar\u{200b}E'\\''", "DROP TABLE t"]
    );
    // It gets each one without the comments before it.
    assert_eq!(
        statements(
            SqlGrammar::DuckDb,
            "/* ' */ SELECT varchar\u{200b}E'\\''; /* $$ */ SELECT 1 AS a,\u{200b}$$'$$; DROP TABLE t; --'"
        ),
        [
            "SELECT varchar\u{200b}E'\\''",
            "SELECT 1 AS a,\u{200b}$$'$$",
            "DROP TABLE t"
        ]
    );
}

// Measured on PostgreSQL 17.11: with a domain of each name, the server ran the DROP.
#[test]
fn postgresql_continues_a_name_with_a_dollar_and_every_non_ascii_unit() {
    for glue in [
        "$", "\u{e9}", "\u{a0}", "\u{200b}", "\u{2060}", "\u{3000}", "\u{feff}", "\u{2019}", "\u{ff0c}",
    ] {
        let text = format!("SELECT x{glue}e'\\'; DROP TABLE t; --'");
        let first = format!("SELECT x{glue}e'\\'");
        assert_eq!(
            statements(SqlGrammar::PostgreSql, &text),
            [first.as_str(), "DROP TABLE t"],
            "{glue:?}"
        );
    }
}

#[test]
fn a_sqlite_parameter_runs_to_its_closing_parenthesis() {
    for parameter in [
        "$1(')",
        "$a::b(;)",
        "@a(\")",
        ":a(`)",
        "#a([)",
        "$a(\u{1b}')",
        ":::a(')",
    ] {
        let text = format!("SELECT {parameter}; SELECT 2; --'");
        assert_eq!(
            statements(SqlGrammar::Sqlite, &text),
            [format!("SELECT {parameter}").as_str(), "SELECT 2"],
            "{parameter}"
        );
    }
    // White space ends it early, and one of no name is none.
    for text in [
        "SELECT $1( '; SELECT 2; --')",
        "SELECT $1(\n'; SELECT 2; --')",
        "SELECT $('; SELECT 2; --')",
        "SELECT $::('; SELECT 2; --')",
        "SELECT a$1('; SELECT 2; --')",
        "SELECT ?1('; SELECT 2; --')",
    ] {
        assert_eq!(statements(SqlGrammar::Sqlite, text), [text], "{text}");
    }
    for grammar in [SqlGrammar::PostgreSql, SqlGrammar::MySql, SqlGrammar::MsSql] {
        let text = "SELECT $1('); SELECT 2; --')";
        assert_eq!(statements(grammar, text), [text], "{grammar:?}");
    }

    let text = "SELECT $a::b, $a::b(c;d), $e(";
    let words: Vec<&str> = plan(SqlGrammar::Sqlite, text)
        .tokens(0..text.len())
        .filter(|token| token.kind == ScriptTokenKind::Word)
        .map(|token| &text[token.range.clone()])
        .collect();
    assert_eq!(words, ["SELECT", "$a::b", "$a::b(c;d)", "$e("]);
}

#[test]
fn a_byte_order_mark_is_a_space_where_sqlite_starts_a_token() {
    let words = |grammar: SqlGrammar, text: &str| -> Vec<String> {
        plan(grammar, text)
            .tokens(0..text.len())
            .filter(|token| token.kind == ScriptTokenKind::Word)
            .map(|token| text[token.range.clone()].to_owned())
            .collect()
    };

    assert_eq!(
        words(SqlGrammar::Sqlite, "\u{feff}DROP \u{feff}\u{feff}TABLE t"),
        ["DROP", "TABLE", "t"]
    );
    assert_eq!(
        words(SqlGrammar::Sqlite, "DROP\u{feff} TABLE t"),
        ["DROP\u{feff}", "TABLE", "t"]
    );
    assert_eq!(
        statements(SqlGrammar::Sqlite, "SELECT 1;\u{feff}DELETE FROM t;"),
        ["SELECT 1", "DELETE FROM t"]
    );
    for grammar in [SqlGrammar::PostgreSql, SqlGrammar::MySql] {
        assert_eq!(
            words(grammar, "\u{feff}DROP TABLE t"),
            ["\u{feff}DROP", "TABLE", "t"],
            "{grammar:?}"
        );
    }
}

#[test]
fn backslash_plain_string_when_enabled_vs_disabled() {
    let text = r"SELECT 'a\'; SELECT 'b';";
    assert_eq!(statements(SqlGrammar::PostgreSql, text), [r"SELECT 'a\'", "SELECT 'b'"]);

    let enabled = ScriptPlan::build(
        text,
        SqlGrammar::PostgreSql,
        LexicalSettings {
            backslash_escapes: true,
        },
    );
    assert_eq!(enabled.statements().len(), 1);
    assert_eq!(
        enabled.diagnostics(),
        [ScriptDiagnostic::Unterminated {
            construct: OpenConstruct::StringLiteral,
            start: 22,
        }]
    );
}

#[test]
fn nested_block_comment() {
    let text = "SELECT /* outer /* inner; */ still; */ 1; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        ["SELECT /* outer /* inner; */ still; */ 1", "SELECT 2"]
    );
}

#[test]
fn routine_begin_atomic_block_is_one_statement() {
    let text = "CREATE FUNCTION add(a int, b int) RETURNS int LANGUAGE sql\nBEGIN ATOMIC\n  SELECT 1;\n  SELECT a + b;\nEND;\nSELECT 2;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        [
            "CREATE FUNCTION add(a int, b int) RETURNS int LANGUAGE sql\nBEGIN ATOMIC\n  SELECT 1;\n  SELECT a + b;\nEND",
            "SELECT 2"
        ]
    );
}

#[test]
fn routine_case_end_inside_body() {
    let text = "CREATE OR REPLACE PROCEDURE p() LANGUAGE sql BEGIN ATOMIC SELECT CASE WHEN true THEN 1 ELSE 2 END; END; SELECT 3;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        [
            "CREATE OR REPLACE PROCEDURE p() LANGUAGE sql BEGIN ATOMIC SELECT CASE WHEN true THEN 1 ELSE 2 END; END",
            "SELECT 3"
        ]
    );
}

// Measured on PostgreSQL 17.11: each definition ran in one simple query
// with the statement after it.
#[test]
fn a_begin_name_in_a_routine_opens_no_body() {
    for routine in [
        "CREATE FUNCTION begin() RETURNS int AS 'select 1' LANGUAGE sql",
        "CREATE OR REPLACE PROCEDURE s.begin() LANGUAGE sql AS 'select 1'",
        "CREATE FUNCTION f(begin int) RETURNS int RETURN begin",
        "CREATE FUNCTION f() RETURNS int LANGUAGE sql SET search_path = begin RETURN 1",
        "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT begin FROM t; SELECT 2; END",
        "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT begin atomic FROM (SELECT 1 AS begin) s; END",
        "CREATE PROCEDURE p() LANGUAGE sql BEGIN ATOMIC CREATE OR REPLACE FUNCTION g() RETURNS int BEGIN ATOMIC SELECT begin atomic FROM t; END; SELECT begin atomic FROM t; END",
    ] {
        let text = format!("{routine};\nDROP TABLE users;");
        assert_eq!(
            statements(SqlGrammar::PostgreSql, &text),
            [routine, "DROP TABLE users"],
            "{routine}"
        );
        assert_eq!(
            statement_access(&text, SqlGrammar::PostgreSql),
            StatementAccess::Destructive,
            "{routine}"
        );
    }
}

#[test]
fn begin_column_outside_routine_is_identifier() {
    let text = "SELECT begin, end FROM spans; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        ["SELECT begin, end FROM spans", "SELECT 2"]
    );
}

#[test]
fn transaction_begin_is_not_a_block() {
    let text = "BEGIN; UPDATE t SET x = 1; COMMIT;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        ["BEGIN", "UPDATE t SET x = 1", "COMMIT"]
    );
}

#[test]
fn parenthesised_rule_actions_are_one_statement() {
    let text =
        "CREATE RULE r AS ON INSERT TO t DO ALSO (INSERT INTO a VALUES (1); INSERT INTO b VALUES (2)); SELECT 3;";
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        [
            "CREATE RULE r AS ON INSERT TO t DO ALSO (INSERT INTO a VALUES (1); INSERT INTO b VALUES (2))",
            "SELECT 3"
        ]
    );
}

#[test]
fn procedure_with_delimiter_dollar_dollar_plans_three_batches() {
    let text =
        "DELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\n  SELECT 2;\nEND$$\nDELIMITER ;\nCALL p();\nSELECT 3;";
    let plan = plan(SqlGrammar::MySql, text);
    assert_eq!(
        batch_texts(&plan, text),
        [
            "CREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\n  SELECT 2;\nEND",
            "CALL p()",
            "SELECT 3"
        ]
    );
    let directives = plan
        .tokens(0..text.len())
        .filter(|token| token.kind == ScriptTokenKind::Directive)
        .count();
    assert_eq!(directives, 2);
}

#[test]
fn delimiter_double_slash() {
    let text = "DELIMITER //\nSELECT 1; SELECT 2//\nDELIMITER ;\n";
    assert_eq!(statements(SqlGrammar::MySql, text), ["SELECT 1; SELECT 2"]);
}

#[test]
fn procedure_without_delimiter_splits_like_mysql_client() {
    let text = "CREATE PROCEDURE p() BEGIN SELECT 1; END; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::MySql, text),
        ["CREATE PROCEDURE p() BEGIN SELECT 1", "END", "SELECT 2"]
    );
}

#[test]
fn hash_comment_hides_semicolon() {
    let text = "SELECT 1 # not; a split\n, 2;\nSELECT 3;";
    assert_eq!(
        statements(SqlGrammar::MySql, text),
        ["SELECT 1 # not; a split\n, 2", "SELECT 3"]
    );
}

#[test]
fn double_dash_needs_whitespace() {
    let text = "SELECT 1--1;\nSELECT 2 -- comment; x\n;";
    assert_eq!(statements(SqlGrammar::MySql, text), ["SELECT 1--1", "SELECT 2"]);
}

#[test]
fn backtick_identifier_with_semicolon() {
    let text = "SELECT `a;b` FROM t; SELECT 2;";
    assert_eq!(statements(SqlGrammar::MySql, text), ["SELECT `a;b` FROM t", "SELECT 2"]);
}

#[test]
fn mysql_executable_comments_are_statements() {
    let text = "/*!40101 SET NAMES utf8mb4 */;\n/*!40103 SET TIME_ZONE='+00:00' */;\n\
                CREATE TABLE t (id int) /*!50100 PARTITION BY HASH (id) */;\n/* plain */;\nSELECT 1;";
    assert_eq!(
        statements(SqlGrammar::MySql, text),
        [
            "/*!40101 SET NAMES utf8mb4 */",
            "/*!40103 SET TIME_ZONE='+00:00' */",
            "CREATE TABLE t (id int) /*!50100 PARTITION BY HASH (id) */",
            "SELECT 1"
        ]
    );
}

#[test]
fn a_mysql_executable_comment_ends_where_the_server_ends_it() {
    let text = "SELECT 1 /*! AS '*/' */; SELECT 2 /*!50100 -- */\n*/; SELECT 3;";
    assert_eq!(
        statements(SqlGrammar::MySql, text),
        ["SELECT 1 /*! AS '*/' */", "SELECT 2 /*!50100 -- */\n*/", "SELECT 3"]
    );
}

#[test]
fn a_dumped_mysql_trigger_is_one_batch() {
    let text = "DELIMITER ;;\n/*!50003 CREATE*/ /*!50017 DEFINER=`root`@`%`*/ /*!50003 TRIGGER t1 BEFORE INSERT ON t \
                FOR EACH ROW BEGIN SET NEW.a = 1; END */;;\nDELIMITER ;\n";
    assert_eq!(
        batch_texts(&plan(SqlGrammar::MySql, text), text),
        [
            "/*!50003 CREATE*/ /*!50017 DEFINER=`root`@`%`*/ /*!50003 TRIGGER t1 BEFORE INSERT ON t FOR EACH ROW BEGIN SET NEW.a = 1; END */"
        ]
    );
}

#[test]
fn an_open_mysql_executable_comment_is_reported() {
    let plan = plan(SqlGrammar::MySql, "SELECT 1; /*!40101 SET @a = 1;");
    assert_eq!(
        plan.diagnostics(),
        [ScriptDiagnostic::Unterminated {
            construct: OpenConstruct::BlockComment,
            start: 10,
        }]
    );
}

#[test]
fn other_engines_read_a_bang_comment_as_a_comment() {
    for grammar in [SqlGrammar::PostgreSql, SqlGrammar::Sqlite, SqlGrammar::ClickHouse] {
        assert_eq!(
            statements(grammar, "/*! SELECT 1 */; SELECT 2;"),
            ["SELECT 2"],
            "{grammar:?}"
        );
    }
}

#[test]
fn backslash_escaped_quote() {
    let text = r"SELECT 'it\'s; fine'; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::MySql, text),
        [r"SELECT 'it\'s; fine'", "SELECT 2"]
    );
}

#[test]
fn trigger_body_ends_at_semicolon_end_semicolon() {
    let text = "CREATE TRIGGER t AFTER INSERT ON a BEGIN\n  INSERT INTO log VALUES (1);\n  UPDATE a SET n = n + 1;\nEND;\nSELECT 1;";
    assert_eq!(
        statements(SqlGrammar::Sqlite, text),
        [
            "CREATE TRIGGER t AFTER INSERT ON a BEGIN\n  INSERT INTO log VALUES (1);\n  UPDATE a SET n = n + 1;\nEND",
            "SELECT 1"
        ]
    );
}

#[test]
fn trigger_case_end_inside_body() {
    let text = "CREATE TEMP TRIGGER t AFTER INSERT ON a BEGIN SELECT CASE WHEN 1 THEN 2 END; END; SELECT 3;";
    assert_eq!(
        statements(SqlGrammar::Sqlite, text),
        [
            "CREATE TEMP TRIGGER t AFTER INSERT ON a BEGIN SELECT CASE WHEN 1 THEN 2 END; END",
            "SELECT 3"
        ]
    );
}

#[test]
fn bracket_identifier_without_doubling() {
    let text = "SELECT [a;b] FROM t; SELECT [x]]; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::Sqlite, text),
        ["SELECT [a;b] FROM t", "SELECT [x]]", "SELECT 2"]
    );
}

#[test]
fn go_count_repeats_batch() {
    let text = "INSERT INTO t VALUES (1)\nGO 3\nSELECT COUNT(*) FROM t\ngo\n";
    let plan = plan(SqlGrammar::MsSql, text);
    assert_eq!(
        batch_texts(&plan, text),
        ["INSERT INTO t VALUES (1)", "SELECT COUNT(*) FROM t"]
    );
    let repeats: Vec<u32> = plan.batches().iter().map(|batch| batch.repeat.get()).collect();
    assert_eq!(repeats, [3, 1]);
    assert_eq!(plan.batches()[1].repeat, NonZeroU32::MIN);
    assert_eq!(plan.batch_error_policy(), BatchErrorPolicy::ContinueNextBatch);
}

#[test]
fn go_semicolon_is_not_separator() {
    let text = "SELECT 1\nGO;\nSELECT 2";
    assert_eq!(statements(SqlGrammar::MsSql, text), ["SELECT 1\nGO;\nSELECT 2"]);
}

#[test]
fn go_inside_string_is_not_separator() {
    let text = "SELECT 'a\nGO\nb'\nGO\nSELECT 2";
    assert_eq!(statements(SqlGrammar::MsSql, text), ["SELECT 'a\nGO\nb'", "SELECT 2"]);
}

#[test]
fn bracket_identifier_with_doubling() {
    let text = "SELECT [a]]\nGO\nb] FROM t\nGO\nSELECT 2";
    assert_eq!(
        statements(SqlGrammar::MsSql, text),
        ["SELECT [a]]\nGO\nb] FROM t", "SELECT 2"]
    );
}

#[test]
fn heredoc_hides_semicolon() {
    let text = "SELECT $doc$a; b$doc$; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::ClickHouse, text),
        ["SELECT $doc$a; b$doc$", "SELECT 2"]
    );
}

#[test]
fn slash_slash_comment_hides_semicolon() {
    let text = "SELECT 1 // it's; a comment\n, 2; SELECT 3;";
    assert_eq!(
        statements(SqlGrammar::ClickHouse, text),
        ["SELECT 1 // it's; a comment\n, 2", "SELECT 3"]
    );
}

#[test]
fn hash_space_comment() {
    let text = "#!/usr/bin/env clickhouse-client\nSELECT 1 # it's; hidden\n; SELECT 2;";
    assert_eq!(statements(SqlGrammar::ClickHouse, text), ["SELECT 1", "SELECT 2"]);
}

#[test]
fn hash_word_is_not_comment() {
    let text = "SELECT #word; SELECT 2;";
    assert_eq!(statements(SqlGrammar::ClickHouse, text), ["SELECT #word", "SELECT 2"]);
}

#[test]
fn backslash_always_escapes() {
    let text = r"SELECT 'a\'; b'; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::ClickHouse, text),
        [r"SELECT 'a\'; b'", "SELECT 2"]
    );
}

#[test]
fn cql_batch_is_one_statement() {
    let text = "BEGIN BATCH\n  INSERT INTO t (a) VALUES (1);\n  UPDATE t SET b = 2 WHERE a = 1;\nAPPLY BATCH;\nSELECT * FROM t;";
    assert_eq!(
        statements(SqlGrammar::Cql, text),
        [
            "BEGIN BATCH\n  INSERT INTO t (a) VALUES (1);\n  UPDATE t SET b = 2 WHERE a = 1;\nAPPLY BATCH",
            "SELECT * FROM t"
        ]
    );
}

#[test]
fn cql_unlogged_and_counter_batches_are_one_statement() {
    let text = "begin unlogged batch insert into t (a) values (1); apply batch; BEGIN COUNTER BATCH UPDATE c SET n = n + 1 WHERE k = 1 APPLY BATCH; SELECT 1 FROM t;";
    assert_eq!(
        statements(SqlGrammar::Cql, text),
        [
            "begin unlogged batch insert into t (a) values (1); apply batch",
            "BEGIN COUNTER BATCH UPDATE c SET n = n + 1 WHERE k = 1 APPLY BATCH",
            "SELECT 1 FROM t"
        ]
    );
}

#[test]
fn cql_lone_begin_is_its_own_statement() {
    assert_eq!(
        statements(SqlGrammar::Cql, "BEGIN; SELECT 1 FROM t;"),
        ["BEGIN", "SELECT 1 FROM t"]
    );
}

#[test]
fn cql_double_dollar_body_hides_semicolons() {
    let text = "CREATE FUNCTION f(x int) RETURNS NULL ON NULL INPUT RETURNS int LANGUAGE java AS $$ return x; $$;\nSELECT f(a) FROM t;";
    assert_eq!(
        statements(SqlGrammar::Cql, text),
        [
            "CREATE FUNCTION f(x int) RETURNS NULL ON NULL INPUT RETURNS int LANGUAGE java AS $$ return x; $$",
            "SELECT f(a) FROM t"
        ]
    );
}

#[test]
fn cql_tagged_dollar_is_not_a_quote() {
    assert_eq!(
        statements(SqlGrammar::Cql, "SELECT $a$ FROM t; SELECT 2 FROM t;"),
        ["SELECT $a$ FROM t", "SELECT 2 FROM t"]
    );
}

#[test]
fn cql_quotes_double_and_backslash_does_not_escape() {
    let text = r#"SELECT "a""b;c", 'x''y;z', 'd\' FROM t; SELECT 2 FROM t;"#;
    let plan = plan(SqlGrammar::Cql, text);
    assert!(plan.diagnostics().is_empty(), "{:?}", plan.diagnostics());
    assert_eq!(
        statements(SqlGrammar::Cql, text),
        [r#"SELECT "a""b;c", 'x''y;z', 'd\' FROM t"#, "SELECT 2 FROM t"]
    );
}

#[test]
fn cql_comments_end_at_a_carriage_return_and_do_not_nest() {
    let text = "SELECT a FROM t // note;\r; SELECT /* a /* b; */ c FROM t; -- x;\rSELECT 3 FROM t;";
    assert_eq!(
        statements(SqlGrammar::Cql, text),
        ["SELECT a FROM t", "SELECT /* a /* b; */ c FROM t", "SELECT 3 FROM t"]
    );
}

#[test]
fn cql_unterminated_double_dollar_keeps_prior_statements() {
    let text = "SELECT 1 FROM t; SELECT $$ open";
    let plan = plan(SqlGrammar::Cql, text);
    assert_eq!(statements(SqlGrammar::Cql, text), ["SELECT 1 FROM t", "SELECT $$ open"]);
    assert_eq!(
        plan.diagnostics(),
        [ScriptDiagnostic::Unterminated {
            construct: OpenConstruct::DollarQuoted,
            start: 24,
        }]
    );
}

// The macOS app's PL/SQL cases. Oracle 23ai compiled or ran every unit as it is written here.
const PLSQL_CASES: &[(&str, &[&str])] = &[
    // anonymous block from the issue, then a query
    (
        r"BEGIN
  DBMS_OUTPUT.PUT_LINE('Hello from PL/SQL');
END;
SELECT 1 FROM dual;",
        &[
            r"BEGIN
  DBMS_OUTPUT.PUT_LINE('Hello from PL/SQL');
END;",
            "SELECT 1 FROM dual",
        ],
    ),
    // declare block with semicolons and colons in literals
    (
        r"DECLARE
  v VARCHAR2(20) := 'a:b; c';
BEGIN
  v := v || q'[it's; :x]';
END;",
        &[r"DECLARE
  v VARCHAR2(20) := 'a:b; c';
BEGIN
  v := v || q'[it's; :x]';
END;"],
    ),
    // procedure with a declaration section
    (
        r"CREATE OR REPLACE PROCEDURE probe_p IS
  v NUMBER;
BEGIN
  v := 1;
END;
SELECT object_name FROM user_objects;",
        &[
            r"CREATE OR REPLACE PROCEDURE probe_p IS
  v NUMBER;
BEGIN
  v := 1;
END;",
            "SELECT object_name FROM user_objects",
        ],
    ),
    // package specification with no BEGIN
    (
        r"CREATE OR REPLACE PACKAGE probe_pkg AS
  PROCEDURE a;
  FUNCTION b RETURN NUMBER;
END probe_pkg;
SELECT 1 FROM dual;",
        &[
            r"CREATE OR REPLACE PACKAGE probe_pkg AS
  PROCEDURE a;
  FUNCTION b RETURN NUMBER;
END probe_pkg;",
            "SELECT 1 FROM dual",
        ],
    ),
    // package body with an initialisation section and control flow
    (
        r"CREATE OR REPLACE PACKAGE BODY probe_pkg AS
  g NUMBER;
  PROCEDURE a IS
    v NUMBER;
  BEGIN
    CASE g WHEN 1 THEN v := 1; ELSE v := 2; END CASE;
    IF v = 1 THEN NULL; END IF;
    FOR i IN 1..2 LOOP NULL; END LOOP;
  END a;
  FUNCTION b RETURN NUMBER IS BEGIN RETURN CASE WHEN g > 0 THEN 1 ELSE 0 END; END b;
BEGIN
  g := 1;
END probe_pkg;
SELECT 2 FROM dual;",
        &[
            r"CREATE OR REPLACE PACKAGE BODY probe_pkg AS
  g NUMBER;
  PROCEDURE a IS
    v NUMBER;
  BEGIN
    CASE g WHEN 1 THEN v := 1; ELSE v := 2; END CASE;
    IF v = 1 THEN NULL; END IF;
    FOR i IN 1..2 LOOP NULL; END LOOP;
  END a;
  FUNCTION b RETURN NUMBER IS BEGIN RETURN CASE WHEN g > 0 THEN 1 ELSE 0 END; END b;
BEGIN
  g := 1;
END probe_pkg;",
            "SELECT 2 FROM dual",
        ],
    ),
    // object type specification and body
    (
        r"CREATE OR REPLACE TYPE probe_obj AS OBJECT (
  a NUMBER,
  MEMBER FUNCTION twice RETURN NUMBER,
  CONSTRUCTOR FUNCTION probe_obj RETURN SELF AS RESULT
);
CREATE OR REPLACE TYPE BODY probe_obj AS
  MEMBER FUNCTION twice RETURN NUMBER IS BEGIN RETURN a * 2; END;
  CONSTRUCTOR FUNCTION probe_obj RETURN SELF AS RESULT IS
  BEGIN
    a := 0;
    RETURN;
  END;
END;",
        &[
            r"CREATE OR REPLACE TYPE probe_obj AS OBJECT (
  a NUMBER,
  MEMBER FUNCTION twice RETURN NUMBER,
  CONSTRUCTOR FUNCTION probe_obj RETURN SELF AS RESULT
);",
            r"CREATE OR REPLACE TYPE BODY probe_obj AS
  MEMBER FUNCTION twice RETURN NUMBER IS BEGIN RETURN a * 2; END;
  CONSTRUCTOR FUNCTION probe_obj RETURN SELF AS RESULT IS
  BEGIN
    a := 0;
    RETURN;
  END;
END;",
        ],
    ),
    // row trigger using pseudo-records
    (
        r"CREATE OR REPLACE TRIGGER probe_trg BEFORE INSERT ON probe_tab
REFERENCING NEW AS n FOR EACH ROW
BEGIN
  :n.a := 1;
END;
INSERT INTO probe_tab (a) VALUES (2);",
        &[
            r"CREATE OR REPLACE TRIGGER probe_trg BEFORE INSERT ON probe_tab
REFERENCING NEW AS n FOR EACH ROW
BEGIN
  :n.a := 1;
END;",
            "INSERT INTO probe_tab (a) VALUES (2)",
        ],
    ),
    // trigger whose body is a CALL drops its semicolon
    (
        r"CREATE OR REPLACE TRIGGER probe_call_trg BEFORE INSERT ON probe_tab FOR EACH ROW
CALL probe_log(:NEW.a);
SELECT 1 FROM dual;",
        &[
            r"CREATE OR REPLACE TRIGGER probe_call_trg BEFORE INSERT ON probe_tab FOR EACH ROW
CALL probe_log(:NEW.a)",
            "SELECT 1 FROM dual",
        ],
    ),
    // compound trigger with timing point sections
    (
        r"CREATE OR REPLACE TRIGGER probe_cmp_trg FOR INSERT ON probe_tab COMPOUND TRIGGER
  n NUMBER := 0;
  PROCEDURE bump IS BEGIN n := n + 1; END bump;
  BEFORE STATEMENT IS
  BEGIN
    n := 0;
  END BEFORE STATEMENT;
  AFTER EACH ROW IS
  BEGIN
    bump;
  END AFTER EACH ROW;
END probe_cmp_trg;
SELECT 3 FROM dual;",
        &[
            r"CREATE OR REPLACE TRIGGER probe_cmp_trg FOR INSERT ON probe_tab COMPOUND TRIGGER
  n NUMBER := 0;
  PROCEDURE bump IS BEGIN n := n + 1; END bump;
  BEFORE STATEMENT IS
  BEGIN
    n := 0;
  END BEFORE STATEMENT;
  AFTER EACH ROW IS
  BEGIN
    bump;
  END AFTER EACH ROW;
END probe_cmp_trg;",
            "SELECT 3 FROM dual",
        ],
    ),
    // conditional compilation directives are not END
    (
        r"BEGIN
  $IF DBMS_DB_VERSION.VER_LE_11 $THEN
    NULL;
  $ELSE
    NULL;
  $END
END;
SELECT 4 FROM dual;",
        &[
            r"BEGIN
  $IF DBMS_DB_VERSION.VER_LE_11 $THEN
    NULL;
  $ELSE
    NULL;
  $END
END;",
            "SELECT 4 FROM dual",
        ],
    ),
    // labels, nested blocks, local subprograms and forward declarations
    (
        r"<<outer>>
DECLARE
  x NUMBER := 1;
  PROCEDURE inner_p IS BEGIN x := x + 1; END;
  FUNCTION ext RETURN NUMBER;
  FUNCTION ext RETURN NUMBER IS BEGIN RETURN 7; END;
BEGIN
  DECLARE y NUMBER; BEGIN y := x; END;
  <<l1>> LOOP EXIT; END LOOP l1;
  inner_p;
EXCEPTION WHEN OTHERS THEN NULL;
END outer;
SELECT 5 FROM dual;",
        &[
            r"<<outer>>
DECLARE
  x NUMBER := 1;
  PROCEDURE inner_p IS BEGIN x := x + 1; END;
  FUNCTION ext RETURN NUMBER;
  FUNCTION ext RETURN NUMBER IS BEGIN RETURN 7; END;
BEGIN
  DECLARE y NUMBER; BEGIN y := x; END;
  <<l1>> LOOP EXIT; END LOOP l1;
  inner_p;
EXCEPTION WHEN OTHERS THEN NULL;
END outer;",
            "SELECT 5 FROM dual",
        ],
    ),
    // keywords used as member names and inside quoted identifiers
    (
        r#"DECLARE
  TYPE r IS RECORD ("END" NUMBER, begin_at NUMBER);
  v r;
BEGIN
  v."END" := 1;
  v.begin_at := v."END";
END;
SELECT 6 FROM dual;"#,
        &[
            r#"DECLARE
  TYPE r IS RECORD ("END" NUMBER, begin_at NUMBER);
  v r;
BEGIN
  v."END" := 1;
  v.begin_at := v."END";
END;"#,
            "SELECT 6 FROM dual",
        ],
    ),
    // call specification opens no body
    (
        r"CREATE OR REPLACE PACKAGE BODY probe_ext AS
  FUNCTION f RETURN VARCHAR2 AS LANGUAGE JAVA NAME 'java.lang.System.getProperty(java.lang.String) return java.lang.String';
END;
SELECT 7 FROM dual;",
        &[
            r"CREATE OR REPLACE PACKAGE BODY probe_ext AS
  FUNCTION f RETURN VARCHAR2 AS LANGUAGE JAVA NAME 'java.lang.System.getProperty(java.lang.String) return java.lang.String';
END;",
            "SELECT 7 FROM dual",
        ],
    ),
    // query declaring an inline function keeps the function whole
    (
        r"WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 42; END;
SELECT f AS v FROM dual;
SELECT 8 FROM dual;",
        &[
            r"WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 42; END;
SELECT f AS v FROM dual",
            "SELECT 8 FROM dual",
        ],
    ),
    // SQL*Plus slash lines end units and plain statements
    (
        r"CREATE OR REPLACE PROCEDURE probe_p IS
BEGIN
  NULL;
END;
/
SELECT 9 FROM dual
/
BEGIN NULL; END;
/",
        &[
            r"CREATE OR REPLACE PROCEDURE probe_p IS
BEGIN
  NULL;
END;",
            "SELECT 9 FROM dual",
            "BEGIN NULL; END;",
        ],
    ),
    // Java source runs to the slash line
    (
        r#"CREATE OR REPLACE AND COMPILE JAVA SOURCE NAMED "Hello" AS
public class Hello { public static String hi() { return "hi"; } }
/
SELECT 10 FROM dual;"#,
        &[
            r#"CREATE OR REPLACE AND COMPILE JAVA SOURCE NAMED "Hello" AS
public class Hello { public static String hi() { return "hi"; } }"#,
            "SELECT 10 FROM dual",
        ],
    ),
    // a backslash does not escape a quote
    (
        r"SELECT 'C:\' AS p FROM dual;
SELECT 11 FROM dual;",
        &["SELECT 'C:\\' AS p FROM dual", "SELECT 11 FROM dual"],
    ),
    // a slash inside a literal or a comment is not a terminator
    (
        r"SELECT '
/
' AS s FROM dual;
/*
/
*/
SELECT 12 FROM dual;",
        &[
            r"SELECT '
/
' AS s FROM dual",
            r"SELECT 12 FROM dual",
        ],
    ),
    // consecutive blocks without a slash
    (
        "BEGIN NULL; END;\nBEGIN NULL; END; -- done\n",
        &["BEGIN NULL; END;", "BEGIN NULL; END;"],
    ),
    // a variable named like a transaction keyword
    (
        "DECLARE work NUMBER; BEGIN work := 1; COMMIT; END;",
        &["DECLARE work NUMBER; BEGIN work := 1; COMMIT; END;"],
    ),
    // CRLF line endings around a slash line
    (
        "BEGIN\r\n  NULL;\r\nEND;\r\n/\r\nSELECT 13 FROM dual;\r\n",
        &["BEGIN\r\n  NULL;\r\nEND;", "SELECT 13 FROM dual"],
    ),
];

fn read_statements(grammar: SqlGrammar, text: &str, piece: usize) -> Result<Vec<String>, ScriptReadError> {
    let mut reader = ScriptReader::new(grammar);
    let mut units = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    for chunk in chars.chunks(piece) {
        units.extend(reader.push(&chunk.iter().collect::<String>())?);
    }
    units.extend(reader.finish()?);
    Ok(units.into_iter().map(|unit| unit.text).collect())
}

#[test]
fn oracle_units_keep_their_last_semicolon_and_sql_goes_without_one() {
    for (script, sent) in PLSQL_CASES.iter().chain(ORACLE_CASES) {
        let plan = plan(SqlGrammar::Oracle, script);
        assert!(plan.diagnostics().is_empty(), "{script}: {:?}", plan.diagnostics());
        assert_eq!(&statements(SqlGrammar::Oracle, script), sent, "{script}");
        assert_eq!(&batch_texts(&plan, script), sent, "{script}");
    }
}

#[test]
fn a_streamed_oracle_script_reads_as_the_plan_does() {
    for (script, sent) in PLSQL_CASES.iter().chain(ORACLE_CASES) {
        for piece in [1, 7, script.len()] {
            let read = read_statements(SqlGrammar::Oracle, script, piece).expect("a script the reader holds");
            assert_eq!(&read, sent, "{piece}: {script}");
        }
    }
}

const ORACLE_CASES: &[(&str, &[&str])] = &[
    // The end of a unit is where its block closes, whatever else the line holds.
    (
        "BEGIN BEGIN NULL; END; IF a THEN NULL; ELSIF b THEN NULL; END IF; END; SELECT 1 FROM dual",
        &[
            "BEGIN BEGIN NULL; END; IF a THEN NULL; ELSIF b THEN NULL; END IF; END;",
            "SELECT 1 FROM dual",
        ],
    ),
    (
        "BEGIN\n  WHILE a LOOP x := CASE WHEN b THEN 1 END; END LOOP;\nEND my_block;\nCOMMIT;",
        &[
            "BEGIN\n  WHILE a LOOP x := CASE WHEN b THEN 1 END; END LOOP;\nEND my_block;",
            "COMMIT",
        ],
    ),
    // A block the script leaves open runs to the slash line, and the server says what is wrong with it.
    (
        "BEGIN\n  IF a THEN NULL;\nEND;\n/\nSELECT 1 FROM dual;",
        &["BEGIN\n  IF a THEN NULL;\nEND;", "SELECT 1 FROM dual"],
    ),
    // A slash line after a sent statement sends nothing, blank or comment lines between them included.
    (
        "SELECT 1 FROM dual;\n\n  /  \n-- done\n/\nSELECT 2 FROM dual\n/\n/\n",
        &["SELECT 1 FROM dual", "SELECT 2 FROM dual"],
    ),
    // A slash with something else on its line divides.
    (
        "SELECT 4\n/ 2 FROM dual;\nSELECT 4 /\n2 FROM dual;",
        &["SELECT 4\n/ 2 FROM dual", "SELECT 4 /\n2 FROM dual"],
    ),
    ("SELECT 1 FROM dual\n/", &["SELECT 1 FROM dual"]),
    // The words before the kind say how a unit is stored, and do not hide it.
    (
        "CREATE OR REPLACE NONEDITIONABLE FUNCTION \"F\" RETURN NUMBER AS BEGIN RETURN 1; END;\nDROP FUNCTION f;",
        &[
            "CREATE OR REPLACE NONEDITIONABLE FUNCTION \"F\" RETURN NUMBER AS BEGIN RETURN 1; END;",
            "DROP FUNCTION f",
        ],
    ),
    (
        "CREATE FUNCTION f RETURN NUMBER AS LANGUAGE C LIBRARY l NAME \"f\";\nSELECT 1 FROM dual;",
        &[
            "CREATE FUNCTION f RETURN NUMBER AS LANGUAGE C LIBRARY l NAME \"f\";",
            "SELECT 1 FROM dual",
        ],
    ),
    (
        "CREATE TYPE names AS TABLE OF VARCHAR2(30);\nCREATE TYPE later;\nCREATE TABLE begin_log (a NUMBER);",
        &[
            "CREATE TYPE names AS TABLE OF VARCHAR2(30);",
            "CREATE TYPE later;",
            "CREATE TABLE begin_log (a NUMBER)",
        ],
    ),
    // DROP and ALTER of a unit, and a grant that names one, are plain SQL.
    (
        "ALTER PROCEDURE p COMPILE;\nDROP PACKAGE BODY k;\nGRANT CREATE PROCEDURE TO u;",
        &[
            "ALTER PROCEDURE p COMPILE",
            "DROP PACKAGE BODY k",
            "GRANT CREATE PROCEDURE TO u",
        ],
    ),
    (
        "CREATE PROCEDURE p wrapped\na000000\nb2;\n1/ab\n/\nSELECT 1 FROM dual;",
        &["CREATE PROCEDURE p wrapped\na000000\nb2;\n1/ab", "SELECT 1 FROM dual"],
    ),
    // A CTE may be named `function`; only a routine's name follows the keyword of a declaration.
    (
        "WITH function AS (SELECT 1 a FROM dual) SELECT a FROM function;\nSELECT 2 FROM dual;",
        &[
            "WITH function AS (SELECT 1 a FROM dual) SELECT a FROM function",
            "SELECT 2 FROM dual",
        ],
    ),
    (
        "INSERT INTO t\nWITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual;\nCOMMIT;",
        &[
            "INSERT INTO t\nWITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual",
            "COMMIT",
        ],
    ),
    // Any character quotes a string after `q'`, a bracket closes with its partner, and N makes it national.
    (
        "SELECT q'[a;'b]', nq'{c;'}', Q'!d;'!', q'(e;')', q'<f;'>', q'xg;'x', N'h;' FROM dual; SELECT 2 FROM dual;",
        &[
            "SELECT q'[a;'b]', nq'{c;'}', Q'!d;'!', q'(e;')', q'<f;'>', q'xg;'x', N'h;' FROM dual",
            "SELECT 2 FROM dual",
        ],
    ),
    // Comments do not nest, a carriage return does not end one, and a quoted name holds no quote.
    (
        "SELECT /* a /* b; */ 1 FROM dual; -- c;\rd;\nSELECT \"e;f\", 'g''h;' FROM dual;",
        &["SELECT /* a /* b; */ 1 FROM dual", "SELECT \"e;f\", 'g''h;' FROM dual"],
    ),
    // Only the plain semicolon divides: Oracle refuses text after a fullwidth one instead of running it.
    (
        "SELECT 1 FROM dual\u{ff1b}\u{3000}SELECT 2 FROM dual",
        &["SELECT 1 FROM dual\u{ff1b}\u{3000}SELECT 2 FROM dual"],
    ),
    // A fullwidth minus or slash opens a comment as the plain one does.
    (
        "SELECT 1 \u{ff0d}- a;\n, \u{ff0f}* b; */ 2 FROM dual;",
        &["SELECT 1 \u{ff0d}- a;\n, \u{ff0f}* b; */ 2 FROM dual"],
    ),
];

#[test]
fn oracle_reads_numbers_names_binds_and_labels() {
    let kinds = |text: &str| -> Vec<(ScriptTokenKind, String)> {
        plan(SqlGrammar::Oracle, text)
            .tokens(0..text.len())
            .filter(|token| token.kind != ScriptTokenKind::Whitespace)
            .map(|token| (token.kind, text[token.range.clone()].to_owned()))
            .collect()
    };
    let word = |text: &str| (ScriptTokenKind::Word, text.to_owned());
    let number = |text: &str| (ScriptTokenKind::Number, text.to_owned());
    let punct = |text: &str| (ScriptTokenKind::Punct, text.to_owned());

    assert_eq!(kinds("a$b#1_c"), [word("a$b#1_c")]);
    for literal in ["12", "1.5", ".5", "1e-3", "1.5f", "2d", "1E5D"] {
        assert_eq!(kinds(literal), [number(literal)], "{literal}");
    }
    assert_eq!(kinds("1..10"), [number("1"), punct("."), punct("."), number("10")]);
    assert_eq!(kinds("1from"), [number("1f"), word("rom")]);
    assert_eq!(
        kinds(":NEW.a := :1"),
        [
            punct(":"),
            word("NEW"),
            punct("."),
            word("a"),
            punct(":"),
            punct("="),
            punct(":"),
            number("1")
        ]
    );
    assert_eq!(kinds("t@link"), [word("t"), punct("@"), word("link")]);
    assert_eq!(
        kinds("<<l>>"),
        [punct("<"), punct("<"), word("l"), punct(">"), punct(">")]
    );
}

#[test]
fn an_open_oracle_quote_is_reported_and_keeps_prior_statements() {
    let text = "SELECT 1 FROM dual; SELECT q'[open]";
    assert_eq!(
        statements(SqlGrammar::Oracle, text),
        ["SELECT 1 FROM dual", "SELECT q'[open]"]
    );
    assert_eq!(plan(SqlGrammar::Oracle, text).diagnostics().len(), 1);
}

#[test]
fn a_slash_line_splits_only_oracle_scripts() {
    assert_eq!(
        statements(SqlGrammar::PostgreSql, "SELECT 4\n/\n2;"),
        ["SELECT 4\n/\n2"]
    );
}

#[test]
fn duckdb_escapes_only_in_an_e_string() {
    let text = r"SELECT E'it\'s; x'; SELECT 'a\'; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::DuckDb, text),
        [r"SELECT E'it\'s; x'", r"SELECT 'a\'", "SELECT 2"]
    );
}

#[test]
fn duckdb_nests_comments_and_quotes_with_dollar_tags() {
    let text = "SELECT /* a /* b; */ c; */ $x$it's; here$x$, $$;$$; SELECT 2;";
    assert_eq!(
        statements(SqlGrammar::DuckDb, text),
        ["SELECT /* a /* b; */ c; */ $x$it's; here$x$, $$;$$", "SELECT 2"]
    );
}

#[test]
fn duckdb_quotes_a_name_in_backticks() {
    assert_eq!(
        statements(SqlGrammar::DuckDb, "SELECT `a;b` FROM t;"),
        ["SELECT `a;b` FROM t"]
    );
    assert_eq!(
        statements(SqlGrammar::DuckDb, "SELECT 1 AS `a``b`; SELECT 2;"),
        ["SELECT 1 AS `a``b`", "SELECT 2"]
    );
    assert_eq!(
        statements(SqlGrammar::DuckDb, "SELECT 1 AS `'`; DROP TABLE orders; --'"),
        ["SELECT 1 AS `'`", "DROP TABLE orders"]
    );
}

#[test]
fn statement_at_on_terminator_takes_preceding() {
    let text = "SELECT 1;SELECT 2;";
    let plan = plan(SqlGrammar::PostgreSql, text);
    let text_at = |byte| plan.statement_at(byte).map(|statement| statement.text(text));
    assert_eq!(text_at(8), Some("SELECT 1"));
    assert_eq!(text_at(9), Some("SELECT 2"));
    assert_eq!(text_at(18), Some("SELECT 2"));
}

#[test]
fn statement_at_in_trailing_whitespace_line() {
    let text = "SELECT 1; -- one\n   \nSELECT 2;";
    let plan = plan(SqlGrammar::PostgreSql, text);
    assert_eq!(plan.statements()[0].extent, 0..16);
    assert_eq!(
        plan.statement_at(18).map(|statement| statement.text(text)),
        Some("SELECT 1")
    );
}

#[test]
fn unterminated_dollar_quote_reports_diagnostic_and_keeps_prior_statements() {
    let text = "SELECT 1; SELECT $$abc; SELECT 2;";
    let plan = plan(SqlGrammar::PostgreSql, text);
    assert_eq!(
        statements(SqlGrammar::PostgreSql, text),
        ["SELECT 1", "SELECT $$abc; SELECT 2;"]
    );
    assert_eq!(
        plan.diagnostics(),
        [ScriptDiagnostic::Unterminated {
            construct: OpenConstruct::DollarQuoted,
            start: 17,
        }]
    );
}

#[test]
fn char_byte_roundtrip_multibyte() {
    let text = "SELECT 'é😀'; SELECT 2;";
    let chars = text.chars().count();
    for index in 0..=chars {
        assert_eq!(
            text_offsets::byte_to_char(text, text_offsets::char_to_byte(text, index)),
            index
        );
    }
    assert_eq!(text_offsets::char_to_byte(text, 10), 14);
    let plan = plan(SqlGrammar::PostgreSql, text);
    let second = &plan.statements()[1];
    assert_eq!(text_offsets::byte_to_char(text, second.range.start), 13);
}

proptest! {
    #[test]
    fn ranges_on_char_boundaries_and_batches_disjoint(
        text in "[ -~\n\té😀\u{a0}\u{200b}\u{3000}]{0,160}",
        backslash_escapes in any::<bool>(),
    ) {
        for grammar in SqlGrammar::SQL.into_iter().chain([SqlGrammar::Redis, SqlGrammar::Mongo]) {
            let plan = ScriptPlan::build(&text, grammar, LexicalSettings { backslash_escapes });
            let mut cursor = 0;
            for token in plan.tokens(0..text.len()) {
                prop_assert_eq!(token.range.start, cursor);
                prop_assert!(token.range.end > token.range.start);
                prop_assert!(text.is_char_boundary(token.range.end));
                cursor = token.range.end;
            }
            prop_assert_eq!(cursor, text.len());

            let mut previous_end = 0;
            for batch in plan.batches() {
                prop_assert!(batch.range.start >= previous_end);
                prop_assert!(batch.range.start < batch.range.end);
                prop_assert!(text.is_char_boundary(batch.range.start) && text.is_char_boundary(batch.range.end));
                previous_end = batch.range.end;
            }
            for statement in plan.statements() {
                prop_assert!(statement.range.start < statement.range.end);
                prop_assert!(statement.range.end <= statement.extent.end);
                prop_assert!(statement.extent.end <= text.len());
                prop_assert!(text.is_char_boundary(statement.extent.end));
            }
        }
    }
}

#[test]
fn redis_each_line_is_a_command() {
    assert_eq!(
        statements(SqlGrammar::Redis, "SET a 1\n\n  GET a  \r\nDEL a"),
        ["SET a 1", "GET a", "DEL a"]
    );
}

#[test]
fn redis_a_semicolon_does_not_end_a_command() {
    assert_eq!(statements(SqlGrammar::Redis, "SET k a;b; GET k"), ["SET k a;b; GET k"]);
}

#[test]
fn redis_a_quoted_line_break_stays_in_its_command() {
    assert_eq!(
        statements(SqlGrammar::Redis, "SET k \"one\ntwo\"\nGET 'k\n'\nPING"),
        ["SET k \"one\ntwo\"", "GET 'k\n'", "PING"]
    );
}

#[test]
fn redis_an_open_quote_runs_to_the_end_and_is_reported() {
    let text = "GET a\nSET k \"open\nGET b";
    let plan = plan(SqlGrammar::Redis, text);

    assert_eq!(statements(SqlGrammar::Redis, text), ["GET a", "SET k \"open\nGET b"]);
    assert_eq!(
        plan.diagnostics(),
        [ScriptDiagnostic::Unterminated {
            construct: OpenConstruct::StringLiteral,
            start: 12,
        }]
    );
}

#[test]
fn redis_each_command_is_its_own_batch_and_a_failure_stops_the_script() {
    let text = "PING\nPING";
    let plan = plan(SqlGrammar::Redis, text);

    assert_eq!(batch_texts(&plan, text), ["PING", "PING"]);
    assert_eq!(plan.batch_error_policy(), BatchErrorPolicy::StopScript);
}

#[test]
fn mongo_a_semicolon_or_a_line_break_ends_a_statement() {
    assert_eq!(
        statements(
            SqlGrammar::Mongo,
            "use shop\ndb.a.find(); db.b.find()\n\nshow collections"
        ),
        ["use shop", "db.a.find()", "db.b.find()", "show collections"]
    );
}

#[test]
fn mongo_a_statement_goes_on_inside_brackets_and_before_a_method() {
    assert_eq!(
        statements(
            SqlGrammar::Mongo,
            "db.orders.find({\n  qty: 1;\n})\n  .sort({at: -1})\n  .limit(5)\ndb.x.countDocuments()"
        ),
        [
            "db.orders.find({\n  qty: 1;\n})\n  .sort({at: -1})\n  .limit(5)",
            "db.x.countDocuments()"
        ]
    );
}

#[test]
fn mongo_strings_regular_expressions_and_comments_hide_their_semicolons() {
    assert_eq!(
        statements(
            SqlGrammar::Mongo,
            "db.a.find({n: 'x;y', r: /a;b/}) /* ; */ // ;\ndb.b.find()"
        ),
        ["db.a.find({n: 'x;y', r: /a;b/})", "db.b.find()"]
    );
}

#[test]
fn mongo_an_open_string_runs_to_the_end_and_is_reported() {
    let text = "db.a.find({n: 'open\ndb.b.find()";
    let plan = plan(SqlGrammar::Mongo, text);

    assert_eq!(statements(SqlGrammar::Mongo, text), [text]);
    assert_eq!(
        plan.diagnostics(),
        [ScriptDiagnostic::Unterminated {
            construct: OpenConstruct::StringLiteral,
            start: 14,
        }]
    );
}

#[test]
fn mongo_each_statement_is_its_own_batch_and_a_failure_stops_the_script() {
    let text = "db.a.find()\ndb.b.find()";
    let plan = plan(SqlGrammar::Mongo, text);

    assert_eq!(batch_texts(&plan, text), ["db.a.find()", "db.b.find()"]);
    assert_eq!(plan.batch_error_policy(), BatchErrorPolicy::StopScript);
}

fn mongo_access(text: &str) -> StatementAccess {
    statement_access(text, SqlGrammar::Mongo)
}

#[test]
fn mongo_a_rename_that_drops_its_target_is_destructive() {
    for text in [
        "db.orders_new.renameCollection('orders', true)",
        "db.orders_new.renameCollection('orders', {dropTarget: true})",
        "db.adminCommand({renameCollection: 'shop.orders_new', to: 'shop.orders', dropTarget: true})",
        "db.adminCommand({renameCollection: 'shop.a', to: 'shop.b', dropTarget: false, dropTarget: true})",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Destructive, "{text}");
    }
    for text in [
        "db.orders_new.renameCollection('orders')",
        "db.adminCommand({renameCollection: 'shop.a', to: 'shop.b', dropTarget: true, dropTarget: false})",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Write, "{text}");
    }
}

#[test]
fn mongo_dropping_an_index_is_destructive() {
    for text in [
        "db.orders.dropIndex('qty_1')",
        "db.orders.dropIndexes()",
        "db.orders.dropSearchIndex('default')",
        "db.runCommand({dropIndexes: 'orders', index: '*'})",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Destructive, "{text}");
    }
}

#[test]
fn mongo_dropping_a_user_or_a_role_is_destructive() {
    for text in [
        "db.dropUser('ann')",
        "db.dropRole('auditor')",
        "db.dropAllUsers()",
        "db.dropAllRoles()",
        "db.runCommand({dropUser: 'ann'})",
        "db.runCommand({dropRole: 'auditor'})",
        "db.runCommand({dropAllUsersFromDatabase: 1})",
        "db.adminCommand({dropAllRolesFromDatabase: 1})",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Destructive, "{text}");
    }
}

#[test]
fn mongo_a_validate_that_repairs_is_a_write() {
    for text in [
        "db.runCommand({validate: 'orders', repair: true})",
        "db.runCommand({validate: 'orders', repair: true, fixMultikey: true})",
        "db.runCommand({validate: 'orders', fixMultikey: 1})",
        "db.runCommand({validate: 'orders', repair: false, repair: true})",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Write, "{text}");
    }
    for text in [
        "db.runCommand({validate: 'orders', full: true})",
        "db.runCommand({validate: 'orders', repair: true, repair: false})",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Read, "{text}");
    }
}

#[test]
fn mongo_what_replaces_a_collection_is_destructive() {
    for text in [
        "db.orders.aggregate([{$match: {}}, {$out: 'orders_copy'}])",
        "db.runCommand({aggregate: 'orders', pipeline: [{$out: 'orders_copy'}], cursor: {}})",
        "db.runCommand({mapReduce: 'orders', map: 'm', reduce: 'r', out: 'totals'})",
        "db.runCommand({mapReduce: 'orders', map: 'm', reduce: 'r', out: {replace: 'totals'}})",
        "db.adminCommand({applyOps: [{op: 'd', ns: 'shop.orders', o: {_id: 1}}]})",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Destructive, "{text}");
    }
    for text in [
        "db.orders.aggregate([{$merge: {into: 'totals'}}])",
        "db.runCommand({mapReduce: 'orders', map: 'm', reduce: 'r', out: {merge: 'totals'}})",
        "db.runCommand({mapReduce: 'orders', map: 'm', reduce: 'r', out: {reduce: 'totals'}})",
        "db.runCommand({mapReduce: 'orders', map: 'm', reduce: 'r', out: {inline: 1}})",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Write, "{text}");
    }
}

#[test]
fn mongo_a_merge_into_its_own_collection_is_destructive() {
    for text in [
        "db.users.aggregate([{$match: {}}, {$merge: {into: 'users', whenMatched: 'replace'}}])",
        "db.users.aggregate([{$merge: 'users'}])",
        "db.getSiblingDB('shop').users.aggregate([{$merge: {into: {db: 'shop', coll: 'users'}}}])",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Destructive, "{text}");
    }
    for text in [
        "db.users.aggregate([{$merge: {into: 'users_archive', whenMatched: 'replace'}}])",
        "db.getSiblingDB('shop').users.aggregate([{$merge: {into: {db: 'archive', coll: 'users'}}}])",
    ] {
        assert_eq!(mongo_access(text), StatementAccess::Write, "{text}");
    }
}

#[test]
fn mongo_a_bulk_write_that_reaches_every_document_is_destructive() {
    for ops in [
        "{delete: 0, filter: {}, multi: true}",
        "{update: 0, filter: {}, updateMods: {$set: {a: 1}}, multi: true}",
    ] {
        let text = format!("db.adminCommand({{bulkWrite: 1, ops: [{ops}], nsInfo: [{{ns: 'shop.orders'}}]}})");
        assert_eq!(mongo_access(&text), StatementAccess::Destructive, "{text}");
    }
    for ops in [
        "{delete: 0, filter: {}}",
        "{update: 0, filter: {_id: 1}, updateMods: {$set: {a: 1}}, multi: true}",
    ] {
        let text = format!("db.adminCommand({{bulkWrite: 1, ops: [{ops}], nsInfo: [{{ns: 'shop.orders'}}]}})");
        assert_eq!(mongo_access(&text), StatementAccess::Write, "{text}");
    }
}

const AGREED_CASES: &[(SqlGrammar, &str)] = &[
    (
        SqlGrammar::PostgreSql,
        "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql; SELECT 3;",
    ),
    (
        SqlGrammar::PostgreSql,
        "DO $body$ BEGIN RAISE NOTICE '$$;'; END $body$;\nSELECT 1;",
    ),
    (SqlGrammar::PostgreSql, "SELECT a$b$c FROM t; SELECT $1;"),
    (SqlGrammar::PostgreSql, r"SELECT E'it\'s; fine'; SELECT 'x''y;';"),
    (
        SqlGrammar::PostgreSql,
        "SELECT /* outer /* inner; */ still; */ 1; SELECT \"a;b\";",
    ),
    (SqlGrammar::PostgreSql, "BEGIN; UPDATE t SET x = 1; -- done;\nCOMMIT;"),
    (SqlGrammar::MySql, "SELECT 1--1;\nSELECT 2 -- comment; x\n;"),
    (SqlGrammar::MySql, "SELECT `a;b` FROM t; SELECT 1 # not; a split\n;"),
    (SqlGrammar::MySql, r"SELECT 'it\'s; fine', 'a;b'; SELECT 2;"),
    (SqlGrammar::Sqlite, "SELECT [a;b], \"c;d\", `e;f` FROM t; SELECT 'g;h';"),
    (
        SqlGrammar::Sqlite,
        "CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; END; SELECT 2;",
    ),
    (
        SqlGrammar::MsSql,
        "SELECT [a]]b;c] FROM t; SELECT N'x;y'; /* a /* b; */ c; */ SELECT 2;",
    ),
    (SqlGrammar::ClickHouse, "SELECT $doc$a; b$doc$; SELECT 2;"),
    (SqlGrammar::ClickHouse, r"SELECT 'a\'; b', `c;d` FROM t; SELECT 2;"),
    (SqlGrammar::DuckDb, "SELECT 'a;b', \"c;d\" FROM t; -- x;\nSELECT 2;"),
    (
        SqlGrammar::Oracle,
        "SELECT q'[a;'b]', nq'{c;}', 'd\\', \"e;f\" FROM t; /* a /* b; */ SELECT 2 FROM dual;",
    ),
    (SqlGrammar::Cql, "SELECT 'x''y;', \"a;b\" FROM t; -- c;\nSELECT 2;"),
];

fn byte_offset(text: &str, line: u64, column: u64) -> usize {
    let (mut current_line, mut current_column) = (1, 1);
    for (index, ch) in text.char_indices() {
        if current_line == line && current_column == column {
            return index;
        }
        if ch == '\n' {
            current_line += 1;
            current_column = 1;
        } else {
            current_column += 1;
        }
    }
    text.len()
}

fn sqlparser_semicolons(grammar: SqlGrammar, text: &str) -> Result<Vec<usize>, TokenizerError> {
    let dialect: &dyn Dialect = match grammar {
        // An engine that borrows a grammar takes the tokenizer of the family `lexes_like` names.
        SqlGrammar::PostgreSql
        | SqlGrammar::CockroachDb
        | SqlGrammar::KingbaseEs
        | SqlGrammar::Trino
        | SqlGrammar::Snowflake
        | SqlGrammar::CloudflareR2Sql => &PostgreSqlDialect {},
        SqlGrammar::MySql | SqlGrammar::StarRocks | SqlGrammar::BigQuery => &MySqlDialect {},
        SqlGrammar::Sqlite => &SQLiteDialect {},
        SqlGrammar::MsSql | SqlGrammar::Hana => &MsSqlDialect {},
        SqlGrammar::ClickHouse => &ClickHouseDialect {},
        SqlGrammar::DuckDb => &DuckDbDialect {},
        SqlGrammar::Cql => &GenericDialect {},
        SqlGrammar::Oracle => &OracleDialect {},
        // The engines whose language is not SQL have no SQL tokenizer to agree with.
        SqlGrammar::Redis
        | SqlGrammar::Mongo
        | SqlGrammar::Surreal
        | SqlGrammar::Cypher
        | SqlGrammar::Etcd
        | SqlGrammar::Elasticsearch
        | SqlGrammar::Influx
        | SqlGrammar::Typesense => return Ok(Vec::new()),
    };
    let tokens = Tokenizer::new(dialect, text)
        .with_unescape(false)
        .tokenize_with_location()?;
    Ok(tokens
        .iter()
        .filter(|token| token.token == Token::SemiColon)
        .map(|token| byte_offset(text, token.span.start.line, token.span.start.column))
        .collect())
}

#[test]
fn lexer_matches_sqlparser_where_engines_agree() {
    for (grammar, text) in AGREED_CASES {
        let ours: Vec<usize> = plan(*grammar, text)
            .tokens(0..text.len())
            .filter(|token| token.kind == ScriptTokenKind::Semicolon)
            .map(|token| token.range.start)
            .collect();
        let theirs = sqlparser_semicolons(*grammar, text).unwrap();
        assert_eq!(ours, theirs, "{grammar:?} {text:?}");
    }
}

#[test]
fn numeric_constants_are_one_token() {
    let cases = [
        ("0.5", "0.5"),
        (".5", ".5"),
        ("1.", "1."),
        ("1e-3", "1e-3"),
        ("1.5E+10", "1.5E+10"),
        ("0x1F", "0x1F"),
        ("1_000", "1_000"),
    ];
    for (literal, expected) in cases {
        let text = format!("SELECT {literal} FROM t");
        let plan = plan(SqlGrammar::PostgreSql, &text);
        let numbers: Vec<&str> = plan
            .tokens(0..text.len())
            .filter(|token| token.kind == ScriptTokenKind::Number)
            .map(|token| &text[token.range.clone()])
            .collect();
        assert_eq!(numbers, [expected], "lexing {literal}");
    }
}

#[test]
fn a_digit_separator_keeps_a_number_whole_where_the_engine_reads_one() {
    let numbers = |grammar: SqlGrammar, literal: &str| -> Vec<String> {
        let text = format!("SELECT {literal} FROM t");
        let plan = plan(grammar, &text);
        plan.tokens(0..text.len())
            .filter(|token| token.kind == ScriptTokenKind::Number)
            .map(|token| text[token.range.clone()].to_owned())
            .collect()
    };

    for grammar in [SqlGrammar::Sqlite, SqlGrammar::PostgreSql, SqlGrammar::ClickHouse] {
        assert_eq!(numbers(grammar, "1_0e+2"), ["1_0e+2"], "{grammar:?}");
        assert_eq!(numbers(grammar, "1_000.000_5"), ["1_000.000_5"], "{grammar:?}");
        assert_eq!(numbers(grammar, "1._5"), ["1._5"], "{grammar:?}");
    }
    assert_eq!(numbers(SqlGrammar::MySql, "1_0e+2"), ["2"], "a name, then a number");
    // DuckDB 1.5 reads both as one number and refuses `1._5`.
    assert_eq!(numbers(SqlGrammar::DuckDb, "1_0e+2"), ["1_0e+2"]);
    assert_eq!(numbers(SqlGrammar::DuckDb, "1_000.000_5"), ["1_000.000_5"]);
}

// Measured on MySQL 8.4: `2fa_enabled`, `123abc`, `1e` and `0x1g` name columns, and `u.2fa_enabled` reads one. A quoted
// name ends in `MY_LEX_START`, a bare one followed by `.` and a name character in `MY_LEX_IDENT_SEP` (`sql/sql_lex.cc`).
#[test]
fn a_mysql_name_may_start_with_a_digit_where_no_number_reads() {
    let kinds = |text: &str| -> Vec<(ScriptTokenKind, String)> {
        plan(SqlGrammar::MySql, text)
            .tokens(0..text.len())
            .filter(|token| token.kind != ScriptTokenKind::Whitespace)
            .map(|token| (token.kind, text[token.range.clone()].to_owned()))
            .collect()
    };
    let word = |text: &str| (ScriptTokenKind::Word, text.to_owned());
    let number = |text: &str| (ScriptTokenKind::Number, text.to_owned());

    for name in ["2fa_enabled", "123abc", "1e", "0x1g", "0x", "0b12", "1$"] {
        assert_eq!(kinds(name), [word(name)], "{name}");
    }
    for literal in ["12", "1e5", "1E-3", "0x1F", "0b101", "1.5", "1.5e3"] {
        assert_eq!(kinds(literal), [number(literal)], "{literal}");
    }
    assert_eq!(
        kinds("u.2fa_enabled"),
        [word("u"), (ScriptTokenKind::Punct, ".".to_owned()), word("2fa_enabled")]
    );
    assert_eq!(
        kinds("u.1e5"),
        [word("u"), (ScriptTokenKind::Punct, ".".to_owned()), word("1e5")]
    );
    assert_eq!(
        kinds("`u`.1e5"),
        [(ScriptTokenKind::QuotedIdentifier, "`u`".to_owned()), number(".1e5")],
        "a quoted name starts MySQL's lexer afresh"
    );
    assert_eq!(
        kinds("LIMIT 10,20"),
        [
            word("LIMIT"),
            number("10"),
            (ScriptTokenKind::Punct, ",".to_owned()),
            number("20")
        ]
    );

    let delimited = "DELIMITER $$\nSELECT 42$$\nSELECT 0x1F$$\nDELIMITER ;";
    let numbers: Vec<&str> = plan(SqlGrammar::MySql, delimited)
        .tokens(0..delimited.len())
        .filter(|token| token.kind == ScriptTokenKind::Number)
        .map(|token| &delimited[token.range.clone()])
        .collect();
    assert_eq!(numbers, ["42", "0x1F"], "a delimiter ends the number");

    let postgres: Vec<ScriptTokenKind> = plan(SqlGrammar::PostgreSql, "2fa")
        .tokens(0..3)
        .map(|token| token.kind)
        .collect();
    assert_eq!(postgres, [ScriptTokenKind::Number]);
}

// `MY_LEX_USER_END` and `MY_LEX_HOSTNAME` in `sql/sql_lex.cc`: after `@` MySQL reads a run of ASCII letters, digits,
// `.`, `_` and `$` as one variable or host, a quote as a quoted name, and a second `@` as a system variable.
#[test]
fn a_mysql_user_variable_is_one_word_its_dots_included() {
    let kinds = |text: &str| -> Vec<(ScriptTokenKind, String)> {
        plan(SqlGrammar::MySql, text)
            .tokens(0..text.len())
            .filter(|token| token.kind != ScriptTokenKind::Whitespace)
            .map(|token| (token.kind, text[token.range.clone()].to_owned()))
            .collect()
    };
    let word = |text: &str| (ScriptTokenKind::Word, text.to_owned());
    let punct = |text: &str| (ScriptTokenKind::Punct, text.to_owned());

    assert_eq!(kinds("@u.2"), [word("@u.2")]);
    assert_eq!(kinds("@u.2e+2fa"), [word("@u.2e"), punct("+"), word("2fa")]);
    assert_eq!(kinds("@a$b_1.c"), [word("@a$b_1.c")]);
    assert_eq!(kinds("root@127.0.0.1"), [word("root"), word("@127.0.0.1")]);
    assert_eq!(
        kinds("@@session.x"),
        [punct("@"), punct("@"), word("session"), punct("."), word("x")]
    );
    assert_eq!(
        kinds("@`u`"),
        [punct("@"), (ScriptTokenKind::QuotedIdentifier, "`u`".to_owned())]
    );
    assert_eq!(kinds("@caf\u{e9}"), [word("@caf"), word("\u{e9}")]);

    // A dotted run of any length is read in one pass.
    let long = format!("@t{}", ".1".repeat(50_000));
    assert_eq!(kinds(&long), [word(&long)]);

    let delimited = "DELIMITER $$\nSET @a = 1$$\nDELIMITER ;";
    let variables: Vec<&str> = plan(SqlGrammar::MySql, delimited)
        .tokens(0..delimited.len())
        .filter(|token| delimited[token.range.clone()].starts_with('@'))
        .map(|token| &delimited[token.range.clone()])
        .collect();
    assert_eq!(variables, ["@a"], "a delimiter ends the variable");

    let postgres: Vec<ScriptTokenKind> = plan(SqlGrammar::PostgreSql, "@u.2")
        .tokens(0..4)
        .map(|token| token.kind)
        .collect();
    assert_eq!(postgres[0], ScriptTokenKind::Punct);
}

#[test]
fn a_qualified_name_and_a_range_keep_their_dots() {
    let text = "SELECT t.a, a[1:2], 1..2 FROM t";
    let plan = plan(SqlGrammar::PostgreSql, text);
    let numbers: Vec<&str> = plan
        .tokens(0..text.len())
        .filter(|token| token.kind == ScriptTokenKind::Number)
        .map(|token| &text[token.range.clone()])
        .collect();
    assert_eq!(numbers, ["1", "2", "1", "2"]);
}

// The engines whose language has its own module in `sql_syntax` route
// `statement_access` to it. The module's own tests cover each in depth;
// this checks the dispatch is wired from the public boundary.
#[test]
fn the_new_engine_grammars_tell_reads_from_writes() {
    let cases = [
        (SqlGrammar::Surreal, "SELECT * FROM person", StatementAccess::Read),
        (
            SqlGrammar::Surreal,
            "CREATE person SET name = 'ann'",
            StatementAccess::Write,
        ),
        (SqlGrammar::Surreal, "REMOVE TABLE person", StatementAccess::Destructive),
        (SqlGrammar::Cypher, "MATCH (n) RETURN n", StatementAccess::Read),
        (SqlGrammar::Cypher, "CREATE (n:Person)", StatementAccess::Write),
        (
            SqlGrammar::Cypher,
            "MATCH (n) DETACH DELETE n",
            StatementAccess::Destructive,
        ),
        (SqlGrammar::Etcd, "get /a", StatementAccess::Read),
        (SqlGrammar::Etcd, "put a b", StatementAccess::Write),
        (SqlGrammar::Etcd, "del a --prefix", StatementAccess::Destructive),
        (
            SqlGrammar::Elasticsearch,
            "GET /books/_search\n{}",
            StatementAccess::Read,
        ),
        (
            SqlGrammar::Elasticsearch,
            "POST /books/_doc\n{}",
            StatementAccess::Write,
        ),
        (SqlGrammar::Elasticsearch, "DELETE /books", StatementAccess::Destructive),
        (SqlGrammar::Influx, "SHOW DATABASES", StatementAccess::Read),
        (SqlGrammar::Influx, "CREATE DATABASE d", StatementAccess::Write),
        (SqlGrammar::Influx, "DROP MEASUREMENT cpu", StatementAccess::Destructive),
        (SqlGrammar::Typesense, "GET /collections", StatementAccess::Read),
        (
            SqlGrammar::Typesense,
            "POST /collections/books/documents\n{}",
            StatementAccess::Write,
        ),
        (
            SqlGrammar::Typesense,
            "DELETE /collections/books",
            StatementAccess::Destructive,
        ),
    ];
    for (grammar, text, access) in cases {
        assert_eq!(statement_access(text, grammar), access, "{grammar:?}: {text}");
    }
}
