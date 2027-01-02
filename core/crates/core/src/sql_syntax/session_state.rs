use std::collections::BTreeSet;

use super::SqlGrammar;
use super::keyword_letters::with_ascii_letters;
use super::script::{LexicalSettings, ScriptPlan};
use super::statement_tokens::{StatementToken, lex_statements, statements_of};

/// What a statement can leave on its session, gone once the connection is. Kinds only: a `SET` can carry a secret, so
/// no name and no value is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SessionStateKind {
    TemporaryObjects,
    SessionSettings,
    UserVariables,
    PreparedStatements,
    HeldCursors,
    SessionLocks,
    Listeners,
}

use SessionStateKind::{
    HeldCursors, Listeners, PreparedStatements, SessionLocks, SessionSettings, TemporaryObjects, UserVariables,
};

type Tokens<'a> = [StatementToken<'a>];
type Held = BTreeSet<SessionStateKind>;

// A longer text is data, such as the rows of an INSERT.
const READ_BYTES: usize = 64 * 1024;

const PG_SESSION_LOCKS: [&str; 4] = [
    "PG_ADVISORY_LOCK",
    "PG_ADVISORY_LOCK_SHARED",
    "PG_TRY_ADVISORY_LOCK",
    "PG_TRY_ADVISORY_LOCK_SHARED",
];

/// What a session that held `held` holds after `sql` was sent on it. A statement that did not complete may have set
/// something up before it ended, but clears nothing. MySQL's executable comments count whichever versions run them.
pub fn session_state_after(sql: &str, grammar: SqlGrammar, held: &Held, completed: bool) -> Held {
    let mut after = state_as_written(sql, grammar, held, completed);
    if let Some(read) = with_ascii_letters(&sql[..sql.floor_char_boundary(READ_BYTES)], grammar) {
        after.extend(state_as_written(&read, grammar, held, completed));
    }
    after
}

fn state_as_written(sql: &str, grammar: SqlGrammar, held: &Held, completed: bool) -> Held {
    let head = &sql[..sql.floor_char_boundary(READ_BYTES)];
    let after = |plan: &ScriptPlan| {
        let mut held = held.clone();
        for statement in &statements_of(head, plan).statements {
            match grammar {
                SqlGrammar::PostgreSql
                | SqlGrammar::CockroachDb
                | SqlGrammar::KingbaseEs
                | SqlGrammar::Trino
                | SqlGrammar::Snowflake
                | SqlGrammar::CloudflareR2Sql => postgres(statement, completed, &mut held),
                SqlGrammar::MySql | SqlGrammar::StarRocks | SqlGrammar::BigQuery => {
                    mysql(statement, &mut held);
                    // MySQL gets one statement at a time, so what follows is a routine's body.
                    if is_any(statement.first(), &["CREATE"]) {
                        break;
                    }
                }
                SqlGrammar::MsSql | SqlGrammar::Hana => sql_server(statement, &mut held),
                SqlGrammar::Oracle => oracle(statement, &mut held),
                SqlGrammar::Sqlite => temporary(statement, |schema| schema.eq_ignore_ascii_case("temp"), &mut held),
                SqlGrammar::DuckDb => duckdb(statement, &mut held),
                SqlGrammar::ClickHouse => clickhouse(statement, &mut held),
                SqlGrammar::Cql
                | SqlGrammar::Redis
                | SqlGrammar::Mongo
                | SqlGrammar::Surreal
                | SqlGrammar::Cypher
                | SqlGrammar::Etcd
                | SqlGrammar::Elasticsearch
                | SqlGrammar::Influx
                | SqlGrammar::Typesense => {}
            }
        }
        held
    };
    match ScriptPlan::server_readings(head, grammar) {
        Some(plans) => plans.flat_map(|plan| after(&plan)).collect(),
        None => after(&ScriptPlan::build(head, grammar, LexicalSettings::default_for(grammar))),
    }
}

fn postgres(tokens: &Tokens<'_>, completed: bool, held: &mut Held) {
    let next = |words: &[&str]| is_any(tokens.get(1), words);
    let verb = |words: &[&str]| is_any(tokens.first(), words);
    if verb(&["CREATE"]) {
        if !spells_anywhere(tokens, &["ON", "COMMIT", "DROP"]) {
            temporary(tokens, is_pg_temp, held);
        }
        return;
    }
    if verb(&["PREPARE"]) {
        if !next(&["TRANSACTION"]) {
            held.insert(PreparedStatements);
        }
        return;
    }
    if verb(&["EXPLAIN"]) {
        return;
    }
    if verb(&["SET"]) && !next(&["LOCAL", "TRANSACTION", "CONSTRAINTS"]) {
        held.insert(SessionSettings);
    } else if verb(&["LISTEN"]) {
        held.insert(Listeners);
    } else if verb(&["DECLARE"]) {
        let query = tokens.iter().position(|token| token.is_word("FOR"));
        if spells_anywhere(&tokens[..query.unwrap_or(tokens.len())], &["WITH", "HOLD"]) {
            held.insert(HeldCursors);
        }
    } else if verb(&["SELECT", "WITH"]) && selects_into_pg_temp(tokens) {
        held.insert(TemporaryObjects);
    }
    if calls(tokens, &PG_SESSION_LOCKS).next().is_some() {
        held.insert(SessionLocks);
    }
    // `set_config(name, value, true)` lasts until the transaction ends.
    let lasts = |arguments: &Tokens<'_>| !matches!(at_commas(arguments).get(2), Some([only]) if only.is_word("TRUE"));
    if calls(tokens, &["SET_CONFIG"]).any(lasts) {
        held.insert(SessionSettings);
    }

    if !completed {
        return;
    }
    // RESET ALL is not here: it leaves the role and the session authorization as they were set.
    if verb(&["DISCARD"]) && next(&["ALL"]) {
        held.clear();
    } else if verb(&["DISCARD"]) && next(&["TEMP", "TEMPORARY"]) {
        held.remove(&TemporaryObjects);
    } else if verb(&["DEALLOCATE"]) && is_any(tokens.last(), &["ALL"]) {
        held.remove(&PreparedStatements);
    } else if verb(&["UNLISTEN"]) && tokens.get(1).is_some_and(|token| token.is_punct('*')) {
        held.remove(&Listeners);
    }
}

fn is_pg_temp(schema: &str) -> bool {
    schema
        .get(..7)
        .is_some_and(|start| start.eq_ignore_ascii_case("pg_temp"))
}

fn selects_into_pg_temp(tokens: &Tokens<'_>) -> bool {
    tokens.iter().enumerate().any(|(index, token)| {
        token.is_word("INTO")
            && (is_any(tokens.get(index + 1), &["TEMP", "TEMPORARY"]) || in_schema(tokens, index + 1, is_pg_temp))
    })
}

fn mysql(tokens: &Tokens<'_>, held: &mut Held) {
    let verb = |word: &str| is_any(tokens.first(), &[word]);
    if verb("CREATE") {
        temporary(tokens, |_| false, held);
        return;
    }
    if verb("PREPARE") {
        held.insert(PreparedStatements);
    } else if verb("LOCK") {
        held.insert(SessionLocks);
    } else if verb("SET") {
        mysql_set(&tokens[1..], held);
    }
    if calls(tokens, &["GET_LOCK"]).next().is_some() {
        held.insert(SessionLocks);
    }
    let assigns = tokens.iter().enumerate().any(|(index, token)| {
        is_user_variable(token)
            && (index.checked_sub(1).is_some_and(|before| tokens[before].is_word("INTO"))
                || matches!(tokens.get(index + 1..index + 3), Some([colon, equals]) if colon.is_punct(':') && equals.is_punct('=')))
    });
    if assigns {
        held.insert(UserVariables);
    }
}

// `@@name` lexes as two `@` and a word.
fn is_user_variable(token: &StatementToken<'_>) -> bool {
    matches!(token, StatementToken::Word(word) if word.starts_with('@'))
}

fn mysql_set(assignments: &Tokens<'_>, held: &mut Held) {
    // An account's password or default role, a setting for one statement, the next transaction only, a thread's group.
    let elsewhere = ["PASSWORD", "DEFAULT", "STATEMENT", "TRANSACTION", "RESOURCE"];
    if is_any(assignments.first(), &elsewhere) {
        return;
    }
    // A scope keyword holds for the assignments after it that name none.
    let mut global = false;
    for assignment in at_commas(assignments) {
        let Some(first) = assignment.iter().find(|token| !token.is_punct('@')) else {
            continue;
        };
        let names_global = is_any(Some(first), &["GLOBAL", "PERSIST", "PERSIST_ONLY"]);
        if is_user_variable(first) {
            held.insert(UserVariables);
        } else if assignment[0].is_punct('@') {
            if !names_global {
                held.insert(SessionSettings);
            }
        } else {
            global = names_global || global && !is_any(Some(first), &["SESSION", "LOCAL"]);
            if !global {
                held.insert(SessionSettings);
            }
        }
    }
}

// SQL Server is sent whole batches, which need no `;` between their statements.
fn sql_server(tokens: &Tokens<'_>, held: &mut Held) {
    let names_temporary = |at: usize| {
        tokens
            .get(at)
            .and_then(StatementToken::name)
            .is_some_and(|name| name.starts_with('#'))
    };
    if let Some(module) = sql_server_module(tokens) {
        // The module is the batch, and its body runs later.
        if names_temporary(module + 1) {
            held.insert(TemporaryObjects);
        }
        return;
    }
    for (index, token) in tokens.iter().enumerate() {
        let next = tokens.get(index + 1);
        if (token.is_word("INTO") || spells(tokens, index.saturating_sub(1), &["CREATE", "TABLE"]))
            && names_temporary(index + 1)
        {
            held.insert(TemporaryObjects);
        } else if token.is_word("SET") && sets_option(tokens, index) {
            held.insert(SessionSettings);
        } else if is_any(Some(token), &["EXEC", "EXECUTE"]) && is_any(next, &["AS"]) {
            if !tokens[index..].iter().any(|token| token.is_word("REVERT")) {
                held.insert(SessionSettings);
            }
        } else if let Some(name) = token.name() {
            if name.eq_ignore_ascii_case("sp_set_session_context") || name.eq_ignore_ascii_case("sp_setapprole") {
                held.insert(SessionSettings);
            } else if name.eq_ignore_ascii_case("sp_getapplock") {
                held.insert(SessionLocks);
            }
        }
    }
}

// Where `CREATE OR ALTER PROCEDURE` and its kin say what they define.
fn sql_server_module(tokens: &Tokens<'_>) -> Option<usize> {
    if !is_any(tokens.first(), &["CREATE", "ALTER"]) {
        return None;
    }
    let at = if spells(tokens, 1, &["OR", "ALTER"]) { 3 } else { 1 };
    is_any(tokens.get(at), &["PROC", "PROCEDURE", "FUNCTION", "TRIGGER"]).then_some(at)
}

// `SET NOCOUNT ON`, and not the SET of an UPDATE, a variable, a foreign key or ALTER DATABASE.
fn sets_option(tokens: &Tokens<'_>, set: usize) -> bool {
    let Some(StatementToken::Word(option)) = tokens.get(set + 1) else {
        return false;
    };
    let is_punct = |at: usize, punct: char| tokens.get(at).is_some_and(|token| token.is_punct(punct));
    let assigns = is_punct(set + 2, '=') || is_punct(set + 2, '.') || is_punct(set + 3, '=');
    let alters_database = set.checked_sub(2).is_some_and(|at| tokens[at].is_word("DATABASE"));
    !(option.starts_with('@') || is_any(tokens.get(set + 1), &["NULL", "DEFAULT"]) || assigns || alters_database)
}

fn oracle(tokens: &Tokens<'_>, held: &mut Held) {
    let alters_session =
        spells(tokens, 0, &["ALTER", "SESSION"]) && is_any(tokens.get(2), &["SET", "ENABLE", "DISABLE", "FORCE"]);
    if alters_session || spells(tokens, 0, &["SET", "ROLE"]) {
        held.insert(SessionSettings);
    } else if spells(tokens, 0, &["CREATE", "PRIVATE", "TEMPORARY"])
        && spells_anywhere(tokens, &["PRESERVE", "DEFINITION"])
    {
        held.insert(TemporaryObjects);
    }
}

fn duckdb(tokens: &Tokens<'_>, held: &mut Held) {
    temporary(tokens, |schema| schema.eq_ignore_ascii_case("temp"), held);
    if is_any(tokens.first(), &["SET"]) {
        if is_any(tokens.get(1), &["VARIABLE"]) {
            held.insert(UserVariables);
        } else if !is_any(tokens.get(1), &["GLOBAL"]) {
            held.insert(SessionSettings);
        }
    }
}

fn clickhouse(tokens: &Tokens<'_>, held: &mut Held) {
    for clause in parallel_clauses(tokens) {
        temporary(clause, |_| false, held);
        if spells(clause, 0, &["REPLACE", "TEMPORARY"]) || spells(clause, 0, &["CREATE", "HYPOTHETICAL", "INDEX"]) {
            held.insert(TemporaryObjects);
        }
        // `SET DEFAULT ROLE` changes the account.
        if is_any(clause.first(), &["SET"]) && !spells(clause, 1, &["DEFAULT", "ROLE"]) || switches_user(clause) {
            held.insert(SessionSettings);
        }
    }
}

fn parallel_clauses<'t, 'a>(tokens: &'t Tokens<'a>) -> Vec<&'t Tokens<'a>> {
    let mut clauses = Vec::new();
    let mut rest = tokens;
    while let Some(at) = (0..rest.len()).find(|&at| spells(rest, at, &["PARALLEL", "WITH"])) {
        clauses.push(&rest[..at]);
        rest = &rest[at + 2..];
    }
    clauses.push(rest);
    clauses
}

// `EXECUTE AS bob SELECT 1` is bob for that statement only.
fn switches_user(tokens: &Tokens<'_>) -> bool {
    let host = if tokens.get(3).is_some_and(|token| token.is_punct('@')) {
        2
    } else {
        0
    };
    spells(tokens, 0, &["EXECUTE", "AS"]) && tokens.len() <= 3 + host
}

/// Whether a ClickHouse session holds something once `sql` was sent on it: any kind above, or a transaction, which no
/// kind names.
pub fn clickhouse_session_holds(sql: &str) -> bool {
    let grammar = SqlGrammar::ClickHouse;
    let opens_transaction =
        |tokens: &Tokens<'_>| is_any(tokens.first(), &["BEGIN", "START"]) && is_any(tokens.get(1), &["TRANSACTION"]);
    !session_state_after(sql, grammar, &Held::new(), true).is_empty()
        || lex_statements(&sql[..sql.floor_char_boundary(READ_BYTES)], grammar)
            .statements
            .iter()
            .flat_map(|statement| parallel_clauses(statement))
            .any(opens_transaction)
}

// `CREATE TEMP TABLE t`, or `CREATE TABLE temp.t` where `is_temporary` knows the schema.
fn temporary(tokens: &Tokens<'_>, is_temporary: fn(&str) -> bool, held: &mut Held) {
    if !is_any(tokens.first(), &["CREATE"]) {
        return;
    }
    let modifiers = ["OR", "REPLACE", "LOCAL", "GLOBAL", "TEMP", "TEMPORARY"];
    let kind = 1 + tokens[1..]
        .iter()
        .take_while(|token| is_any(Some(token), &modifiers))
        .count();
    let says_so = tokens[1..kind]
        .iter()
        .any(|token| is_any(Some(token), &["TEMP", "TEMPORARY"]));
    let name = kind
        + if spells(tokens, kind + 1, &["IF", "NOT", "EXISTS"]) {
            4
        } else {
            1
        };
    if says_so || in_schema(tokens, name, is_temporary) {
        held.insert(TemporaryObjects);
    }
}

fn in_schema(tokens: &Tokens<'_>, name: usize, is_schema: fn(&str) -> bool) -> bool {
    tokens.get(name).and_then(StatementToken::name).is_some_and(is_schema)
        && tokens.get(name + 1).is_some_and(|token| token.is_punct('.'))
}

fn is_any(token: Option<&StatementToken<'_>>, words: &[&str]) -> bool {
    token.is_some_and(|token| words.iter().any(|word| token.is_word(word)))
}

fn spells(tokens: &Tokens<'_>, at: usize, words: &[&str]) -> bool {
    tokens
        .get(at..at + words.len())
        .is_some_and(|here| here.iter().zip(words).all(|(token, word)| token.is_word(word)))
}

fn spells_anywhere(tokens: &Tokens<'_>, words: &[&str]) -> bool {
    (0..tokens.len()).any(|at| spells(tokens, at, words))
}

// What follows the `(` of each call of one of `functions`.
fn calls<'t, 'a>(tokens: &'t Tokens<'a>, functions: &'t [&str]) -> impl Iterator<Item = &'t Tokens<'a>> {
    (0..tokens.len())
        .filter(move |at| is_any(tokens.get(*at), functions) && tokens.get(at + 1) == Some(&StatementToken::OpenParen))
        .map(|at| &tokens[at + 2..])
}

// `tokens` cut at its own commas, up to the `)` that closes what it is inside.
fn at_commas<'t, 'a>(tokens: &'t Tokens<'a>) -> Vec<&'t Tokens<'a>> {
    let mut parts = Vec::new();
    let (mut start, mut depth, mut end) = (0, 0_usize, tokens.len());
    for (at, token) in tokens.iter().enumerate() {
        match token {
            StatementToken::OpenParen => depth += 1,
            StatementToken::CloseParen if depth == 0 => {
                end = at;
                break;
            }
            StatementToken::CloseParen => depth -= 1,
            StatementToken::Punct(',') if depth == 0 => {
                parts.push(&tokens[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&tokens[start..end]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left_by(sql: &str, grammar: SqlGrammar) -> Vec<SessionStateKind> {
        session_state_after(sql, grammar, &Held::new(), true)
            .into_iter()
            .collect()
    }

    fn check(grammar: SqlGrammar, cases: &[(&str, &[SessionStateKind])]) {
        for (sql, kinds) in cases {
            assert_eq!(left_by(sql, grammar), *kinds, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn postgres_statements_leave_their_state() {
        check(
            SqlGrammar::PostgreSql,
            &[
                ("CREATE TEMP TABLE t (id int)", &[TemporaryObjects]),
                ("CREATE OR REPLACE TEMPORARY VIEW v AS SELECT 1", &[TemporaryObjects]),
                ("CREATE TABLE IF NOT EXISTS pg_temp_3.t (id int)", &[TemporaryObjects]),
                (
                    "CREATE FUNCTION pg_temp.f() RETURNS int LANGUAGE sql AS 'SELECT 1'",
                    &[TemporaryObjects],
                ),
                ("CREATE TEMP TABLE t (id int) ON COMMIT DROP", &[]),
                ("CREATE TABLE temp (id int)", &[]),
                ("SELECT id INTO TEMP t FROM orders", &[TemporaryObjects]),
                (r#"SELECT id INTO "pg_temp".t FROM orders"#, &[TemporaryObjects]),
                (r#"SELECT id INTO "temp" FROM orders"#, &[]),
                ("SET search_path = staging", &[SessionSettings]),
                ("SET SESSION AUTHORIZATION reader", &[SessionSettings]),
                ("SET LOCAL search_path = staging", &[]),
                ("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE", &[]),
                ("SET CONSTRAINTS ALL DEFERRED", &[]),
                (
                    "CREATE FUNCTION f() RETURNS int LANGUAGE sql SET search_path = x AS 'SELECT 1'",
                    &[],
                ),
                (
                    "SELECT set_config('search_path', concat('a', ',', 'b'), false)",
                    &[SessionSettings],
                ),
                ("SELECT set_config('search_path', concat('a', ',', 'b'), true)", &[]),
                ("PREPARE p AS SELECT pg_advisory_lock($1)", &[PreparedStatements]),
                ("PREPARE TRANSACTION 'tx1'", &[]),
                ("DECLARE c CURSOR WITH HOLD FOR SELECT 1", &[HeldCursors]),
                ("DECLARE c CURSOR FOR SELECT 1", &[]),
                ("SELECT pg_catalog.pg_advisory_lock(42)", &[SessionLocks]),
                ("SELECT pg_advisory_xact_lock(42)", &[]),
                ("EXPLAIN SELECT pg_advisory_lock(42)", &[]),
                ("LISTEN orders_changed", &[Listeners]),
                ("SELECT 'SET search_path = x' -- SET a = 1", &[]),
            ],
        );
    }

    #[test]
    fn a_statement_clears_only_what_it_names_and_only_once_it_completes() {
        let all = Held::from([
            TemporaryObjects,
            SessionSettings,
            UserVariables,
            PreparedStatements,
            HeldCursors,
            SessionLocks,
            Listeners,
        ]);
        for (sql, cleared) in [
            ("DISCARD TEMP", TemporaryObjects),
            ("DEALLOCATE ALL", PreparedStatements),
            ("DEALLOCATE PREPARE ALL", PreparedStatements),
            ("UNLISTEN *", Listeners),
        ] {
            let mut left = all.clone();
            left.remove(&cleared);
            assert_eq!(
                session_state_after(sql, SqlGrammar::PostgreSql, &all, true),
                left,
                "{sql}"
            );
        }
        assert!(session_state_after("DISCARD ALL", SqlGrammar::PostgreSql, &all, true).is_empty());
        for sql in ["RESET ALL", "DEALLOCATE p", "UNLISTEN orders_changed", "DISCARD PLANS"] {
            assert_eq!(
                session_state_after(sql, SqlGrammar::PostgreSql, &all, true),
                all,
                "{sql}"
            );
        }
        for sql in ["DISCARD ALL", "DISCARD TEMP", "DEALLOCATE ALL", "UNLISTEN *"] {
            assert_eq!(
                session_state_after(sql, SqlGrammar::PostgreSql, &all, false),
                all,
                "{sql} did not complete"
            );
        }
    }

    #[test]
    fn mysql_statements_leave_their_state() {
        check(
            SqlGrammar::MySql,
            &[
                ("SET sql_mode = ''", &[SessionSettings]),
                ("SET NAMES utf8mb4", &[SessionSettings]),
                ("SET @@session.sql_mode = ''", &[SessionSettings]),
                (
                    "SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED",
                    &[SessionSettings],
                ),
                ("SET TRANSACTION ISOLATION LEVEL READ COMMITTED", &[]),
                ("SET GLOBAL max_connections = 100, wait_timeout = 5", &[]),
                (
                    "SET GLOBAL max_connections = 100, SESSION wait_timeout = 5",
                    &[SessionSettings],
                ),
                ("SET @@global.max_connections = 100, sql_mode = ''", &[SessionSettings]),
                ("SET PERSIST sort_buffer_size = 1024", &[]),
                ("SET PASSWORD = 'x'", &[]),
                ("SET DEFAULT ROLE ALL TO 'a'@'%'", &[]),
                ("SET @v = CONCAT('a', 'b')", &[UserVariables]),
                ("SET GLOBAL max_connections = 100, @v = 2", &[UserVariables]),
                ("SELECT @v := 1", &[UserVariables]),
                ("SELECT 1 INTO @v", &[UserVariables]),
                ("SELECT @v = 1, @@sql_mode", &[]),
                ("CREATE TEMPORARY TABLE t (id int)", &[TemporaryObjects]),
                ("PREPARE s FROM 'SELECT 1'", &[PreparedStatements]),
                ("LOCK TABLES t WRITE", &[SessionLocks]),
                ("SELECT GET_LOCK('k', 5)", &[SessionLocks]),
                ("SELECT 1; /*!50100 SET NAMES utf8mb4 */", &[SessionSettings]),
                ("SELECT 1 /* SET NAMES utf8mb4 */", &[]),
                (
                    "CREATE DEFINER=`root`@`localhost` PROCEDURE p() BEGIN SET @v = 1; SELECT GET_LOCK('k', 5) INTO @v; END",
                    &[],
                ),
            ],
        );
    }

    #[test]
    fn sql_server_batches_leave_their_state() {
        check(
            SqlGrammar::MsSql,
            &[
                ("SELECT 1\nCREATE TABLE #t (id int)", &[TemporaryObjects]),
                ("CREATE PROCEDURE [#p] AS SELECT 1", &[TemporaryObjects]),
                ("SELECT * INTO #t FROM orders", &[TemporaryObjects]),
                ("SELECT * INTO archive FROM orders", &[]),
                ("SELECT 1\nSET NOCOUNT ON", &[SessionSettings]),
                ("SET LOCK_TIMEOUT -1; SELECT 1", &[SessionSettings]),
                ("SET TRANSACTION ISOLATION LEVEL READ UNCOMMITTED", &[SessionSettings]),
                ("DECLARE @x int; SET @x = 1", &[]),
                ("UPDATE t SET a = 1, b = 2 WHERE id = 2", &[]),
                ("UPDATE t SET a += 1", &[]),
                (
                    "MERGE t USING s ON t.id = s.id WHEN MATCHED THEN UPDATE SET t.a = s.a;",
                    &[],
                ),
                (
                    "CREATE TABLE c (p int REFERENCES p (id) ON DELETE SET NULL ON UPDATE SET DEFAULT)",
                    &[],
                ),
                ("ALTER DATABASE shop SET RECOVERY SIMPLE", &[]),
                (
                    "CREATE OR ALTER PROCEDURE dbo.p AS BEGIN SET NOCOUNT ON; SELECT * INTO #t FROM orders; END",
                    &[],
                ),
                ("EXECUTE AS USER = 'reader'", &[SessionSettings]),
                ("EXECUTE AS USER = 'reader'; SELECT 1; REVERT", &[]),
                (
                    "EXEC sp_set_session_context @key = N'k', @value = 1",
                    &[SessionSettings],
                ),
                ("EXEC @rc = [dbo].[sp_getapplock] @Resource = 'r'", &[SessionLocks]),
            ],
        );
    }

    #[test]
    fn oracle_sqlite_and_duckdb_statements_leave_their_state() {
        check(
            SqlGrammar::Oracle,
            &[
                ("ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD'", &[SessionSettings]),
                ("ALTER SESSION CLOSE DATABASE LINK l", &[]),
                ("SET ROLE analyst", &[SessionSettings]),
                (
                    "CREATE PRIVATE TEMPORARY TABLE ora$ptt_t (id number) ON COMMIT PRESERVE DEFINITION",
                    &[TemporaryObjects],
                ),
                (
                    "CREATE PRIVATE TEMPORARY TABLE ora$ptt_t (id number) ON COMMIT DROP DEFINITION",
                    &[],
                ),
                (
                    "CREATE GLOBAL TEMPORARY TABLE t (id number) ON COMMIT PRESERVE ROWS",
                    &[],
                ),
            ],
        );
        for grammar in [SqlGrammar::Sqlite, SqlGrammar::DuckDb] {
            check(
                grammar,
                &[
                    ("CREATE TEMP TABLE t (id int)", &[TemporaryObjects]),
                    ("CREATE TABLE temp.t (id int)", &[TemporaryObjects]),
                    ("CREATE TABLE temperature (id int)", &[]),
                ],
            );
        }
        check(
            SqlGrammar::DuckDb,
            &[
                ("SET VARIABLE x = 1", &[UserVariables]),
                ("SET threads = 4", &[SessionSettings]),
                ("SET GLOBAL threads = 4", &[]),
            ],
        );
    }

    #[test]
    fn clickhouse_statements_leave_their_state() {
        check(
            SqlGrammar::ClickHouse,
            &[
                ("CREATE TEMPORARY TABLE t (id Int32)", &[TemporaryObjects]),
                ("CREATE OR REPLACE TEMPORARY TABLE t (id Int32)", &[TemporaryObjects]),
                ("CREATE TEMPORARY TABLE IF NOT EXISTS t (id Int32)", &[TemporaryObjects]),
                ("CREATE TEMPORARY VIEW v AS SELECT 1", &[TemporaryObjects]),
                ("REPLACE TEMPORARY TABLE t (id Int32)", &[TemporaryObjects]),
                // `temp` is a database like any other.
                ("CREATE TABLE temp.t (id Int32) ENGINE = Memory", &[]),
                ("SET max_threads = 4", &[SessionSettings]),
                ("SET param_id = 1", &[SessionSettings]),
                ("SET ROLE reader", &[SessionSettings]),
                ("SET DEFAULT ROLE reader TO alice", &[]),
                ("EXECUTE AS bob", &[SessionSettings]),
                ("EXECUTE AS `bob`;", &[SessionSettings]),
                ("EXECUTE AS 'bob'@'%'", &[SessionSettings]),
                ("EXECUTE AS bob SELECT 1", &[]),
                ("EXECUTE AS bob (SELECT 1)", &[]),
                ("EXECUTE AS bob@'%' SELECT 1", &[]),
                (
                    "CREATE HYPOTHETICAL INDEX i ON t (b) TYPE minmax GRANULARITY 1",
                    &[TemporaryObjects],
                ),
                (
                    "CREATE TABLE t (id Int32) ENGINE = Memory PARALLEL WITH SET max_threads = 4 PARALLEL WITH CREATE TEMPORARY TABLE u (id Int32)",
                    &[TemporaryObjects, SessionSettings],
                ),
                ("DROP TABLE t PARALLEL WITH EXECUTE AS bob", &[SessionSettings]),
                ("DROP TABLE t PARALLEL WITH DROP TABLE u", &[]),
                ("USE analytics", &[]),
                ("ALTER TABLE t UPDATE a = 1 WHERE id = 2", &[]),
                ("SELECT 1 SETTINGS max_threads = 4", &[]),
                ("SELECT 'SET max_threads = 4' // SET a = 1", &[]),
            ],
        );
    }

    #[test]
    fn a_clickhouse_session_holds_its_state_and_its_transaction() {
        for sql in [
            "SET max_threads = 4",
            "EXECUTE AS bob",
            "BEGIN TRANSACTION",
            "start transaction;",
            "DROP TABLE t PARALLEL WITH BEGIN TRANSACTION",
        ] {
            assert!(clickhouse_session_holds(sql), "{sql}");
        }
        for sql in [
            "SELECT 1",
            "USE analytics",
            "COMMIT",
            "SYSTEM START MERGES",
            "SELECT 'x' AS begin, 1 AS transaction",
        ] {
            assert!(!clickhouse_session_holds(sql), "{sql}");
        }
    }

    #[test]
    fn a_use_leaves_nothing_in_any_grammar() {
        for grammar in SqlGrammar::SQL {
            assert_eq!(left_by("USE analytics", grammar), [], "{grammar:?}");
        }
    }
}
