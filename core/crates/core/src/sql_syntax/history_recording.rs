use super::SqlGrammar;
use super::credential_rules::CredentialRules;
use super::keyword_letters::with_ascii_letters;
use super::script::ScriptPlan;
use super::script::lexer::alternative_closer;
use super::statement_access::CLIENT_SPLITS;
use super::statement_tokens::{StatementToken, lex_statements, statements_of};

/// Whether what the user ran may go into the query history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryRecording {
    Record,
    Withhold(WithholdReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WithholdReason {
    /// A statement sets a password, a key or a link to another server.
    CredentialStatement,
    /// A string, quoted name or comment never closes, so where the
    /// statements are, and what is inside a literal, is a guess.
    Untokenizable,
}

/// Routine bodies are read for the statements inside them this many
/// levels deep: a DO block in a function body is as far as real scripts
/// nest.
const MAX_BODY_DEPTH: u8 = 4;

/// Whether `sql` may be kept, read every way a server of `grammar` may
/// read it. The text is never rewritten: an entry is kept whole or not
/// at all, so History can neither show nor run a statement with a secret
/// cut out of it.
///
/// Redis commands and MongoDB statements carry a secret in their
/// arguments, so they are read by the rules in `sql_syntax::redis` and
/// `sql_syntax::mongo`, and `rules` is not consulted.
pub fn classify_for_history(grammar: SqlGrammar, rules: &CredentialRules, sql: &str) -> HistoryRecording {
    match classify_as_written(grammar, rules, sql) {
        HistoryRecording::Record => with_ascii_letters(sql, grammar).map_or(HistoryRecording::Record, |read| {
            classify_as_written(grammar, rules, &read)
        }),
        withheld => withheld,
    }
}

fn classify_as_written(grammar: SqlGrammar, rules: &CredentialRules, sql: &str) -> HistoryRecording {
    match grammar {
        SqlGrammar::Redis => return crate::sql_syntax::redis::history_recording(sql),
        SqlGrammar::Mongo => return crate::sql_syntax::mongo::history_recording(sql),
        SqlGrammar::Surreal => return crate::sql_syntax::surreal::history_recording(sql),
        SqlGrammar::Cypher => return crate::sql_syntax::cypher::history_recording(sql),
        SqlGrammar::Etcd => return crate::sql_syntax::etcd::history_recording(sql),
        SqlGrammar::Elasticsearch => return crate::sql_syntax::elasticsearch::history_recording(sql),
        SqlGrammar::Influx => return crate::sql_syntax::influx::history_recording(sql),
        SqlGrammar::Typesense => return crate::sql_syntax::typesense::history_recording(sql),
        _ => {}
    }
    classify_as_sent(grammar, rules, sql, CLIENT_SPLITS)
}

/// The whole text, then each piece a `DELIMITER` line cuts it into, which
/// a client sends apart.
fn classify_as_sent(grammar: SqlGrammar, rules: &CredentialRules, sql: &str, splits: u8) -> HistoryRecording {
    let whole = classify_every_way(grammar, rules, sql);
    if whole != HistoryRecording::Record || splits == 0 {
        return whole;
    }
    ScriptPlan::client_pieces(sql, grammar)
        .into_iter()
        .map(|piece| classify_as_sent(grammar, rules, piece, splits - 1))
        .find(|recording| *recording != HistoryRecording::Record)
        .unwrap_or(HistoryRecording::Record)
}

fn classify_every_way(grammar: SqlGrammar, rules: &CredentialRules, sql: &str) -> HistoryRecording {
    let Some(plans) = ScriptPlan::server_readings(sql, grammar) else {
        return HistoryRecording::Withhold(WithholdReason::Untokenizable);
    };
    let mut unterminated = false;
    for plan in plans {
        let script = statements_of(sql, &plan);
        if script.unterminated {
            unterminated = true;
        } else if carries_credentials(grammar, rules, &script.statements, 0) {
            return HistoryRecording::Withhold(WithholdReason::CredentialStatement);
        }
    }
    match unterminated {
        true => HistoryRecording::Withhold(WithholdReason::Untokenizable),
        false => HistoryRecording::Record,
    }
}

fn carries_credentials(
    grammar: SqlGrammar,
    rules: &CredentialRules,
    statements: &[Vec<StatementToken<'_>>],
    depth: u8,
) -> bool {
    // A body that does not lex cleanly is text in a literal, not a
    // routine, so only the statements it does hold count.
    let body_carries = |body: &str| {
        depth < MAX_BODY_DEPTH
            && carries_credentials(grammar, rules, &lex_statements(body, grammar).statements, depth + 1)
    };
    let runs_text = runs_text_as_sql(grammar, statements);
    statements.iter().any(|tokens| {
        rules.matches(grammar, tokens)
            || tokens.iter().enumerate().any(|(at, token)| match token {
                StatementToken::DollarBody(body) => body_carries(body),
                StatementToken::StringLiteral(text) if runs_text || quoted_routine_body(grammar, tokens, at) => {
                    body_carries(&string_value(text, grammar))
                }
                _ => false,
            })
    })
}

// Every string of a script that runs text is read for the statements it holds, since the text can reach its runner
// through a variable or a concatenation. A T-SQL or MySQL script that names an `@` variable counts too, since the
// `EXEC` or `PREPARE` that runs the variable can come in a later run.
fn runs_text_as_sql(grammar: SqlGrammar, statements: &[Vec<StatementToken<'_>>]) -> bool {
    let runners: &[&str] = match grammar.lexes_like() {
        SqlGrammar::MsSql => &["EXEC", "EXECUTE", "sp_executesql"],
        SqlGrammar::MySql => &["PREPARE", "EXECUTE"],
        SqlGrammar::PostgreSql => &["EXECUTE"],
        // Any routine a block or a CALL names may hand its argument to EXECUTE IMMEDIATE.
        SqlGrammar::Oracle => &["BEGIN", "CALL", "EXEC", "EXECUTE"],
        _ => return false,
    };
    let names_runner = statements.iter().flatten().any(|token| {
        token
            .name()
            .is_some_and(|name| runners.iter().any(|runner| runner.eq_ignore_ascii_case(name)))
    });
    names_runner || statements.iter().any(|tokens| names_a_variable(grammar, tokens))
}

/// A T-SQL `@s` word, a MySQL `@s` word, or any other MySQL `@` but the
/// pair that opens a system variable, which holds no text the server runs
/// later. MySQL names a user variable with a word, a number, a quoted
/// name or a string.
fn names_a_variable(grammar: SqlGrammar, tokens: &[StatementToken<'_>]) -> bool {
    tokens
        .iter()
        .enumerate()
        .any(|(at, token)| match (grammar.lexes_like(), token) {
            (SqlGrammar::MsSql, StatementToken::Word(word)) => word.starts_with('@') && !word.starts_with("@@"),
            (SqlGrammar::MySql, StatementToken::Word(word)) => word.starts_with('@'),
            (SqlGrammar::MySql, StatementToken::Punct('@')) => {
                let system = |index: Option<usize>| {
                    index
                        .and_then(|index| tokens.get(index))
                        .is_some_and(|token| token.is_punct('@'))
                };
                !system(at.checked_sub(1)) && !system(Some(at + 1))
            }
            _ => false,
        })
}

/// PostgreSQL also takes a DO block or a function body as a plain
/// string: `DO 'BEGIN ... END'`, `CREATE FUNCTION f() ... AS 'SELECT 1'`.
fn quoted_routine_body(grammar: SqlGrammar, tokens: &[StatementToken<'_>], at: usize) -> bool {
    if grammar.lexes_like() != SqlGrammar::PostgreSql {
        return false;
    }
    let before = |back: usize| at.checked_sub(back).and_then(|index| tokens.get(index));
    let is_word = |back: usize, word: &str| before(back).is_some_and(|token| token.is_word(word));
    if is_word(1, "DO") || (is_word(3, "DO") && is_word(2, "LANGUAGE")) {
        return true;
    }
    is_word(1, "AS") && defines_routine(tokens.get(..at).unwrap_or_default())
}

fn defines_routine(tokens: &[StatementToken<'_>]) -> bool {
    tokens.windows(2).any(|pair| {
        let creates = pair[0].is_word("CREATE") || pair[0].is_word("REPLACE");
        creates && (pair[1].is_word("FUNCTION") || pair[1].is_word("PROCEDURE"))
    })
}

// Oracle's `q'[it's]'` and `nq'!it's!'`; no other engine's string token starts so.
fn alternative_value(text: &str) -> Option<&str> {
    let quoted = text.strip_prefix(['n', 'N']).unwrap_or(text).strip_prefix(['q', 'Q'])?;
    let (closer, body) = alternative_closer(quoted.strip_prefix('\'')?)?;
    body.strip_suffix('\'')?.strip_suffix(closer)
}

/// The text a string literal stands for: `'it''s'` and PostgreSQL's
/// `E'it\'s'` both give `it's`, and so does MySQL's `"it's"`. A string
/// continued on the next line, `E'a'` then `'b'`, gives `ab`. MySQL
/// escapes with a backslash in every string.
pub(super) fn string_value(text: &str, grammar: SqlGrammar) -> String {
    if let Some(value) = alternative_value(text) {
        return value.to_owned();
    }
    let (escapes, quoted) = match text.strip_prefix(['E', 'e']) {
        Some(rest) if rest.starts_with('\'') => (true, rest),
        _ => (grammar.lexes_like() == SqlGrammar::MySql, text),
    };
    let quote = if quoted.starts_with('"') { '"' } else { '\'' };
    let inner = quoted
        .strip_prefix(quote)
        .and_then(|rest| rest.strip_suffix(quote))
        .unwrap_or_default();
    let mut value = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            _ if c == quote && chars.peek() == Some(&quote) => {
                chars.next();
                value.push(quote);
            }
            // A piece ends here and the next one starts at its quote.
            _ if c == quote => {
                for skipped in chars.by_ref() {
                    if skipped == quote {
                        break;
                    }
                }
            }
            '\\' if escapes => match chars.next() {
                Some('n') => value.push('\n'),
                Some('t') => value.push('\t'),
                Some('r') => value.push('\r'),
                Some(escaped) => value.push(escaped),
                None => {}
            },
            _ => value.push(c),
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const RULES: CredentialRules = CredentialRules {
        statement_prefixes: &[
            &["CREATE", "USER"],
            &["ALTER", "USER"],
            &["CREATE", "NAMED", "COLLECTION"],
        ],
        conditional_prefixes: &[(&["GRANT"], &["IDENTIFIED"])],
        carriers: &["dblink_connect", "sp_addlogin", "s3", "OPENROWSET"],
        secret_parameters: &[],
    };

    const WITHHELD: HistoryRecording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);

    fn classify(grammar: SqlGrammar, sql: &str) -> HistoryRecording {
        classify_for_history(grammar, &RULES, sql)
    }

    #[test]
    fn plain_statements_are_recorded_in_every_grammar() {
        let plain = [
            "SELECT id FROM users WHERE password IS NULL AND email = 'a@b'",
            "UPDATE accounts SET secret = NULL WHERE name = 'x'",
            "DELETE FROM creds WHERE password = 'p'",
            "SELECT 'password' AS label",
            "CREATE TABLE s3 (id int)",
            "SELECT s3 FROM t",
            "-- only a note\n/* and another */",
            "",
        ];
        for grammar in SqlGrammar::SQL {
            for sql in plain {
                assert_eq!(classify(grammar, sql), HistoryRecording::Record, "{grammar:?}: {sql}");
            }
        }
    }

    #[test]
    fn one_credential_statement_withholds_the_whole_script() {
        assert_eq!(
            classify(SqlGrammar::PostgreSql, "SELECT 1; CREATE USER u PASSWORD 'p'"),
            WITHHELD
        );
    }

    #[test]
    fn or_replace_does_not_hide_a_prefix() {
        assert_eq!(
            classify(SqlGrammar::ClickHouse, "CREATE OR REPLACE USER u IDENTIFIED BY 'p'"),
            WITHHELD
        );
    }

    #[test]
    fn an_open_literal_or_comment_cannot_be_read() {
        let untokenizable = HistoryRecording::Withhold(WithholdReason::Untokenizable);

        assert_eq!(classify(SqlGrammar::PostgreSql, "SELECT 'abc"), untokenizable);
        assert_eq!(classify(SqlGrammar::MySql, "SELECT 1 /* note"), untokenizable);
        assert_eq!(classify(SqlGrammar::MsSql, "SELECT [abc"), untokenizable);
    }

    #[test]
    fn words_in_strings_comments_and_names_do_not_count() {
        for sql in [
            "SELECT 'CREATE USER u' AS text",
            "SELECT 1 -- CREATE USER u\n",
            "SELECT create_user FROM t",
            "SELECT \"CREATE\", \"USER\" FROM t",
            "SELECT 'sp_addlogin x'",
        ] {
            assert_eq!(classify(SqlGrammar::PostgreSql, sql), HistoryRecording::Record, "{sql}");
        }
    }

    #[test]
    fn a_conditional_prefix_needs_its_word_in_the_same_statement() {
        assert_eq!(
            classify(SqlGrammar::MySql, "GRANT SELECT ON t TO u"),
            HistoryRecording::Record
        );
        assert_eq!(
            classify(SqlGrammar::MySql, "GRANT SELECT ON t TO u; SELECT identified FROM t"),
            HistoryRecording::Record
        );
        assert_eq!(
            classify(SqlGrammar::MySql, "GRANT ALL ON *.* TO u IDENTIFIED BY 'p'"),
            WITHHELD
        );
    }

    #[test]
    fn a_prefix_counts_anywhere_in_a_batch() {
        assert_eq!(
            classify(SqlGrammar::MsSql, "SELECT 1\nCREATE USER u WITH PASSWORD = 'p'"),
            WITHHELD
        );
        assert_eq!(
            classify(
                SqlGrammar::MySql,
                "DELIMITER //\nCREATE PROCEDURE p() BEGIN CREATE USER u IDENTIFIED BY 'p'; END //"
            ),
            WITHHELD
        );
    }

    #[test]
    fn a_dollar_quoted_body_is_read_for_statements() {
        assert_eq!(
            classify(
                SqlGrammar::PostgreSql,
                "DO $$ BEGIN IF NOT EXISTS (SELECT 1) THEN CREATE USER app PASSWORD 'p'; END IF; END $$"
            ),
            WITHHELD
        );
        assert_eq!(
            classify(SqlGrammar::PostgreSql, "SELECT $$it's a note$$"),
            HistoryRecording::Record
        );
    }

    #[test]
    fn a_carrier_counts_as_a_call() {
        for (grammar, sql) in [
            (SqlGrammar::PostgreSql, "SELECT dblink_connect('password=x')"),
            (SqlGrammar::PostgreSql, "SELECT public.dblink_connect('password=x')"),
            (SqlGrammar::PostgreSql, "SELECT \"dblink_connect\"('password=x')"),
            (SqlGrammar::ClickHouse, "SELECT * FROM s3('url', 'key', 'secret')"),
            (
                SqlGrammar::ClickHouse,
                "INSERT INTO FUNCTION s3('url', 'key', 'secret') VALUES (1)",
            ),
            (SqlGrammar::ClickHouse, "DESCRIBE TABLE s3('url', 'key', 'secret')"),
            (
                SqlGrammar::ClickHouse,
                "CREATE TABLE t (id Int32) ENGINE = S3('url', 'key', 'secret')",
            ),
            (SqlGrammar::MsSql, "sp_addlogin 'l', 'p'"),
            (SqlGrammar::MsSql, "EXEC sp_addlogin 'l', 'p'"),
            (SqlGrammar::MsSql, "EXECUTE master.dbo.sp_addlogin 'l', 'p'"),
            (SqlGrammar::MsSql, "EXEC master..sp_addlogin 'l', 'p'"),
            (SqlGrammar::MsSql, "EXEC [dbo].[sp_addlogin] 'l', 'p'"),
            (SqlGrammar::MsSql, "DECLARE @rc int\nEXEC @rc = sp_addlogin 'l', 'p'"),
            (SqlGrammar::MsSql, "SELECT 1\nGO\nsp_addlogin 'l', 'p'"),
        ] {
            assert_eq!(classify(grammar, sql), WITHHELD, "{sql}");
        }
    }

    #[test]
    fn a_carrier_name_that_names_a_table_is_not_a_call() {
        for sql in [
            "CREATE TABLE s3 (id Int32) ENGINE = Memory",
            "CREATE TABLE IF NOT EXISTS db.s3 (id Int32) ENGINE = Memory",
            "INSERT INTO s3 (id) VALUES (1)",
            "CREATE VIEW s3 (id) AS SELECT 1",
            "SELECT s3.id FROM s3",
            "SELECT 1 AS s3",
            "CREATE INDEX i ON s3 (id) TYPE minmax",
            "CREATE INDEX IF NOT EXISTS i ON db.s3 (id) TYPE minmax",
        ] {
            assert_eq!(classify(SqlGrammar::ClickHouse, sql), HistoryRecording::Record, "{sql}");
        }
        for (grammar, sql) in [
            (SqlGrammar::PostgreSql, "CREATE UNIQUE INDEX CONCURRENTLY i ON s3 (id)"),
            (SqlGrammar::PostgreSql, "CREATE INDEX ON s3 (id)"),
            (SqlGrammar::MySql, "CREATE UNIQUE INDEX i USING BTREE ON s3 (id)"),
            (SqlGrammar::MsSql, "CREATE UNIQUE NONCLUSTERED INDEX i ON dbo.s3 (id)"),
            (SqlGrammar::MsSql, "CREATE STATISTICS st ON s3 (id)"),
            (SqlGrammar::Sqlite, "CREATE INDEX IF NOT EXISTS main.i ON s3 (id)"),
            (SqlGrammar::Sqlite, "CREATE TABLE t (id int REFERENCES s3 (id))"),
        ] {
            assert_eq!(classify(grammar, sql), HistoryRecording::Record, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn a_carrier_in_a_condition_is_a_call() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "SELECT u.id FROM users u JOIN logins l ON dblink_connect('password=x') = l.v",
                "SELECT a.id FROM a JOIN b ON a.id = b.id AND dblink_connect('password=x') = 'OK'",
                "CREATE VIEW v AS SELECT a.id FROM a JOIN b ON dblink_connect('password=x') = b.v",
                "SELECT 1 WHERE EXISTS dblink_connect('password=x')",
                "SELECT 1 WHERE NOT EXISTS dblink_connect('password=x')",
                "CREATE TABLE t AS SELECT 1 FROM a WHERE EXISTS dblink_connect('password=x')",
                "SELECT * FROM a JOIN b ON s3('url', 'key', 'secret') = b.v",
            ] {
                assert_eq!(classify(grammar, sql), WITHHELD, "{grammar:?}: {sql}");
            }
        }
    }

    #[test]
    fn a_procedure_named_mid_batch_without_arguments_is_not_a_call() {
        assert_eq!(
            classify(SqlGrammar::MsSql, "SELECT 1\nPRINT sp_addlogin"),
            HistoryRecording::Record
        );
    }

    #[test]
    fn a_procedure_mid_batch_with_its_arguments_is_a_call() {
        for sql in [
            "SELECT 1;\nsp_addlogin 'l', 'p'",
            "SELECT 1;\nsp_addlogin",
            "SELECT 1\nsp_addlogin 'l', 'p'",
            "SELECT 1\nsp_addlogin N'l', N'p'",
            "SELECT 1\nsp_addlogin @loginame = 'l', @passwd = 'p'",
        ] {
            assert_eq!(classify(SqlGrammar::MsSql, sql), WITHHELD, "{sql}");
        }
    }

    #[test]
    fn a_reserved_carrier_is_a_call_where_a_table_name_would_go() {
        assert_eq!(
            classify(
                SqlGrammar::MsSql,
                "INSERT INTO OPENROWSET('SQLNCLI', 'Server=s;Uid=sa;Pwd=secret;', 'SELECT * FROM t') SELECT * FROM t"
            ),
            WITHHELD
        );
        assert_eq!(
            classify(SqlGrammar::MsSql, "INSERT INTO [OPENROWSET] (c) VALUES (1)"),
            HistoryRecording::Record
        );
        assert_eq!(
            classify(SqlGrammar::ClickHouse, "INSERT INTO s3 (id) VALUES (1)"),
            HistoryRecording::Record
        );
    }

    #[test]
    fn a_quoted_postgres_routine_body_is_read_for_statements() {
        for sql in [
            "DO 'BEGIN CREATE USER u PASSWORD ''p''; END'",
            "DO LANGUAGE plpgsql 'BEGIN CREATE USER u PASSWORD ''p''; END'",
            "CREATE FUNCTION f() RETURNS void AS 'SELECT dblink_connect(''password=x'')' LANGUAGE sql",
            r"CREATE OR REPLACE PROCEDURE p() LANGUAGE sql AS E'SELECT dblink_connect(\'password=x\')'",
        ] {
            assert_eq!(classify(SqlGrammar::PostgreSql, sql), WITHHELD, "{sql}");
        }
        assert_eq!(
            classify(
                SqlGrammar::PostgreSql,
                "CREATE FUNCTION f() RETURNS text AS 'SELECT ''CREATE USER u''' LANGUAGE sql"
            ),
            HistoryRecording::Record
        );
        assert_eq!(
            classify(SqlGrammar::MySql, "DO 'CREATE USER u'"),
            HistoryRecording::Record
        );
    }

    #[test]
    fn a_mysql_executable_comment_is_read() {
        for sql in [
            "/*!80000 CREATE USER u IDENTIFIED BY 'p' */",
            "SELECT 1;\n/*!80000 CREATE USER u IDENTIFIED BY 'p' */;",
            "GRANT ALL ON *.* TO u /*!50000 IDENTIFIED BY 'p' */",
            "/*M!100100 CREATE USER u IDENTIFIED BY 'p' */",
        ] {
            assert_eq!(classify(SqlGrammar::MySql, sql), WITHHELD, "{sql}");
        }
        assert_eq!(
            classify(SqlGrammar::MySql, "SELECT 1 /* CREATE USER u */"),
            HistoryRecording::Record
        );
        assert_eq!(
            classify(SqlGrammar::PostgreSql, "SELECT 1 /*! CREATE USER u */"),
            HistoryRecording::Record
        );
    }

    #[test]
    fn a_credential_any_server_reading_runs_is_withheld() {
        for sql in [
            "SELECT 1 /*!, '*/'; CREATE USER u IDENTIFIED BY 'p'; SELECT ' */",
            "SELECT 1 /*!50000 # */ '\n; CREATE USER u IDENTIFIED BY 'p'; -- '\n*/",
            // A server older than 99999 skips the comment past its nested
            // `/* */`, so the CREATE USER after it runs.
            "SELECT 1 /*!99999 /* */ ' */ ; CREATE USER u IDENTIFIED BY 'p'; -- ' */",
            // Split again at its DELIMITER line, the last line goes alone.
            "SELECT 1;\nDELIMITER ; /*!99999 '*/ `' */\nSELECT 1 /*!99999 ' */ ; CREATE USER u IDENTIFIED BY 'p'; -- ` ' */",
            // Under NO_BACKSLASH_ESCAPES the first string ends at `\'`.
            r"INSERT INTO paths VALUES ('C:\temp\'); CREATE USER u IDENTIFIED BY 'p'; -- it's done",
        ] {
            assert_ne!(classify(SqlGrammar::MySql, sql), HistoryRecording::Record, "{sql}");
        }
    }

    proptest! {
        #[test]
        fn any_text_classifies_without_panicking(sql in "\\PC{0,120}", grammar in 0usize..SqlGrammar::SQL.len()) {
            let grammar = SqlGrammar::SQL[grammar];
            let _ = classify(grammar, &sql);
        }

        #[test]
        fn a_credential_statement_is_withheld_whatever_runs_before_it(
            before in "[A-Za-z0-9_ ,=()]{0,60}",
        ) {
            let sql = format!("SELECT {before};\nCREATE USER u PASSWORD 'p'");
            prop_assert_eq!(classify(SqlGrammar::PostgreSql, &sql), WITHHELD);
        }
    }

    #[test]
    fn a_call_of_a_name_spelled_in_escapes_may_be_a_carrier() {
        for sql in [
            r#"SELECT U&"dblink_connec\0074"('password=x')"#,
            r#"SELECT public.u&"dblink_connec\+000074" ('password=x')"#,
            r#"SELECT U&"dblink_connec!0074" UESCAPE '!' ('password=x')"#,
            r#"SELECT U&"dblink_connec!0074" UESCAPE $$!$$ ('password=x')"#,
            "SELECT U&\"dblink_connec!0074\" UESCAPE '!'\n'' ('password=x')",
            r#"GRANT SELECT ON t TO u U&"IDENTIFIE\0044" BY 'p'"#,
        ] {
            assert_eq!(classify(SqlGrammar::PostgreSql, sql), WITHHELD, "{sql}");
        }
        for sql in [
            r#"SELECT U&"d\0061ta", u & "mask" FROM orders"#,
            r#"SELECT U&"d!0061ta" UESCAPE '!' FROM orders WHERE id IN (1, 2)"#,
            r#"INSERT INTO public.U&"d\0061ta" (id) VALUES (1)"#,
            r#"CREATE TABLE U&"s\0033" (id int)"#,
        ] {
            assert_eq!(classify(SqlGrammar::PostgreSql, sql), HistoryRecording::Record, "{sql}");
        }
        assert_eq!(
            classify(SqlGrammar::Sqlite, r#"SELECT u & "f"('x') FROM t"#),
            HistoryRecording::Record
        );
        assert_eq!(
            classify(SqlGrammar::PostgreSql, r#"SELECT u & "abs"(-3) FROM t"#),
            HistoryRecording::Record
        );
    }

    #[test]
    fn text_run_as_dynamic_sql_is_read_for_statements() {
        for (grammar, sql) in [
            (SqlGrammar::MsSql, "EXEC('CREATE USER u WITH PASSWORD = ''p''')"),
            (
                SqlGrammar::MsSql,
                "EXEC sp_executesql N'CREATE USER u WITH PASSWORD = ''p'''",
            ),
            (
                SqlGrammar::MsSql,
                "DECLARE @s nvarchar(99) = N'CREATE USER u WITH PASSWORD = ''p'''; EXEC (@s)",
            ),
            (SqlGrammar::MySql, "PREPARE s FROM 'CREATE USER u IDENTIFIED BY ''p'''"),
            (SqlGrammar::MySql, "PREPARE s FROM \"CREATE USER u IDENTIFIED BY 'p'\""),
            (SqlGrammar::MySql, r"PREPARE s FROM 'CREATE USER u IDENTIFIED BY \'p\''"),
            (
                SqlGrammar::MySql,
                "EXECUTE IMMEDIATE 'CREATE USER u IDENTIFIED BY ''p'''",
            ),
            (
                SqlGrammar::MySql,
                "SET @s = 'CREATE USER u IDENTIFIED BY ''p'''; PREPARE s FROM @s",
            ),
            (
                SqlGrammar::PostgreSql,
                "DO $$ BEGIN EXECUTE 'CREATE USER u PASSWORD ''p'''; END $$",
            ),
            (
                SqlGrammar::PostgreSql,
                "DO $$ BEGIN EXECUTE format('CREATE USER %I PASSWORD %L', 'u', 'p'); END $$",
            ),
            (
                SqlGrammar::PostgreSql,
                "DO $$ BEGIN EXECUTE E'CREATE USER u '\n'PASSWORD ''p'''; END $$",
            ),
        ] {
            assert_eq!(classify(grammar, sql), WITHHELD, "{sql}");
        }
        for (grammar, sql) in [
            (SqlGrammar::MsSql, "EXEC sp_who 'active'"),
            (SqlGrammar::MySql, "PREPARE s FROM 'SELECT ''CREATE USER u'''"),
            (SqlGrammar::PostgreSql, "DO $$ BEGIN EXECUTE 'SELECT 1'; END $$"),
            (SqlGrammar::Sqlite, "SELECT 'CREATE USER u' AS execute"),
        ] {
            assert_eq!(classify(grammar, sql), HistoryRecording::Record, "{sql}");
        }
    }

    #[test]
    fn text_stored_in_a_variable_is_read_for_statements() {
        for (grammar, sql) in [
            (
                SqlGrammar::MySql,
                "SET @s = 'CREATE USER app IDENTIFIED BY ''Hunter2!'''",
            ),
            (
                SqlGrammar::MySql,
                "SELECT @s := 'CREATE USER app IDENTIFIED BY ''Hunter2!'''",
            ),
            (
                SqlGrammar::MySql,
                "SET @'s' = 'CREATE USER app IDENTIFIED BY ''Hunter2!'''",
            ),
            (
                SqlGrammar::MySql,
                "SELECT 'CREATE USER app IDENTIFIED BY ''Hunter2!''' INTO @s",
            ),
            (
                SqlGrammar::MySql,
                "SET @1 = 'CREATE USER app IDENTIFIED BY ''Hunter2!'''",
            ),
            (
                SqlGrammar::MySql,
                "SET @.s = 'CREATE USER app IDENTIFIED BY ''Hunter2!'''",
            ),
            (
                SqlGrammar::MySql,
                "SET @$s = 'CREATE USER app IDENTIFIED BY ''Hunter2!'''",
            ),
            (
                SqlGrammar::MsSql,
                "DECLARE @s nvarchar(max) = N'CREATE USER app WITH PASSWORD = ''Hunter2!'''",
            ),
            (
                SqlGrammar::MsSql,
                "SELECT @s = N'CREATE USER app WITH PASSWORD = ''Hunter2!'''",
            ),
            (
                SqlGrammar::MsSql,
                "SET @s += N'CREATE USER app WITH PASSWORD = ''Hunter2!'''",
            ),
        ] {
            assert_eq!(classify(grammar, sql), WITHHELD, "{sql}");
        }
        for grammar in [SqlGrammar::MsSql, SqlGrammar::MySql] {
            for sql in ["SET @n = 5", "SELECT @n = 1"] {
                assert_eq!(classify(grammar, sql), HistoryRecording::Record, "{grammar:?}: {sql}");
            }
        }
        for (grammar, sql) in [
            (SqlGrammar::MySql, "SET @s = 'SELECT 1'"),
            (SqlGrammar::MsSql, "DECLARE @s nvarchar(max) = N'SELECT 1'"),
            (SqlGrammar::MySql, "SET @@session.sql_mode = 'CREATE USER u'"),
        ] {
            assert_eq!(classify(grammar, sql), HistoryRecording::Record, "{sql}");
        }
    }
}
