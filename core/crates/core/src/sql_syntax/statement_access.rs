use std::collections::HashMap;

use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::history_recording::string_value;
use crate::sql_syntax::keyword_letters::with_ascii_letters;
use crate::sql_syntax::script::field_selection::field_selections;
use crate::sql_syntax::script::lexer::unquoted_name;
use crate::sql_syntax::script::{ScriptPlan, ScriptToken, ScriptTokenKind};
use crate::sql_syntax::state_changing_functions::{changes_state, duckdb_call, duckdb_destroys, oracle_package_writes};
use crate::unicode_blank::is_blank;

/// What running a piece of SQL can do, from its own words. Ordered, so
/// the strictest of several statements is their maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StatementAccess {
    Read,
    Write,
    /// DROP, TRUNCATE, or a DELETE or UPDATE with no WHERE.
    Destructive,
}

// The words a statement that only reads may open with. Where EXPLAIN or DESCRIBE may run what it explains, that
// statement has to open with one too.
const READ_VERBS: [&str; 8] = [
    "SELECT", "WITH", "VALUES", "TABLE", "SHOW", "EXPLAIN", "DESCRIBE", "DESC",
];

const EXPLAIN_VERBS: [&str; 3] = ["EXPLAIN", "DESCRIBE", "DESC"];

/// T-SQL has no SHOW, EXPLAIN, DESCRIBE, TABLE or VALUES statement: such
/// a word is a name there, `SHOW:` a label in front of any statement, and
/// `SHOW 'x'` opening a batch runs a procedure called SHOW.
const TSQL_READ_VERBS: [&str; 2] = ["SELECT", "WITH"];

// EXPLAIN PLAN writes its plan into PLAN_TABLE, and SHOW and DESCRIBE are SQL*Plus commands.
const ORACLE_READ_VERBS: [&str; 2] = ["SELECT", "WITH"];

/// Words that make a statement a write wherever they stand: a CTE that
/// deletes, `SELECT … INTO`, `FOR UPDATE`. `REPLACE` and `COPY` are left
/// out because they are also function and column names in a read.
const WRITE_WORDS: [&str; 15] = [
    "INSERT", "UPDATE", "DELETE", "MERGE", "UPSERT", "INTO", "CREATE", "ALTER", "DROP", "TRUNCATE", "GRANT", "REVOKE",
    "EXEC", "EXECUTE", "CALL",
];

/// SQL Server needs no `;` between statements, so a batch that opens
/// with SELECT can go on to any of these. They are the T-SQL statements
/// that change data, state or the server, beyond the words above. FETCH
/// is left out: a read's `OFFSET … FETCH NEXT` takes it.
const TSQL_WRITE_WORDS: [&str; 36] = [
    "SET",
    "OPEN",
    "CLOSE",
    "DEALLOCATE",
    "RAISERROR",
    "WAITFOR",
    "REVERT",
    "DECLARE",
    "DUMP",
    "LOAD",
    "DENY",
    "BEGIN",
    "COMMIT",
    "ROLLBACK",
    "SAVE",
    "BACKUP",
    "RESTORE",
    "DBCC",
    "KILL",
    "SHUTDOWN",
    "RECONFIGURE",
    "CHECKPOINT",
    "BULK",
    "UPDATETEXT",
    "WRITETEXT",
    "RECEIVE",
    "SEND",
    "MOVE",
    "SETUSER",
    "ENABLE",
    "DISABLE",
    "ADD",
    "RENAME",
    "OPENQUERY",
    "OPENROWSET",
    "OPENDATASOURCE",
];

/// SQLite pragmas that only report. Any other pragma, and any pragma
/// given a value, can change the database or the connection.
const REPORTING_PRAGMAS: [&str; 16] = [
    "TABLE_INFO",
    "TABLE_XINFO",
    "TABLE_LIST",
    "INDEX_INFO",
    "INDEX_XINFO",
    "INDEX_LIST",
    "FOREIGN_KEY_LIST",
    "FOREIGN_KEY_CHECK",
    "INTEGRITY_CHECK",
    "QUICK_CHECK",
    "FUNCTION_LIST",
    "PRAGMA_LIST",
    "MODULE_LIST",
    "COLLATION_LIST",
    "DATABASE_LIST",
    "COMPILE_OPTIONS",
];

/// Words that begin a statement, so one that follows another statement's
/// words without a clause word between starts a new statement. WITH is
/// left out: SQL Server writes a table hint as `WITH (NOLOCK)`.
const STATEMENT_VERBS: [&str; 10] = [
    "DELETE", "UPDATE", "DROP", "TRUNCATE", "SELECT", "INSERT", "MERGE", "EXEC", "EXECUTE", "ALTER",
];

/// SQL Server also starts a statement at CREATE with no `;` before it,
/// and a CREATE INDEX or CREATE STATISTICS can carry its own WHERE.
const TSQL_STATEMENT_VERBS: [&str; 11] = [
    "DELETE", "UPDATE", "DROP", "TRUNCATE", "SELECT", "INSERT", "MERGE", "EXEC", "EXECUTE", "ALTER", "CREATE",
];

/// Statement verbs that MySQL also has as functions: `TRUNCATE(x, 2)`
/// rounds and `INSERT(s, 1, 2, 'x')` splices, both inside a read.
const ALSO_FUNCTIONS: [&str; 2] = ["TRUNCATE", "INSERT"];

/// What a CREATE or ALTER defines when the rest of it is a body that
/// runs later, not now.
const ROUTINES: [&str; 6] = ["PROCEDURE", "PROC", "FUNCTION", "TRIGGER", "RULE", "EVENT"];

/// Words between CREATE or ALTER and the kind of thing declared.
const DECLARATION_MODIFIERS: [&str; 10] = [
    "OR",
    "REPLACE",
    "ALTER",
    "DEFINER",
    "CONSTRAINT",
    "TEMP",
    "TEMPORARY",
    "AGGREGATE",
    "EDITIONABLE",
    "NONEDITIONABLE",
];

/// Words after which DELETE, UPDATE, DROP or TRUNCATE are part of the
/// statement rather than the start of another: `ON DELETE CASCADE`,
/// `FOR UPDATE`, `ON CONFLICT DO UPDATE`, `GRANT DELETE`, a trigger's
/// `AFTER UPDATE OF`.
const CLAUSE_WORDS: [&str; 16] = [
    "ON", "THEN", "FOR", "OF", "AFTER", "BEFORE", "INSTEAD", "DO", "KEY", "GRANT", "REVOKE", "DENY", "AND", "OR",
    "NOT", // `ON COMMIT DELETE ROWS` of a temporary table.
    "COMMIT",
];

// `AUDIT DELETE ON t`, `CREATE AUDIT POLICY p ACTIONS UPDATE` and `PRIVILEGES DROP ANY TABLE`.
const ORACLE_CLAUSE_WORDS: [&str; 4] = ["AUDIT", "NOAUDIT", "ACTIONS", "PRIVILEGES"];

/// The clause words T-SQL reserves, so none of them can be a name that
/// ends a statement. ON and KEY are reserved but also end one (`SET
/// NOCOUNT ON`, `CLOSE MASTER KEY`), so ON leads in only before a foreign
/// key's referential action, and KEY never does. BEFORE, AFTER, INSTEAD
/// and DO are names there outside a trigger, whose body never runs on
/// creation anyway.
const TSQL_CLAUSE_WORDS: [&str; 9] = ["THEN", "FOR", "OF", "GRANT", "REVOKE", "DENY", "AND", "OR", "NOT"];

/// What a T-SQL DROP statement drops and an ALTER's DROP clause never
/// does, so `DROP TABLE` after an ALTER with no `;` starts a statement.
/// ALTER LOGIN's `DROP CREDENTIAL` clause reads as one too, the stricter
/// way.
const TSQL_DROPPED_OBJECTS: [&str; 48] = [
    "TABLE",
    "VIEW",
    "PROCEDURE",
    "PROC",
    "FUNCTION",
    "TRIGGER",
    "INDEX",
    "SCHEMA",
    "DATABASE",
    "TYPE",
    "SEQUENCE",
    "SYNONYM",
    "USER",
    "LOGIN",
    "ROLE",
    "ASSEMBLY",
    "AGGREGATE",
    "DEFAULT",
    "RULE",
    "STATISTICS",
    "EXTERNAL",
    "FULLTEXT",
    "XML",
    "SECURITY",
    "APPLICATION",
    "ASYMMETRIC",
    "AVAILABILITY",
    "BROKER",
    "CERTIFICATE",
    "CONTRACT",
    "CREDENTIAL",
    "CRYPTOGRAPHIC",
    "ENDPOINT",
    "MASTER",
    "MESSAGE",
    "PARTITION",
    "QUEUE",
    "REMOTE",
    "RESOURCE",
    "ROUTE",
    "SEARCH",
    "SENSITIVITY",
    "SERVER",
    "SERVICE",
    "SIGNATURE",
    "COUNTERSIGNATURE",
    "SYMMETRIC",
    "WORKLOAD",
];

/// The strictest access among the statements of `sql`.
///
/// A statement reads only when its words show it does, so anything
/// unrecognized counts as a write. The text is read every way a server
/// may read it and the strictest answer stands: where a string ends can
/// hang on a session setting the app cannot see, such as
/// `NO_BACKSLASH_ESCAPES`, and which MySQL executable comments run hangs
/// on the server's version. Each piece a `DELIMITER` line cuts it into is
/// read on its own too, since a client sends them apart.
pub fn statement_access(sql: &str, grammar: SqlGrammar) -> StatementAccess {
    let written = access_as_written(sql, grammar);
    match with_ascii_letters(sql, grammar) {
        Some(read) => written.max(access_as_written(&read, grammar)),
        None => written,
    }
}

fn access_as_written(sql: &str, grammar: SqlGrammar) -> StatementAccess {
    match grammar {
        SqlGrammar::Redis => return crate::sql_syntax::redis::script_access(sql),
        SqlGrammar::Mongo => return crate::sql_syntax::mongo::script_access(sql),
        SqlGrammar::Surreal => return crate::sql_syntax::surreal::script_access(sql),
        SqlGrammar::Cypher => return crate::sql_syntax::cypher::script_access(sql),
        SqlGrammar::Etcd => return crate::sql_syntax::etcd::script_access(sql),
        SqlGrammar::Elasticsearch => return crate::sql_syntax::elasticsearch::script_access(sql),
        SqlGrammar::Influx => return crate::sql_syntax::influx::script_access(sql),
        SqlGrammar::Typesense => return crate::sql_syntax::typesense::script_access(sql),
        _ => {}
    }
    let written = access_as_sent(sql, grammar, CLIENT_SPLITS);
    // PostgreSQL and SQLite read these characters as part of a name, or refuse them.
    let letters = matches!(grammar.lexes_like(), SqlGrammar::PostgreSql | SqlGrammar::Sqlite);
    if written == StatementAccess::Destructive || letters || !sql.contains(may_be_space) {
        return written;
    }
    written.max(access_as_sent(&sql.replace(may_be_space, " "), grammar, CLIENT_SPLITS))
}

// SQL Server ends a word at a control character, a non-ASCII space or a zero-width character, so
// `NEXT\u{1}VALUE FOR` takes a number from a sequence; the lexer reads them as punctuation or letters.
pub(super) fn may_be_space(character: char) -> bool {
    !character.is_ascii_whitespace()
        && (character.is_whitespace()
            || character.is_control()
            || matches!(character, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}'))
}

/// How many times a script can be split by `DELIMITER` lines on its way:
/// once by the editor, once more by the driver.
pub(crate) const CLIENT_SPLITS: u8 = 2;

fn access_as_sent(sql: &str, grammar: SqlGrammar, splits: u8) -> StatementAccess {
    let whole = access_every_way(sql, grammar);
    if whole == StatementAccess::Destructive || splits == 0 {
        return whole;
    }
    ScriptPlan::client_pieces(sql, grammar)
        .into_iter()
        .map(|piece| access_as_sent(piece, grammar, splits - 1))
        .fold(whole, StatementAccess::max)
}

fn access_every_way(sql: &str, grammar: SqlGrammar) -> StatementAccess {
    let Some(plans) = ScriptPlan::server_readings(sql, grammar) else {
        return StatementAccess::Destructive;
    };
    let mut strictest = None;
    for plan in plans {
        let access = access_in(sql, grammar, &plan);
        if access == StatementAccess::Destructive {
            return access;
        }
        strictest = strictest.max(Some(access));
    }
    strictest.unwrap_or(StatementAccess::Write)
}

fn access_in(sql: &str, grammar: SqlGrammar, plan: &ScriptPlan) -> StatementAccess {
    let unreadable = match plan.diagnostics().is_empty() {
        true => StatementAccess::Read,
        false => StatementAccess::Write,
    };
    plan.statements()
        .iter()
        .map(|statement| {
            let tokens: Vec<ScriptToken> = plan.tokens(statement.range.clone()).collect();
            access_of(sql, grammar, &tokens)
        })
        .fold(unreadable, StatementAccess::max)
}

/// A server may take a Unicode blank inside a word for a space or for
/// part of the name, so both readings count and the stricter stands.
fn access_of(sql: &str, grammar: SqlGrammar, tokens: &[ScriptToken]) -> StatementAccess {
    let code = code_of(sql, tokens);
    let whole = access_of_code(&code, grammar);
    let blanks_inside = code
        .iter()
        .any(|token| token.kind == Kind::Word && token.text.contains(is_blank));
    match blanks_inside {
        true => whole.max(access_of_code(&split_at_blanks(&code), grammar)),
        false => whole,
    }
}

fn access_of_code(code: &[Code<'_>], grammar: SqlGrammar) -> StatementAccess {
    let code = explained_pragma(code, grammar);
    if code.iter().all(|token| token.kind == Kind::End) || plans_only(code, grammar) {
        return StatementAccess::Read;
    }
    if destructive(code, grammar) {
        return StatementAccess::Destructive;
    }
    // A SQL Server batch is one statement here, so each part between
    // `;` has to read on its own.
    let reads = code
        .split(|token| token.kind == Kind::End)
        .filter(|part| !part.is_empty())
        .all(|part| {
            opens_as_read(part, grammar) && opens_as_read(explained(part, grammar), grammar) && !writes(part, grammar)
        });
    match reads {
        true => StatementAccess::Read,
        false => StatementAccess::Write,
    }
}

/// EXPLAIN, and MySQL's DESCRIBE of a statement, without ANALYZE shows
/// a plan and runs nothing. SQL Server has no EXPLAIN, and its batch
/// could hold a statement after one. A quoted option name may be
/// PostgreSQL's `("analyze")`, and SQLite applies a PRAGMA while it
/// compiles the EXPLAIN.
fn plans_only(code: &[Code<'_>], grammar: SqlGrammar) -> bool {
    !matches!(grammar.lexes_like(), SqlGrammar::MsSql | SqlGrammar::Oracle)
        && code.first().is_some_and(|first| first.is_word(&EXPLAIN_VERBS))
        && !code.iter().any(|token| token.is_word(&["ANALYZE", "ANALYSE"]))
        && !quotes_an_option(code, grammar)
        && code.iter().rev().skip(1).all(|token| token.kind != Kind::End)
}

/// PostgreSQL takes a quoted name for an option too, so
/// `EXPLAIN ("analyze")` runs the statement, and `U&"\0061nalyze"`
/// spells the same name. No option needs quotes, so a list that has them
/// may run what it explains. A parenthesis that opens on a query is that
/// query, not a list.
fn quotes_an_option(code: &[Code<'_>], grammar: SqlGrammar) -> bool {
    code.get(1).is_some_and(|second| second.kind == Kind::Open)
        && !code.get(2..).is_some_and(|rest| opens_as_read(rest, grammar))
        && code
            .iter()
            .skip(2)
            .take_while(|token| token.kind != Kind::Close || token.depth > 0)
            .any(|token| token.kind == Kind::Quoted)
}

// What an EXPLAIN that was not cleared as planning only may run: the tokens past its verb, ANALYZE, VERBOSE, MySQL's
// `FORMAT = TREE` and one option list, and past those again when it explains an EXPLAIN. DuckDB runs
// `EXPLAIN ANALYZE SET threads = 1`, and no word of it writes. A parenthesis that opens on a query is the query, and a
// list that never closes stays without its parenthesis, so it opens as no read.
fn explained<'code, 'sql>(part: &'code [Code<'sql>], grammar: SqlGrammar) -> &'code [Code<'sql>] {
    let mut rest = part;
    while let [explain, after @ ..] = rest
        && explain.is_word(&EXPLAIN_VERBS)
    {
        rest = after;
        for option in [&["ANALYZE", "ANALYSE"][..], &["VERBOSE"]] {
            if let [word, after @ ..] = rest
                && word.is_word(option)
            {
                rest = after;
            }
        }
        if let [format, equals, value, after @ ..] = rest
            && format.is_word(&["FORMAT"])
            && equals.kind == Kind::Equals
            && matches!(value.kind, Kind::Word | Kind::Quoted | Kind::Literal)
        {
            rest = after;
        }
        if let [open, list @ ..] = rest
            && open.kind == Kind::Open
            && !opens_as_read(list, grammar)
        {
            let close = list
                .iter()
                .position(|token| token.kind == Kind::Close && token.depth == open.depth);
            rest = close.map_or(list, |close| &list[close + 1..]);
        }
    }
    rest
}

/// SQLite applies a pragma such as `foreign_keys = OFF` while it compiles
/// the statement, and EXPLAIN compiles what it explains, so an explained
/// pragma is read as the pragma itself.
fn explained_pragma<'code, 'sql>(code: &'code [Code<'sql>], grammar: SqlGrammar) -> &'code [Code<'sql>] {
    if grammar != SqlGrammar::Sqlite {
        return code;
    }
    let explained = match code {
        [explain, query, plan, rest @ ..]
            if explain.is_word(&["EXPLAIN"]) && query.is_word(&["QUERY"]) && plan.is_word(&["PLAN"]) =>
        {
            rest
        }
        [explain, rest @ ..] if explain.is_word(&["EXPLAIN"]) => rest,
        _ => return code,
    };
    match explained.first().is_some_and(|first| first.is_word(&["PRAGMA"])) {
        true => explained,
        false => code,
    }
}

/// Whether a word in `part` writes wherever it stands. Every SHOW only
/// reports, `SHOW CREATE TABLE` included.
fn writes(part: &[Code<'_>], grammar: SqlGrammar) -> bool {
    if grammar.lexes_like() != SqlGrammar::MsSql && part.first().is_some_and(|first| first.is_word(&["SHOW"])) {
        return false;
    }
    let follows = |index: usize, set: &[&str]| index > 0 && part[index - 1].is_word(set);
    let selected = field_selections(part, grammar);
    let mutates = |index: usize| calls_mutator(part, index, grammar, &selected);
    part.iter().enumerate().any(|(index, token)| match token.kind {
        Kind::Word => {
            !is_call(part, index)
                && (is(token.text, &WRITE_WORDS)
                    || (grammar.lexes_like() == SqlGrammar::MsSql && is(token.text, &TSQL_WRITE_WORDS))
                    // `OPTION (USE HINT ('…'))` is a hint inside a read.
                    || (grammar.lexes_like() == SqlGrammar::MsSql && token.depth == 0 && is(token.text, &["USE"]))
                    || (is(token.text, &["SHARE"]) && follows(index, &["FOR", "KEY", "IN"]))
                    // `NEXT VALUE FOR` takes a number from a sequence.
                    || (is(token.text, &["VALUE"]) && follows(index, &["NEXT"]))
                    || mutates(index)
                    || writes_on_oracle(part, index, grammar)
                    || copies_in_cte_body(part, index, grammar)
                    || names_pragma_optimize(part, index, grammar))
        }
        Kind::Quoted => {
            mutates(index) || writes_on_oracle(part, index, grammar) || names_pragma_optimize(part, index, grammar)
        }
        Kind::Literal => names_pragma_optimize(part, index, grammar),
        _ => false,
    })
}

// A packaged function runs without parentheses too, and one declared in a WITH clause can write in a transaction of its
// own.
fn writes_on_oracle(part: &[Code<'_>], index: usize, grammar: SqlGrammar) -> bool {
    if grammar != SqlGrammar::Oracle {
        return false;
    }
    let dot = |at: Option<usize>| at.and_then(|at| part.get(at)).is_some_and(is_oracle_dot);
    let takes_from_sequence = is(part[index].text, &["NEXTVAL"]) && dot(index.checked_sub(1));
    let calls_package = dot(Some(index + 1))
        && part
            .get(index + 2)
            .is_some_and(|member| oracle_package_writes(part[index].text, member.text));
    takes_from_sequence || calls_package || declares_routine_in_with(part, index)
}

pub(super) fn is_oracle_dot(token: &Code<'_>) -> bool {
    token.kind == Kind::Other && matches!(token.text, "." | "\u{ff0e}")
}

// `WITH FUNCTION f ...`, where `WITH function AS (...)` and `WITH function (a) AS (...)` name a query.
fn declares_routine_in_with(part: &[Code<'_>], index: usize) -> bool {
    part[index].is_word(&["WITH"])
        && part
            .get(index + 1)
            .is_some_and(|routine| routine.is_word(&["FUNCTION", "PROCEDURE"]))
        && part
            .get(index + 2)
            .is_some_and(|name| matches!(name.kind, Kind::Word | Kind::Quoted) && !name.is_word(&["AS"]))
}

/// SQLite runs ANALYZE wherever `pragma_optimize` names a table, called
/// or not, and takes a quoted name or a string for a table name there.
/// Where an expression stands it is a value, a column or an alias.
fn names_pragma_optimize(part: &[Code<'_>], index: usize, grammar: SqlGrammar) -> bool {
    let text = part[index].text;
    let name = match part[index].kind {
        Kind::Literal => text.get(1..text.len().saturating_sub(1)).unwrap_or_default(),
        _ => text,
    };
    grammar == SqlGrammar::Sqlite && name.eq_ignore_ascii_case("pragma_optimize") && !in_expression(part, index)
}

/// Words after which SQLite reads an expression or an alias, never a
/// table. FROM, JOIN, IN and a schema's `.` lead to a table instead.
const EXPRESSION_LEADS: [&str; 26] = [
    "SELECT",
    "DISTINCT",
    "ALL",
    "WHERE",
    "AND",
    "OR",
    "NOT",
    "ON",
    "HAVING",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "LIKE",
    "GLOB",
    "REGEXP",
    "MATCH",
    "IS",
    "BETWEEN",
    "ESCAPE",
    "BY",
    "AS",
    "RETURNING",
    "SET",
    "LIMIT",
    "OFFSET",
];

/// Whether `part[index]` stands where an expression does: after an
/// operator, a word in `EXPRESSION_LEADS`, or the `(` of a call or of a
/// list. A `,` or a `(` that may belong to a FROM list counts as a table.
fn in_expression(part: &[Code<'_>], index: usize) -> bool {
    let Some(before) = index.checked_sub(1).and_then(|at| part.get(at)) else {
        return false;
    };
    match before.kind {
        Kind::Equals => true,
        Kind::Other => before.text != ".",
        Kind::Word => is(before.text, &EXPRESSION_LEADS),
        Kind::Open => index
            .checked_sub(2)
            .and_then(|at| part.get(at))
            .is_some_and(|opener| match opener.kind {
                Kind::Word => !opener.is_word(&["FROM", "JOIN"]),
                Kind::Comma | Kind::Open => false,
                _ => true,
            }),
        _ => false,
    }
}

/// A call of a built-in that changes state, its name quoted or not.
/// PostgreSQL decodes the escapes in `U&"set\0076al"` before it looks the
/// name up, under an escape character `UESCAPE` may change, so a name
/// spelled that way is compared with nothing and may be any of them.
fn calls_mutator(part: &[Code<'_>], index: usize, grammar: SqlGrammar, selected: &[bool]) -> bool {
    let arguments = match decodes_unicode_names(grammar) && spelled_in_escapes(part, index) {
        true => after_uescape(part, index + 1),
        false
            if (changes_state(part[index].text) || runs_duckdb_call(&part[index], grammar))
                && !declares_columns(part, index) =>
        {
            index + 1
        }
        false => return false,
    };
    // PostgreSQL also calls a function by field selection, `(1234).pg_cancel_backend`, with no parenthesis after it.
    part.get(arguments).is_some_and(|next| next.kind == Kind::Open) || selected.get(index).copied().unwrap_or(false)
}

// DuckDB 2.0 runs a COPY written as a CTE's body, `WITH x AS (COPY t TO 'f') SELECT 1`, measured on 2.0.0, under
// `USING KEY`, `CREATE TABLE ... AS` and `CREATE TYPE ... AS ENUM (...)` too. A body follows
// `AS [NOT] [MATERIALIZED]` and nothing else.
pub(super) fn copies_in_cte_body(part: &[Code<'_>], index: usize, grammar: SqlGrammar) -> bool {
    grammar == SqlGrammar::DuckDb
        && index >= 2
        && part[index].is_word(&["COPY"])
        && part[index - 1].kind == Kind::Open
        && part[index - 2].is_word(&["AS", "MATERIALIZED"])
}

fn runs_duckdb_call(token: &Code<'_>, grammar: SqlGrammar) -> bool {
    grammar == SqlGrammar::DuckDb && duckdb_call(token.text)
}

/// The grammars whose scanner is PostgreSQL's, which reads `U&"…"`.
pub(super) fn decodes_unicode_names(grammar: SqlGrammar) -> bool {
    matches!(grammar.lexes_like(), SqlGrammar::PostgreSql | SqlGrammar::DuckDb)
}

/// A `U&"…"` name, whose prefix the lexer reads as the word `U` and `&`,
/// written with nothing between them, since `u & "f"(1)` is an AND.
pub(super) fn spelled_in_escapes(part: &[Code<'_>], index: usize) -> bool {
    part[index].kind == Kind::Quoted
        && index >= 2
        && part[index - 1].kind == Kind::Other
        && part[index - 1].text == "&"
        && part[index - 2].is_word(&["U"])
        && part[index - 2].text.as_ptr() as usize + 3 == part[index].text.as_ptr() as usize
}

/// The index past a `UESCAPE '!'` at `index`, or `index` where there is
/// none. A string can go on in another on the next line, so it is as
/// many tokens as stand there.
fn after_uescape(part: &[Code<'_>], index: usize) -> usize {
    if !part.get(index).is_some_and(|word| word.is_word(&["UESCAPE"])) {
        return index;
    }
    let strings = part[index + 1..].iter().take_while(|token| token.kind == Kind::Literal);
    index + 1 + strings.count()
}

// A clause word before the alias says the AS is not in a FROM or JOIN list.
const CLAUSES_OUTSIDE_TABLE_LISTS: [&str; 21] = [
    "SELECT",
    "WHERE",
    "GROUP",
    "HAVING",
    "QUALIFY",
    "WINDOW",
    "ORDER",
    "LIMIT",
    "OFFSET",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "RETURNING",
    "SET",
    "VALUES",
    "INTO",
    "TABLE",
    "CREATE",
    "WITH",
    "DEFINE",
    "MEASURES",
];

// `WITH name(a) AS (` declares a CTE's columns and `FROM t AS name(a)` an alias's: a call there is a parse error.
pub(super) fn declares_columns(part: &[Code<'_>], index: usize) -> bool {
    let Some(before) = index.checked_sub(1) else {
        return false;
    };
    if part[before].kind == Kind::Comma {
        return ends_common_table_expression(part, before) && opens_common_table_expression(part, index + 1);
    }
    if leads_common_table_expressions(part, before) {
        return opens_common_table_expression(part, index + 1);
    }
    part[before].is_word(&["AS"]) && aliases_relation(part, before)
}

// `(a, b) AS [[NOT] MATERIALIZED] (`.
fn opens_common_table_expression(part: &[Code<'_>], open: usize) -> bool {
    let Some(close) = matching_close(part, open) else {
        return false;
    };
    let after_as = match part.get(close + 1..).unwrap_or_default() {
        [keyword, rest @ ..] if keyword.is_word(&["AS"]) => rest,
        _ => return false,
    };
    let body = match after_as {
        [not, hint, rest @ ..] if not.is_word(&["NOT"]) && hint.is_word(&["MATERIALIZED"]) => rest,
        [hint, rest @ ..] if hint.is_word(&["MATERIALIZED"]) => rest,
        rest => rest,
    };
    body.first().is_some_and(|token| token.kind == Kind::Open)
}

// Every item back to the WITH is a CTE, so a FROM list's `f() AS (a int), g(` is not one.
fn ends_common_table_expression(part: &[Code<'_>], separator: usize) -> bool {
    let mut separator = separator;
    loop {
        let Some(keyword) = separator
            .checked_sub(1)
            .and_then(|close| matching_open(part, close))
            .and_then(|body| body_keyword(part, body))
        else {
            return false;
        };
        let mut name = keyword.checked_sub(1);
        if let Some(close) = name.filter(|&close| part[close].kind == Kind::Close) {
            name = matching_open(part, close).and_then(|columns| columns.checked_sub(1));
        }
        let Some(name) = name.filter(|&name| part[name].kind == Kind::Word) else {
            return false;
        };
        match name.checked_sub(1) {
            Some(before) if part[before].kind == Kind::Comma => separator = before,
            Some(before) => return leads_common_table_expressions(part, before),
            None => return false,
        }
    }
}

fn leads_common_table_expressions(part: &[Code<'_>], word: usize) -> bool {
    part[word].is_word(&["WITH"])
        || (part[word].is_word(&["RECURSIVE"]) && word.checked_sub(1).is_some_and(|with| part[with].is_word(&["WITH"])))
}

// The AS of `AS [[NOT] MATERIALIZED] (`.
fn body_keyword(part: &[Code<'_>], body: usize) -> Option<usize> {
    let word_at = |back: usize, set: &[&str]| body.checked_sub(back).is_some_and(|at| part[at].is_word(set));
    if word_at(1, &["AS"]) {
        Some(body - 1)
    } else if word_at(1, &["MATERIALIZED"]) && word_at(2, &["AS"]) {
        Some(body - 2)
    } else if word_at(1, &["MATERIALIZED"]) && word_at(2, &["NOT"]) && word_at(3, &["AS"]) {
        Some(body - 3)
    } else {
        None
    }
}

// Only a FROM or JOIN list holds one: ClickHouse's `CREATE TABLE t AS remote(...)` is a call.
fn aliases_relation(part: &[Code<'_>], keyword: usize) -> bool {
    let depth = part[keyword].depth;
    for token in part[..keyword].iter().rev() {
        match token.kind {
            _ if token.depth > depth => {}
            _ if token.depth < depth => return false,
            Kind::Open | Kind::Close | Kind::Comma | Kind::Quoted | Kind::Literal => {}
            Kind::Other if token.text == "." => {}
            Kind::Word if token.is_word(&["FROM", "JOIN"]) => return true,
            Kind::Word if !token.is_word(&CLAUSES_OUTSIDE_TABLE_LISTS) => {}
            _ => return false,
        }
    }
    false
}

fn matching_close(part: &[Code<'_>], open: usize) -> Option<usize> {
    let depth = part.get(open).filter(|token| token.kind == Kind::Open)?.depth;
    part.iter()
        .enumerate()
        .skip(open + 1)
        .find(|(_, token)| token.kind == Kind::Close && token.depth == depth)
        .map(|(close, _)| close)
}

fn matching_open(part: &[Code<'_>], close: usize) -> Option<usize> {
    let depth = part.get(close).filter(|token| token.kind == Kind::Close)?.depth;
    part[..close]
        .iter()
        .rposition(|token| token.kind == Kind::Open && token.depth == depth)
}

/// A verb MySQL also has as a function, called as one.
fn is_call(code: &[Code<'_>], index: usize) -> bool {
    code[index].is_word(&ALSO_FUNCTIONS) && code.get(index + 1).is_some_and(|next| next.kind == Kind::Open)
}

fn opens_as_read(part: &[Code<'_>], grammar: SqlGrammar) -> bool {
    let Some(first) = part.first() else {
        return true;
    };
    match first.kind {
        Kind::Open => true,
        Kind::Word if is(first.text, &["PRAGMA"]) => grammar == SqlGrammar::Sqlite && reporting_pragma(part),
        Kind::Word if grammar.lexes_like() == SqlGrammar::MsSql => is(first.text, &TSQL_READ_VERBS),
        Kind::Word if grammar == SqlGrammar::Oracle => is(first.text, &ORACLE_READ_VERBS),
        // CQL's LIST ROLES, LIST USERS and LIST PERMISSIONS report.
        Kind::Word => is(first.text, &READ_VERBS) || (grammar == SqlGrammar::Cql && is(first.text, &["LIST"])),
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Word,
    Open,
    Close,
    Comma,
    Equals,
    /// A `;` outside parentheses, which ends a statement.
    End,
    /// A quoted name, its text without the quotes.
    Quoted,
    /// A string or a dollar-quoted body.
    Literal,
    Other,
}

/// A significant token and the parenthesis depth it sits at. A close
/// sits at the depth of its open.
#[derive(Debug, Clone, Copy)]
pub(super) struct Code<'a> {
    pub(super) kind: Kind,
    pub(super) text: &'a str,
    pub(super) depth: usize,
}

impl Code<'_> {
    pub(super) fn is_word(&self, set: &[&str]) -> bool {
        self.kind == Kind::Word && is(self.text, set)
    }
}

pub(super) fn code_of<'a>(sql: &'a str, tokens: &[ScriptToken]) -> Vec<Code<'a>> {
    let mut depth = 0usize;
    tokens
        .iter()
        .filter(|token| {
            !token.kind.is_trivia()
                && !matches!(
                    token.kind,
                    ScriptTokenKind::Directive | ScriptTokenKind::ExecutableMarker
                )
        })
        .map(|token| {
            let text = sql.get(token.range.clone()).unwrap_or_default();
            let at = depth;
            let kind = match token.kind {
                ScriptTokenKind::OpenParen => {
                    depth += 1;
                    Kind::Open
                }
                ScriptTokenKind::CloseParen => {
                    depth = depth.saturating_sub(1);
                    Kind::Close
                }
                ScriptTokenKind::Semicolon if depth == 0 => Kind::End,
                ScriptTokenKind::Word => Kind::Word,
                ScriptTokenKind::QuotedIdentifier => Kind::Quoted,
                ScriptTokenKind::StringLiteral | ScriptTokenKind::DollarQuoted => Kind::Literal,
                ScriptTokenKind::Punct if text == "," => Kind::Comma,
                ScriptTokenKind::Punct if text == "=" => Kind::Equals,
                _ => Kind::Other,
            };
            let depth = match kind {
                Kind::Close => depth,
                _ => at,
            };
            let text = match kind {
                Kind::Quoted => unquoted_name(text),
                _ => text,
            };
            Code { kind, text, depth }
        })
        .collect()
}

/// `code` with each word cut where it holds a Unicode blank.
pub(super) fn split_at_blanks<'a>(code: &[Code<'a>]) -> Vec<Code<'a>> {
    code.iter()
        .flat_map(|token| {
            let pieces: Vec<Code<'a>> = match token.kind {
                Kind::Word => token
                    .text
                    .split(is_blank)
                    .filter(|piece| !piece.is_empty())
                    .map(|text| Code { text, ..*token })
                    .collect(),
                _ => vec![*token],
            };
            pieces
        })
        .collect()
}

/// Whether some statement in `code` drops, empties, or changes every row
/// of a table. Once a routine or trigger is being defined, the rest is
/// its body, which does not run now.
fn destructive(code: &[Code<'_>], grammar: SqlGrammar) -> bool {
    let defines = |statement: &[Code<'_>]| defines_routine(statement, grammar);
    if grammar == SqlGrammar::Oracle && !defines(code) && oracle_text_destroys(code) {
        return true;
    }
    for statement in code.split(|token| token.kind == Kind::End) {
        if defines(statement) {
            return false;
        }
        if statement_destroys(statement, grammar) || calls_duckdb_destroyer(statement, grammar) {
            return true;
        }
    }
    false
}

// The text a block hands to EXECUTE IMMEDIATE or DBMS_SQL can reach it through a variable, so every string of such a
// block counts.
const ORACLE_TEXT_RUNNERS: [&str; 6] = [
    "EXECUTE",
    "DBMS_SQL",
    "DBMS_SYS_SQL",
    "DBMS_UTILITY",
    "DBMS_JOB",
    "DBMS_SCHEDULER",
];

pub(super) fn oracle_run_texts(code: &[Code<'_>]) -> Vec<String> {
    let runs_text = code
        .iter()
        .any(|token| matches!(token.kind, Kind::Word | Kind::Quoted) && is(token.text, &ORACLE_TEXT_RUNNERS));
    match runs_text {
        true => concatenated_strings(code),
        false => Vec::new(),
    }
}

fn oracle_text_destroys(code: &[Code<'_>]) -> bool {
    oracle_run_texts(code)
        .iter()
        .any(|text| statement_access(text, SqlGrammar::Oracle) == StatementAccess::Destructive)
}

// Each string with what `||` joins to it, `x` standing for a part that is no string:
// `'DELETE FROM ' || t || ' WHERE id = 1'` reads as `DELETE FROM  x  WHERE id = 1`.
fn concatenated_strings(code: &[Code<'_>]) -> Vec<String> {
    let bars = |tokens: Option<&[Code<'_>]>| {
        tokens.is_some_and(|pair| pair.iter().all(|token| matches!(token.text, "|" | "\u{ff5c}")))
    };
    let mut texts: Vec<String> = Vec::new();
    let mut previous: Option<usize> = None;
    for (index, token) in code.iter().enumerate().filter(|(_, token)| token.kind == Kind::Literal) {
        let value = string_value(token.text, SqlGrammar::Oracle);
        let between = previous.replace(index).map(|before| &code[before + 1..index]);
        let joined = between.filter(|between| {
            bars(between.get(..2))
                && bars(between.len().checked_sub(2).and_then(|last| between.get(last..)))
                && between.iter().all(|token| token.kind != Kind::End)
        });
        match (joined, texts.last_mut()) {
            (Some(between), Some(text)) => {
                if between.len() > 2 {
                    text.push_str(" x ");
                }
                text.push_str(&value);
            }
            _ => texts.push(value),
        }
    }
    texts
}

// Whatever keyword runs it, CALL included. A name spelled in escapes may be one.
fn calls_duckdb_destroyer(statement: &[Code<'_>], grammar: SqlGrammar) -> bool {
    grammar == SqlGrammar::DuckDb
        && (0..statement.len()).any(|index| {
            let arguments = match statement[index].kind {
                Kind::Quoted if spelled_in_escapes(statement, index) => after_uescape(statement, index + 1),
                Kind::Word | Kind::Quoted
                    if duckdb_destroys(statement[index].text) && !declares_columns(statement, index) =>
                {
                    index + 1
                }
                _ => return false,
            };
            statement.get(arguments).is_some_and(|next| next.kind == Kind::Open)
        })
}

/// `CREATE [OR REPLACE | OR ALTER] [DEFINER = …] [CONSTRAINT] TRIGGER`
/// and the like: the first word after the modifiers names what is
/// declared, and a table called `event` is still a table.
fn defines_routine(statement: &[Code<'_>], grammar: SqlGrammar) -> bool {
    let mut words = statement
        .iter()
        .filter(|token| token.kind == Kind::Word && token.depth == 0);
    if !words.next().is_some_and(|first| first.is_word(&["CREATE", "ALTER"])) {
        return false;
    }
    words
        .find(|word| !word.is_word(&DECLARATION_MODIFIERS))
        .is_some_and(|kind| {
            kind.is_word(&ROUTINES) || (grammar == SqlGrammar::Oracle && kind.is_word(&["PACKAGE", "TYPE"]))
        })
}

/// A new statement starts at a statement verb unless a clause word or a
/// list comma leads into it, which finds the second statement of a SQL
/// Server batch written without `;`; one in parentheses is a
/// data-modifying CTE.
fn statement_destroys(code: &[Code<'_>], grammar: SqlGrammar) -> bool {
    let starts = statement_starts(code, grammar);
    // Each start's segment runs to the next start at its depth, found in
    // one pass from the end.
    let mut next_at_depth: HashMap<usize, usize> = HashMap::new();
    let mut ends = vec![code.len(); starts.len()];
    for (nth, &start) in starts.iter().enumerate().rev() {
        let depth = code[start].depth;
        if let Some(&next) = next_at_depth.get(&depth) {
            ends[nth] = next;
        }
        next_at_depth.insert(depth, start);
    }
    starts
        .iter()
        .zip(ends)
        .any(|(&start, end)| segment_destroys(&code[start..end], grammar))
}

fn statement_starts(code: &[Code<'_>], grammar: SqlGrammar) -> Vec<usize> {
    let verbs: &[&str] = match grammar.lexes_like() {
        SqlGrammar::MsSql => &TSQL_STATEMENT_VERBS,
        _ => &STATEMENT_VERBS,
    };
    let mut starts = Vec::new();
    let mut lead: Option<&str> = None;
    for (index, token) in code.iter().enumerate() {
        let opens = match index.checked_sub(1).map(|before| &code[before]) {
            _ if is_call(code, index) => false,
            None => token.kind == Kind::Word,
            Some(before) if token.is_word(&["DELETE", "UPDATE"]) && before.kind == Kind::Open => true,
            // A T-SQL DELETE or UPDATE never holds a SELECT outside
            // parentheses, so one there ends it, a cursor's after FOR too.
            Some(_) if grammar.lexes_like() == SqlGrammar::MsSql && token.depth == 0 && token.is_word(&["SELECT"]) => {
                true
            }
            Some(before) if token.depth == 0 && token.is_word(verbs) => {
                let led_in = leads_in(before, &code[index..], grammar, lead) || before.kind == Kind::Comma;
                let alters = lead.is_some_and(|lead| is(lead, &["ALTER"]))
                    && token.is_word(&["DROP", "ALTER"])
                    && !(grammar.lexes_like() == SqlGrammar::MsSql && drops_an_object(&code[index..]));
                !led_in && !alters
            }
            Some(_) => false,
        };
        if opens {
            starts.push(index);
            if token.depth == 0 {
                lead = Some(token.text);
            }
        }
    }
    starts
}

/// Whether `before` keeps the verb at `code[0]` inside its statement.
fn leads_in(before: &Code<'_>, code: &[Code<'_>], grammar: SqlGrammar, lead: Option<&str>) -> bool {
    if grammar == SqlGrammar::Oracle && before.is_word(&["THEN"]) {
        // `IF x THEN DELETE FROM t` starts a statement, a MERGE's `WHEN MATCHED THEN UPDATE` goes on with it.
        return lead.is_some_and(|lead| is(lead, &["MERGE"]));
    }
    // `ids.DELETE` empties a collection.
    if grammar == SqlGrammar::Oracle && (before.is_word(&ORACLE_CLAUSE_WORDS) || is_oracle_dot(before)) {
        return true;
    }
    if grammar.lexes_like() != SqlGrammar::MsSql {
        return before.is_word(&CLAUSE_WORDS);
    }
    if !before.is_word(&["ON"]) {
        return before.is_word(&TSQL_CLAUSE_WORDS);
    }
    let word = |at: usize, set: &[&str]| code.get(at).is_some_and(|token| token.is_word(set));
    word(0, &["DELETE", "UPDATE"])
        && (word(1, &["CASCADE"])
            || (word(1, &["SET"]) && word(2, &["NULL", "DEFAULT"]))
            || (word(1, &["NO"]) && word(2, &["ACTION"])))
}

/// A DROP at `code[0]` that names a kind of object only a DROP statement
/// takes. An ALTER drops an event or a column as a clause, so those two
/// count only as the statements' own `EVENT SESSION`, `EVENT
/// NOTIFICATION` and `COLUMN MASTER KEY` or `COLUMN ENCRYPTION KEY`.
fn drops_an_object(code: &[Code<'_>]) -> bool {
    let word = |at: usize, set: &[&str]| code.get(at).is_some_and(|token| token.is_word(set));
    word(0, &["DROP"])
        && (word(1, &TSQL_DROPPED_OBJECTS)
            || (word(1, &["EVENT"]) && word(2, &["SESSION", "NOTIFICATION"]))
            || (word(1, &["COLUMN"]) && word(2, &["MASTER", "ENCRYPTION"]) && word(3, &["KEY"])))
}

/// The statement that starts at `code[0]` and runs to the end of `code`
/// or the parenthesis that closes it.
fn segment_destroys(code: &[Code<'_>], grammar: SqlGrammar) -> bool {
    let Some(lead) = code.first() else {
        return false;
    };
    if lead.is_word(&["DROP", "TRUNCATE"]) || (grammar == SqlGrammar::Oracle && lead.is_word(&["PURGE"])) {
        return true;
    }
    if !lead.is_word(&["DELETE", "UPDATE"]) {
        return false;
    }
    // T-SQL's UPDATE STATISTICS refreshes the optimizer's numbers.
    if grammar.lexes_like() == SqlGrammar::MsSql && code.get(1).is_some_and(|next| next.is_word(&["STATISTICS"])) {
        return false;
    }
    let depth = lead.depth;
    !code
        .iter()
        .skip(1)
        .take_while(|token| !(token.kind == Kind::Close && token.depth < depth))
        .any(|token| token.depth == depth && token.is_word(&["WHERE"]))
}

/// `PRAGMA [schema.]name[(argument)]` for a pragma that only reports.
fn reporting_pragma(code: &[Code<'_>]) -> bool {
    let name = code
        .iter()
        .skip(1)
        .take_while(|token| token.kind != Kind::Open)
        .filter(|token| token.kind == Kind::Word)
        .last();
    let assigns = code.iter().any(|token| token.kind == Kind::Equals);
    !assigns && name.is_some_and(|name| sqlite_pragma_reports(name.text))
}

/// Whether the SQLite pragma `name` only reports, whatever argument it
/// is given. Any other pragma can change the database or the connection.
pub fn sqlite_pragma_reports(name: &str) -> bool {
    is(name, &REPORTING_PRAGMAS)
}

pub(super) fn is(word: &str, set: &[&str]) -> bool {
    set.iter().any(|known| word.eq_ignore_ascii_case(known))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(sql: &str, grammar: SqlGrammar) -> StatementAccess {
        statement_access(sql, grammar)
    }

    #[test]
    fn reads_are_reads_in_every_grammar() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "SELECT * FROM orders",
                "select id from orders where note = 'DELETE FROM orders'",
                "-- DROP TABLE orders\nSELECT 1",
                "/* UPDATE orders */ SELECT 1",
                "(SELECT 1) UNION (SELECT 2)",
                "WITH recent AS (SELECT * FROM orders) SELECT * FROM recent",
                "SELECT replace(name, 'a', 'b') FROM orders",
                "",
                "-- only a note",
            ] {
                assert_eq!(access(sql, grammar), StatementAccess::Read, "{grammar:?}: {sql}");
            }
        }
        for grammar in SqlGrammar::SQL
            .into_iter()
            .filter(|grammar| !matches!(grammar.lexes_like(), SqlGrammar::MsSql | SqlGrammar::Oracle))
        {
            assert_eq!(
                access("EXPLAIN SELECT * FROM orders", grammar),
                StatementAccess::Read,
                "{grammar:?}"
            );
        }
    }

    #[test]
    fn oracle_reads() {
        for sql in [
            "SELECT a, SYSDATE FROM t WHERE ROWNUM < 5",
            "SELECT q'[DELETE FROM t; it's]' FROM dual",
            "WITH function AS (SELECT 1 a FROM dual) SELECT a FROM function",
            "WITH procedure (a) AS (SELECT 1 FROM dual) SELECT a FROM procedure",
            "SELECT DBMS_METADATA.GET_DDL('TABLE', 'T') FROM dual",
            "SELECT * FROM TABLE(DBMS_XPLAN.DISPLAY)",
            "SELECT DBMS_LOB.SUBSTR(c, 10), DBMS_RANDOM.VALUE, DBMS_STATS.GET_PREFS('STALE_PERCENT') FROM t",
            "SELECT nextval FROM t",
            "SELECT 1 FROM dual\n/\n",
        ] {
            assert_eq!(access(sql, SqlGrammar::Oracle), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn oracle_writes() {
        for sql in [
            "SELECT * FROM t FOR UPDATE",
            "SELECT a INTO b FROM t",
            "SELECT ids.NEXTVAL FROM dual",
            "SELECT \"S\" . \"NEXTVAL\" FROM dual",
            "SELECT s\u{ff0e}nextval FROM dual",
            "SELECT DBMS_LOCK.REQUEST(1) FROM dual",
            "SELECT sys.\"DBMS_TRANSACTION\".LOCAL_TRANSACTION_ID FROM dual",
            "SELECT DBMS_STATS.CREATE_EXTENDED_STATS(NULL, 'T', '(a, b)') FROM dual",
            "SELECT DBMS_XMLGEN.GETXML('SELECT wipe FROM dual') FROM dual",
            "SELECT UTL_HTTP.REQUEST('http://h') FROM dual",
            "WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual",
            "WITH PROCEDURE p IS BEGIN NULL; END; FUNCTION f RETURN NUMBER IS BEGIN p; RETURN 1; END; SELECT f FROM dual",
            "EXPLAIN PLAN FOR SELECT * FROM t",
            "EXPLAIN PLAN FOR DELETE FROM t",
            "SHOW PARAMETERS",
            "DESCRIBE t",
            "VALUES (1)",
            "BEGIN NULL; END;",
            "DECLARE a NUMBER; BEGIN a := 1; END;",
            "<<l>> BEGIN NULL; END;",
            "CALL p()",
            "MERGE INTO t USING s ON (t.a = s.a) WHEN MATCHED THEN UPDATE SET b = 1",
            "LOCK TABLE t IN EXCLUSIVE MODE",
            "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY'",
            "SET ROLE ALL",
            "SET TRANSACTION READ ONLY",
            "FLASHBACK TABLE t TO BEFORE DROP",
            "RENAME a TO b",
            "COMMENT ON TABLE t IS 'x'",
            "GRANT DELETE, UPDATE ON t TO u",
            "REVOKE DELETE ON t FROM u",
            "AUDIT DELETE ON t",
            "CREATE AUDIT POLICY p PRIVILEGES DROP ANY TABLE ACTIONS UPDATE ON t",
            "ANALYZE TABLE t COMPUTE STATISTICS",
            "ADMINISTER KEY MANAGEMENT SET KEYSTORE CLOSE",
            "COMMIT",
            "ROLLBACK",
            "SAVEPOINT s",
            "FROBNICATE t",
            "DELETE FROM t WHERE a = 1",
            "UPDATE t SET a = 1 WHERE b = 2",
            "CREATE OR REPLACE EDITIONABLE PROCEDURE p IS BEGIN DELETE FROM t; END;",
            "CREATE PACKAGE BODY p AS PROCEDURE q IS BEGIN DELETE FROM t; EXECUTE IMMEDIATE 'DROP TABLE t'; END; END;",
            "CREATE TYPE BODY o AS MEMBER PROCEDURE q IS BEGIN DELETE FROM t; END; END;",
            "BEGIN ids.DELETE; ids.DELETE(1); END;",
            "BEGIN IF a = 1 THEN DELETE FROM t WHERE b = 1; END IF; END;",
            "BEGIN EXECUTE IMMEDIATE 'DELETE FROM ' || t || ' WHERE id = :1' USING 1; END;",
            "BEGIN DBMS_OUTPUT.PUT_LINE('DROP TABLE t'); END;",
        ] {
            assert_eq!(access(sql, SqlGrammar::Oracle), StatementAccess::Write, "{sql}");
        }
    }

    #[test]
    fn oracle_destroys() {
        for sql in [
            "DROP TABLE t PURGE",
            "TRUNCATE TABLE t",
            "PURGE RECYCLEBIN",
            "DELETE FROM t",
            "DELETE t",
            "UPDATE t SET a = 1",
            "BEGIN DELETE FROM t; END;",
            "BEGIN IF a = 1 THEN DELETE FROM t; END IF; END;",
            "BEGIN IF a THEN MERGE INTO t USING s ON (b) WHEN MATCHED THEN UPDATE SET b = 1; DELETE t; END IF; END;",
            "WITH FUNCTION f RETURN NUMBER IS BEGIN DELETE FROM t; RETURN 1; END; SELECT f FROM dual",
            "BEGIN EXECUTE IMMEDIATE 'DROP TABLE t'; END;",
            "BEGIN EXECUTE IMMEDIATE q'[TRUNCATE TABLE t]'; END;",
            "BEGIN EXECUTE IMMEDIATE 'DROP ' || 'TABLE t'; END;",
            "BEGIN EXECUTE IMMEDIATE 'DELETE FROM ' || t; END;",
            "DECLARE s VARCHAR2(99) := 'DROP TABLE t'; BEGIN EXECUTE IMMEDIATE s; END;",
            "BEGIN DBMS_UTILITY.EXEC_DDL_STATEMENT('DROP TABLE t'); END;",
            "BEGIN EXECUTE IMMEDIATE 'BEGIN EXECUTE IMMEDIATE ''DROP TABLE t''; END;'; END;",
        ] {
            assert_eq!(access(sql, SqlGrammar::Oracle), StatementAccess::Destructive, "{sql}");
        }
    }

    #[test]
    fn a_temporary_table_emptied_at_commit_destroys_nothing() {
        for grammar in [SqlGrammar::PostgreSql, SqlGrammar::Oracle] {
            let sql = "CREATE GLOBAL TEMPORARY TABLE t (a INTEGER) ON COMMIT DELETE ROWS";
            assert_eq!(access(sql, grammar), StatementAccess::Write, "{grammar:?}");
        }
    }

    #[test]
    fn engine_specific_reads() {
        for (grammar, sql) in [
            (SqlGrammar::PostgreSql, "TABLE orders"),
            (SqlGrammar::PostgreSql, "VALUES (1), (2)"),
            (SqlGrammar::PostgreSql, "SHOW search_path"),
            (SqlGrammar::PostgreSql, "SELECT $$DELETE FROM t$$"),
            (SqlGrammar::MySql, "SHOW TABLES"),
            (SqlGrammar::MySql, "DESCRIBE orders"),
            (SqlGrammar::MySql, "SELECT `update` FROM orders"),
            (SqlGrammar::MySql, "SELECT 1 /*+ MAX_EXECUTION_TIME(1000) */"),
            (SqlGrammar::Sqlite, "PRAGMA table_info(orders)"),
            (SqlGrammar::Sqlite, "PRAGMA main.index_list('orders')"),
            (SqlGrammar::MsSql, "SELECT [delete] FROM orders"),
            (SqlGrammar::MsSql, "SELECT 1\nSELECT 2"),
            (SqlGrammar::MsSql, "SELECT CASE WHEN a = 1 THEN 'x' END FROM t"),
            (
                SqlGrammar::ClickHouse,
                "SELECT * FROM events FORMAT JSONEachRow SETTINGS max_threads = 1",
            ),
            (SqlGrammar::ClickHouse, "DESC events"),
            (SqlGrammar::Cql, "LIST ROLES"),
            (SqlGrammar::Cql, "DESCRIBE KEYSPACES"),
            (SqlGrammar::Cql, "SELECT $$DELETE FROM t$$ AS note FROM t"),
            (
                SqlGrammar::Cql,
                "SELECT * FROM t WHERE a = 1 ALLOW FILTERING // DROP TABLE t",
            ),
        ] {
            assert_eq!(access(sql, grammar), StatementAccess::Read, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn writes_are_writes_in_every_grammar() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "INSERT INTO orders VALUES (1)",
                "UPDATE orders SET total = 0 WHERE id = 1",
                "DELETE FROM orders WHERE id = 1",
                "CREATE TABLE t (id int)",
                "ALTER TABLE orders ADD note text",
                "SELECT * INTO copy FROM orders",
                "WITH gone AS (DELETE FROM orders WHERE id = 1 RETURNING *) SELECT * FROM gone",
                "SELECT * FROM orders FOR UPDATE",
                "EXPLAIN ANALYZE DELETE FROM orders WHERE id = 1",
                "SET search_path = public",
                "BEGIN",
                "COMMIT",
                "GRANT SELECT ON orders TO someone",
                "SELECT 1; INSERT INTO orders VALUES (1)",
                "SELECT 'unterminated",
                "something_new orders",
            ] {
                assert!(access(sql, grammar) >= StatementAccess::Write, "{grammar:?}: {sql}");
            }
        }
    }

    // Read-Only keeps these back on every app before the driver sees them.
    #[test]
    fn statements_that_turn_read_only_off_are_writes() {
        for (grammar, sql) in [
            (SqlGrammar::PostgreSql, "SET TRANSACTION READ WRITE"),
            (SqlGrammar::PostgreSql, "SET LOCAL transaction_read_only = off"),
            (
                SqlGrammar::PostgreSql,
                "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            ),
            (SqlGrammar::PostgreSql, "SET default_transaction_read_only = off"),
            (SqlGrammar::PostgreSql, "BEGIN READ WRITE"),
            (SqlGrammar::PostgreSql, "START TRANSACTION READ WRITE"),
            (
                SqlGrammar::PostgreSql,
                "SELECT set_config('default_transaction_read_only', 'off', false)",
            ),
            (SqlGrammar::MySql, "SET SESSION TRANSACTION READ WRITE"),
            (SqlGrammar::MySql, "SET TRANSACTION READ WRITE"),
            (SqlGrammar::MySql, "SET @@session.transaction_read_only = 0"),
            (SqlGrammar::MySql, "SET tx_read_only = 0"),
            (SqlGrammar::MySql, "START TRANSACTION READ WRITE"),
        ] {
            assert!(access(sql, grammar) >= StatementAccess::Write, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn engine_specific_writes() {
        for (grammar, sql) in [
            (SqlGrammar::PostgreSql, "SELECT * FROM orders FOR SHARE"),
            (SqlGrammar::PostgreSql, "SELECT * FROM orders FOR KEY SHARE"),
            (SqlGrammar::PostgreSql, "COPY orders TO STDOUT"),
            (SqlGrammar::PostgreSql, "DO $$ BEGIN END $$"),
            (SqlGrammar::MySql, "SELECT * FROM orders LOCK IN SHARE MODE"),
            (SqlGrammar::MySql, "REPLACE INTO orders VALUES (1)"),
            (SqlGrammar::MySql, "SELECT 1 /*!50000 , (SELECT 1 FROM t FOR UPDATE) */"),
            (SqlGrammar::MySql, "USE shop"),
            (SqlGrammar::MySql, "SELECT 1;\n/*!50000 SET GLOBAL read_only = 0 */"),
            (SqlGrammar::Sqlite, "PRAGMA journal_mode = WAL"),
            (SqlGrammar::Sqlite, "PRAGMA user_version"),
            (SqlGrammar::Sqlite, "PRAGMA optimize"),
            (SqlGrammar::MsSql, "SELECT 1\nEXEC sp_who"),
            (SqlGrammar::MsSql, "SELECT 1 BACKUP DATABASE shop TO DISK = 'x'"),
            (SqlGrammar::MsSql, "SELECT * FROM OPENQUERY(remote, 'DELETE FROM t')"),
            (SqlGrammar::MsSql, "SELECT 1\nDISABLE TRIGGER ALL ON dbo.orders"),
            (SqlGrammar::MsSql, "SELECT 1\nENABLE TRIGGER ALL ON dbo.orders"),
            (SqlGrammar::ClickHouse, "OPTIMIZE TABLE events FINAL"),
            (SqlGrammar::ClickHouse, "SELECT 1 INTO OUTFILE 'x.csv'"),
            (
                SqlGrammar::Cql,
                "BEGIN BATCH INSERT INTO t (a) VALUES (1); UPDATE t SET b = 2 WHERE a = 1; APPLY BATCH",
            ),
            (SqlGrammar::Cql, "USE shop"),
            (SqlGrammar::Cql, "LIST ROLES; DROP ROLE r"),
        ] {
            assert!(access(sql, grammar) >= StatementAccess::Write, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn a_dash_comment_after_an_empty_exponent_is_read_both_ways() {
        for sql in [
            "SELECT 1E--1 DROP TABLE t",
            "SELECT 1.5e--1; DROP TABLE t",
            "SELECT .5E--1 DELETE FROM t",
            "SELECT a1E+1E--1 DROP TABLE t",
            "SELECT 1E--DROP TABLE t",
            "SELECT 1E--'\nDROP TABLE t --'",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Destructive, "{sql}");
        }
        assert_eq!(
            access("SELECT 1E--1 INTO t2 FROM t", SqlGrammar::MsSql),
            StatementAccess::Write
        );
        for sql in [
            "SELECT 1 --1 DROP TABLE t",
            "SELECT 1--1 DROP TABLE t",
            "SELECT a1E--1 DROP TABLE t",
            "SELECT 0x1E--1 DROP TABLE t",
            "SELECT 1E1--1 DROP TABLE t",
            "SELECT 1E---1 DROP TABLE t",
            "SELECT 1E+1E--1 DROP TABLE t",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Read, "{sql}");
        }
        assert_eq!(
            access("SELECT 1E--1 DROP TABLE t", SqlGrammar::PostgreSql),
            StatementAccess::Read
        );
    }

    #[test]
    fn drops_truncates_and_unbounded_row_changes_are_destructive() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "DROP TABLE orders",
                "drop view if exists recent",
                "TRUNCATE TABLE orders",
                "DELETE FROM orders",
                "UPDATE orders SET total = 0",
                "UPDATE orders SET total = (SELECT max(total) FROM orders WHERE id = 1)",
                "WITH x AS (SELECT 1) DELETE FROM orders",
                "SELECT 1; DROP TABLE orders",
                "/* note */ DELETE FROM orders",
            ] {
                assert_eq!(access(sql, grammar), StatementAccess::Destructive, "{grammar:?}: {sql}");
            }
        }
    }

    #[test]
    fn bounded_row_changes_and_clauses_are_not_destructive() {
        for grammar in SqlGrammar::SQL {
            for sql in [
                "DELETE FROM orders WHERE id = 1",
                "UPDATE orders SET total = 0 WHERE id = 1",
                "ALTER TABLE orders DROP COLUMN note",
                "CREATE TABLE lines (order_id int REFERENCES orders ON DELETE CASCADE)",
                "SELECT * FROM orders FOR UPDATE",
                "GRANT SELECT, UPDATE, DELETE ON orders TO someone",
                "CREATE TRIGGER t AFTER UPDATE OF total ON orders FOR EACH ROW EXECUTE FUNCTION f()",
                "SELECT 'DROP TABLE orders'",
            ] {
                assert_ne!(access(sql, grammar), StatementAccess::Destructive, "{grammar:?}: {sql}");
            }
        }
        // T-SQL has no ON CONFLICT, and DO is a name there.
        for grammar in SqlGrammar::SQL
            .into_iter()
            .filter(|grammar| grammar.lexes_like() != SqlGrammar::MsSql)
        {
            let sql = "INSERT INTO orders VALUES (1) ON CONFLICT (id) DO UPDATE SET total = 0";
            assert_ne!(access(sql, grammar), StatementAccess::Destructive, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn a_sql_server_batch_without_semicolons_is_read_statement_by_statement() {
        for sql in [
            "SELECT 1\nDROP TABLE orders",
            "UPDATE orders SET total = 0 WHERE id = 1\nDELETE FROM lines",
            "INSERT INTO log VALUES (1)\nTRUNCATE TABLE orders",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Destructive, "{sql}");
        }
        assert_eq!(
            access("UPDATE STATISTICS orders", SqlGrammar::MsSql),
            StatementAccess::Write
        );
    }

    #[test]
    fn a_sql_server_batch_is_split_at_its_semicolons_too() {
        for sql in [
            "CREATE TABLE scratch (id int); DROP TABLE orders;",
            "DELETE FROM orders; SELECT * FROM audit WHERE id = 1;",
            "DELETE FROM orders SELECT * FROM audit WHERE id = 1",
            "UPDATE orders WITH (ROWLOCK) SET total = 0",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Destructive, "{sql}");
        }
        assert_eq!(
            access("DELETE FROM orders WITH (ROWLOCK) WHERE id = 1", SqlGrammar::MsSql),
            StatementAccess::Write
        );
        assert_eq!(
            access("SELECT 1; SET NOCOUNT ON", SqlGrammar::MsSql),
            StatementAccess::Write
        );
        assert_eq!(access("SELECT 1; SELECT 2;", SqlGrammar::MsSql), StatementAccess::Read);
    }

    #[test]
    fn verbs_mysql_also_has_as_functions_read_when_called() {
        for sql in [
            "SELECT TRUNCATE(total, 2) FROM orders",
            "SELECT INSERT(name, 1, 2, 'x') FROM orders",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Read, "{sql}");
        }
        assert_eq!(
            access("TRUNCATE TABLE orders", SqlGrammar::MySql),
            StatementAccess::Destructive
        );
    }

    #[test]
    fn a_select_that_calls_a_function_that_changes_state_writes() {
        for (grammar, sql) in [
            (SqlGrammar::PostgreSql, "SELECT setval('orders_id_seq', 1, false)"),
            (SqlGrammar::PostgreSql, "SELECT nextval('orders_id_seq')"),
            (
                SqlGrammar::PostgreSql,
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity",
            ),
            (SqlGrammar::MsSql, "SELECT NEXT VALUE FOR dbo.order_ids"),
            (SqlGrammar::Sqlite, "SELECT load_extension('x')"),
            (SqlGrammar::Sqlite, "SELECT sqlcipher_export('copy')"),
            (SqlGrammar::Sqlite, "PRAGMA rekey = 'new'"),
            (SqlGrammar::Sqlite, "PRAGMA cipher_compatibility = 3"),
        ] {
            assert_eq!(access(sql, grammar), StatementAccess::Write, "{grammar:?}: {sql}");
        }
        assert_eq!(
            access("SELECT currval('orders_id_seq')", SqlGrammar::PostgreSql),
            StatementAccess::Read
        );
    }

    #[test]
    fn a_character_sql_server_takes_for_a_space_is_read_as_one() {
        for blank in [
            '\u{1}', '\u{8}', '\u{1f}', '\u{7f}', '\u{85}', '\u{a0}', '\u{200b}', '\u{feff}', '\u{3000}',
        ] {
            for sql in [
                format!("SELECT NEXT{blank}VALUE FOR dbo.order_ids"),
                format!("SELECT NEXT VALUE{blank}FOR dbo.order_ids"),
                format!("SELECT id{blank}INTO{blank}copies FROM orders"),
            ] {
                assert_eq!(access(&sql, SqlGrammar::MsSql), StatementAccess::Write, "{sql:?}");
            }
            let sql = format!("SELECT 1{blank}DROP{blank}TABLE orders");
            assert_eq!(access(&sql, SqlGrammar::MsSql), StatementAccess::Destructive, "{sql:?}");
            for sql in [
                format!("SELECT id{blank}FROM orders"),
                format!("SELECT 'NEXT{blank}VALUE FOR s', [DROP{blank}TABLE] FROM orders -- a{blank}DROP"),
            ] {
                assert_eq!(access(&sql, SqlGrammar::MsSql), StatementAccess::Read, "{sql:?}");
            }
        }
        assert_eq!(
            access("SELECT caf\u{e9}, \u{540d}\u{524d} FROM orders", SqlGrammar::MsSql),
            StatementAccess::Read
        );
        // A blank inside a word is read both ways on every engine, and the stricter reading stands.
        assert_eq!(
            access("SELECT foo\u{200b}INTO\u{200b}bar FROM orders", SqlGrammar::PostgreSql),
            StatementAccess::Write
        );
    }

    #[test]
    fn an_explain_option_that_is_quoted_runs_the_statement() {
        for sql in [
            r#"EXPLAIN ("analyze") DELETE FROM orders"#,
            r#"EXPLAIN (VERBOSE, "analyze") DELETE FROM orders"#,
            r#"EXPLAIN (U&"an\0061lyze") DELETE FROM orders"#,
        ] {
            assert_ne!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Read, "{sql}");
        }
        assert_eq!(
            access(
                r#"EXPLAIN (FORMAT JSON) SELECT "id" FROM orders"#,
                SqlGrammar::PostgreSql
            ),
            StatementAccess::Read
        );
    }

    #[test]
    fn explain_pragma_reads_only_when_the_pragma_does() {
        for sql in [
            "EXPLAIN PRAGMA query_only=ON",
            "EXPLAIN QUERY PLAN PRAGMA hard_heap_limit = 1",
            "explain pragma foreign_keys = off",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Write, "{sql}");
        }
        assert_eq!(
            access("EXPLAIN PRAGMA table_info(orders)", SqlGrammar::Sqlite),
            StatementAccess::Read
        );
        assert_eq!(
            access("EXPLAIN QUERY PLAN SELECT * FROM orders", SqlGrammar::Sqlite),
            StatementAccess::Read
        );
    }

    #[test]
    fn a_carriage_return_ends_a_line_comment_where_the_engine_says_so() {
        let sql = "SELECT 1 -- x\r; COMMIT; DELETE FROM orders;\nSELECT 2";
        assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Destructive);
        assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Destructive);
    }

    #[test]
    fn explain_without_analyze_only_plans() {
        for (grammar, sql) in [
            (SqlGrammar::PostgreSql, "EXPLAIN DELETE FROM orders"),
            (SqlGrammar::PostgreSql, "EXPLAIN (COSTS false) UPDATE orders SET id = 2"),
            (SqlGrammar::Sqlite, "EXPLAIN QUERY PLAN UPDATE orders SET id = 2"),
            (SqlGrammar::MySql, "EXPLAIN FORMAT=TREE DELETE FROM orders"),
        ] {
            assert_eq!(access(sql, grammar), StatementAccess::Read, "{grammar:?}: {sql}");
        }
        for (grammar, sql) in [
            (SqlGrammar::PostgreSql, "EXPLAIN ANALYZE DELETE FROM orders"),
            (SqlGrammar::PostgreSql, "EXPLAIN (ANALYZE, BUFFERS) DELETE FROM orders"),
            (SqlGrammar::MySql, "EXPLAIN ANALYZE DELETE FROM orders"),
        ] {
            assert_eq!(access(sql, grammar), StatementAccess::Destructive, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn an_explain_that_runs_its_statement_reads_only_when_the_statement_does() {
        for (grammar, sql) in [
            (
                SqlGrammar::DuckDb,
                "EXPLAIN ANALYZE SET log_query_path = '/home/ada/notes.txt'",
            ),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE SET GLOBAL memory_limit = '64MB'"),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE RESET GLOBAL memory_limit"),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE PRAGMA threads = 3"),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYSE CHECKPOINT"),
            (SqlGrammar::DuckDb, "EXPLAIN (ANALYZE) CHECKPOINT"),
            (SqlGrammar::DuckDb, "EXPLAIN (ANALYZE, FORMAT JSON) VACUUM"),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE (FORMAT JSON) SET threads = 3"),
            (SqlGrammar::DuckDb, "EXPLAIN (\"analyze\") SET threads = 3"),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE COMMIT"),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE ANALYZE"),
            (SqlGrammar::DuckDb, "EXPLAIN (ANALYZE SET threads = 3"),
            (
                SqlGrammar::PostgreSql,
                "EXPLAIN ANALYZE REFRESH MATERIALIZED VIEW sales_summary",
            ),
            (
                SqlGrammar::PostgreSql,
                "EXPLAIN (ANALYZE, BUFFERS) REFRESH MATERIALIZED VIEW sales_summary",
            ),
            (
                SqlGrammar::PostgreSql,
                "EXPLAIN ANALYZE VERBOSE DECLARE c CURSOR FOR SELECT 1",
            ),
            (
                SqlGrammar::PostgreSql,
                "EXPLAIN ANALYZE EXPLAIN ANALYZE DECLARE c CURSOR FOR SELECT 1",
            ),
            (SqlGrammar::MySql, "EXPLAIN ANALYZE REPLACE orders SET id = 1"),
            (
                SqlGrammar::MySql,
                "DESCRIBE ANALYZE FORMAT = TREE REPLACE orders SET id = 1",
            ),
            (SqlGrammar::MySql, "DESC ANALYZE REPLACE orders SET id = 1"),
        ] {
            assert_eq!(access(sql, grammar), StatementAccess::Write, "{grammar:?}: {sql}");
        }
        for (grammar, sql) in [
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE SELECT * FROM orders"),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE (FORMAT JSON) SELECT * FROM orders"),
            (
                SqlGrammar::DuckDb,
                "EXPLAIN ANALYZE (FORMAT JSON) (SELECT 1) UNION (SELECT 2)",
            ),
            (SqlGrammar::DuckDb, "EXPLAIN ANALYZE DESCRIBE SELECT 1"),
            (SqlGrammar::DuckDb, "EXPLAIN SET threads = 3"),
            (
                SqlGrammar::PostgreSql,
                "EXPLAIN ANALYZE WITH recent AS (SELECT * FROM orders) SELECT * FROM recent",
            ),
            (SqlGrammar::PostgreSql, "EXPLAIN ANALYSE VERBOSE TABLE orders"),
            (SqlGrammar::PostgreSql, "EXPLAIN (ANALYZE, FORMAT JSON) VALUES (1), (2)"),
            (SqlGrammar::PostgreSql, "EXPLAIN (ANALYZE) (SELECT 1) UNION (SELECT 2)"),
            (SqlGrammar::PostgreSql, "EXPLAIN ANALYZE (SELECT 1) UNION (SELECT 2)"),
            (SqlGrammar::PostgreSql, "EXPLAIN (FORMAT \"json\") SELECT 1"),
            (SqlGrammar::MySql, "EXPLAIN ANALYZE FORMAT = TREE SELECT * FROM orders"),
            (SqlGrammar::MySql, "EXPLAIN ANALYZE FORMAT='JSON' TABLE orders"),
            (SqlGrammar::MySql, "DESC ANALYZE SELECT * FROM orders"),
            (SqlGrammar::ClickHouse, "DESCRIBE TABLE analyze"),
            (SqlGrammar::ClickHouse, "DESC analyze"),
            (SqlGrammar::Sqlite, "EXPLAIN SELECT analyze FROM orders"),
        ] {
            assert_eq!(access(sql, grammar), StatementAccess::Read, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn a_function_called_by_field_selection_writes() {
        for sql in [
            "SELECT (1234).pg_terminate_backend",
            "SELECT ('standby'::name).pg_drop_replication_slot",
            "SELECT p.pg_cancel_backend FROM unnest(ARRAY[1234]) AS p",
        ] {
            assert_ne!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Read, "{sql}");
        }
        for sql in [
            "SELECT j.schedule FROM jobs j",
            "SELECT count(*) FROM public.schedule",
            "SELECT (item).id, (item).name FROM stock",
        ] {
            assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn a_duckdb_copy_in_a_cte_body_writes() {
        for sql in [
            "WITH x AS (COPY (SELECT 1 AS a) TO '/home/ada/.bashrc') SELECT 1",
            "WITH x AS NOT MATERIALIZED (COPY t TO '/tmp/x') SELECT 1",
            "WITH x USING KEY (a) AS (COPY (SELECT 1 AS a) TO '/tmp/x') SELECT 1",
            "EXPLAIN ANALYZE WITH x AS (COPY t TO '/tmp/x') SELECT 1",
        ] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Write, "{sql}");
        }
        for sql in ["WITH copy AS (SELECT 1) SELECT * FROM copy", "SELECT copy FROM t"] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn a_mysql_plugin_or_component_function_that_changes_the_server_writes() {
        for sql in [
            "SELECT keyring_key_remove('billing_card_key')",
            "SELECT service_get_write_locks('orders', 'nightly_batch', 0)",
            "SELECT VERSION_TOKENS_SET('release=blocked')",
            "SELECT audit_log_rotate()",
            "SELECT set_firewall_mode('app@localhost', 'OFF')",
            "SELECT group_replication_set_as_primary('00371d66-3c45-11ea-804b-080027337932')",
            "SELECT read_firewall_whitelist('app@localhost', fw.rule) FROM mysql.firewall_whitelist AS fw",
            "SELECT `get_lock `('l', 0)",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Write, "{sql}");
        }
        for sql in [
            "SELECT keyring_key_length_fetch('billing_card_key')",
            "SELECT version_tokens_show()",
            "SELECT group_replication_get_write_concurrency()",
            "SELECT keyring_key_remove FROM audit_notes",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn a_quoted_name_of_a_built_in_that_changes_state_still_writes() {
        assert_eq!(
            access(
                r#"SELECT pg_catalog."setval"('orders_id_seq', 1, false)"#,
                SqlGrammar::PostgreSql
            ),
            StatementAccess::Write
        );
        assert_eq!(
            access(r#"SELECT "delete" FROM orders"#, SqlGrammar::PostgreSql),
            StatementAccess::Read
        );
    }

    #[test]
    fn a_table_named_like_a_routine_is_a_table() {
        assert_eq!(
            access(
                "CREATE TABLE dbo.event (id int); DELETE FROM orders;",
                SqlGrammar::MsSql
            ),
            StatementAccess::Destructive
        );
        assert_eq!(
            access(
                "CREATE OR REPLACE FUNCTION purge() RETURNS void AS $$ DELETE FROM orders $$ LANGUAGE sql",
                SqlGrammar::PostgreSql
            ),
            StatementAccess::Write
        );
        assert_eq!(
            access(
                "CREATE OR ALTER PROCEDURE purge AS DELETE FROM orders",
                SqlGrammar::MsSql
            ),
            StatementAccess::Write
        );
    }

    #[test]
    fn show_create_only_reports() {
        for grammar in [SqlGrammar::MySql, SqlGrammar::ClickHouse] {
            assert_eq!(
                access("SHOW CREATE TABLE orders", grammar),
                StatementAccess::Read,
                "{grammar:?}"
            );
        }
    }

    #[test]
    fn a_table_named_statistics_is_updated_like_any_other() {
        for grammar in [SqlGrammar::Sqlite, SqlGrammar::PostgreSql, SqlGrammar::MySql] {
            assert_eq!(
                access("UPDATE statistics SET value = 0", grammar),
                StatementAccess::Destructive,
                "{grammar:?}"
            );
        }
    }

    #[test]
    fn a_routine_body_does_not_run_when_the_routine_is_created() {
        for (grammar, sql) in [
            (SqlGrammar::MsSql, "CREATE PROCEDURE purge AS DELETE FROM orders"),
            (SqlGrammar::MsSql, "ALTER PROCEDURE purge AS TRUNCATE TABLE orders"),
            (
                SqlGrammar::Sqlite,
                "CREATE TRIGGER t AFTER INSERT ON a BEGIN DELETE FROM b; END",
            ),
            (
                SqlGrammar::PostgreSql,
                "CREATE FUNCTION purge() RETURNS void LANGUAGE sql AS $$ DELETE FROM orders $$",
            ),
        ] {
            assert_eq!(access(sql, grammar), StatementAccess::Write, "{grammar:?}: {sql}");
        }
    }

    #[test]
    fn a_mysql_conditional_comment_is_read_as_code() {
        assert_eq!(
            access("SELECT 1 /*! ; DROP TABLE orders */", SqlGrammar::MySql),
            StatementAccess::Destructive
        );
        for sql in [
            "SELECT 1 /*M!100000 , 2 */",
            "SELECT /*!40001 SQL_NO_CACHE */ * FROM orders",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Read, "{sql}");
        }
        // A server older than 99999 skips the SELECT and runs the SET.
        assert_eq!(
            access("/*!99999 SELECT */ SET GLOBAL read_only = 0", SqlGrammar::MySql),
            StatementAccess::Write
        );
    }

    #[test]
    fn an_executable_comment_ends_where_the_server_ends_it() {
        for sql in [
            "SELECT 1 /*!, '*/'; DROP TABLE orders; SELECT ' */",
            "SELECT 1 /*! -- */ '\n; DROP TABLE orders; -- '\n*/",
            "SELECT 1 /*! # */ '\n; DROP TABLE orders; -- '\n*/",
            "SELECT 1 /*! AS `*/`; DROP TABLE orders; SELECT ` */",
            "SELECT 1;\n/*! DROP TABLE orders;",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Destructive, "{sql}");
        }
    }

    #[test]
    fn a_skipped_executable_comment_ends_where_the_server_ends_it() {
        for sql in [
            "/*!99999 ' */ DROP TABLE orders -- '",
            "SELECT 1 /*!99999 /* */ ' */ ; DROP TABLE orders; -- '",
            "SELECT 1 /*M!999999 /* */ ' */ ; DROP TABLE orders; -- '",
            // MySQL reads `/*M!` as a plain comment, with no nesting.
            "SELECT 1 /*M! ' /* x */ ; DROP TABLE orders; -- '",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Destructive, "{sql}");
        }
    }

    #[test]
    fn executable_comments_are_read_for_every_server_version() {
        for sql in [
            "/*!40000 DELETE FROM orders */ /*!99999 WHERE id = 1 */",
            "/*!99999 ON */ DROP TABLE orders",
            "DELETE FROM orders /*!50700 WHERE id = 1 */",
            "DELETE FROM orders /*M!100000 WHERE id = 1 */",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Destructive, "{sql}");
        }
    }

    #[test]
    fn a_tidb_comment_counts_as_the_code_it_holds() {
        assert_eq!(
            access("/*T! DELETE FROM t WHERE id = 1 */", SqlGrammar::MySql),
            StatementAccess::Write
        );
        assert_eq!(
            access("/*T![ttl] DELETE FROM t WHERE id = 1 */", SqlGrammar::MySql),
            StatementAccess::Write
        );
        assert_eq!(access("SELECT 1 /*T! + 1 */", SqlGrammar::MySql), StatementAccess::Read);
    }

    #[test]
    fn a_carriage_return_may_end_a_line_comment_on_mysql() {
        assert_eq!(
            access("-- one row\rDELETE FROM t WHERE id = 1", SqlGrammar::MySql),
            StatementAccess::Write
        );
        for sql in ["-- one row\rSELECT 1", "-- one row\r\nSELECT 1", "# one row\nSELECT 1"] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Read, "{sql:?}");
        }
    }

    #[test]
    fn a_mysql_81_dollar_quote_ends_where_the_server_ends_it() {
        for sql in [
            "CREATE PROCEDURE p() LANGUAGE JAVASCRIPT AS $$ /* $$; DROP TABLE orders; -- */",
            // A `$` that breaks a partial match of `$a$` cannot start one.
            "CREATE FUNCTION f() RETURNS int LANGUAGE JAVASCRIPT AS $a$ $$a$ /* $a$; DROP TABLE orders; -- */",
            "CREATE PROCEDURE p() LANGUAGE JAVASCRIPT /*!80100 AS $$ */ ' $$ */; DROP TABLE orders; -- '",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Destructive, "{sql}");
        }
        for sql in ["SELECT a$b$c, t.$x$ FROM t", "SELECT '$$; DROP TABLE orders' FROM t"] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn a_line_only_a_client_reads_as_delimiter_is_sql_to_the_server() {
        for sql in [
            "BEGIN NOT ATOMIC SELECT 1 /*!99999 ' */ ;\ndelimiter : LOOP DROP TABLE t; LEAVE delimiter; END LOOP;\nEND -- ' */",
            "BEGIN NOT ATOMIC SELECT 'a\\' ;\ndelimiter : LOOP DROP TABLE t; LEAVE delimiter; END LOOP;\nEND -- '",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Destructive, "{sql}");
        }
    }

    #[test]
    fn a_name_quote_the_session_sql_mode_sets_takes_the_stricter_reading() {
        for sql in [
            // ANSI_QUOTES: `"y\"` is a name, so the DROP stands outside it.
            r#"SELECT 'a\' , ' AS "y\" ; DROP TABLE t ; -- " AS b, '\''"#,
            // MariaDB's MSSQL mode reads `[a']` as a name.
            "SELECT 1 AS [a'] ; DROP TABLE t ; -- ']",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Destructive, "{sql}");
        }
    }

    #[test]
    fn each_piece_a_client_sends_is_read_on_its_own() {
        // The editor reads the third line as part of the statement; split
        // again with `;` as the delimiter, it is a DELIMITER line, and the
        // last line goes alone.
        let batch = "SELECT 1;\nDELIMITER ; /*!99999 '*/ `' */\nSELECT 1 /*!99999 ' */ ; DROP TABLE t; -- ` ' */";
        assert_eq!(access(batch, SqlGrammar::MySql), StatementAccess::Destructive);
    }

    #[test]
    fn a_galera_node_runs_99997_comments() {
        assert_eq!(
            access(
                "/*M! /*!99997 DROP TABLE orders -- */ SELECT 1 -- \n*/",
                SqlGrammar::MySql
            ),
            StatementAccess::Destructive
        );
        // A MySQL one also runs 50700 and skips 90000, as no other server does.
        assert_eq!(
            access(
                "/*!50700 # */ \"\n*/ /*!90000 ' */ /*!99997 DROP TABLE orders # */ ' \"\n*/",
                SqlGrammar::MySql
            ),
            StatementAccess::Destructive
        );
    }

    #[test]
    fn a_quote_that_only_one_reading_closes_takes_the_stricter_reading() {
        // With backslash escapes the DELETE sits inside the string; the
        // server may run with them off.
        let sql = r"SELECT 'a\'; DELETE FROM orders; -- '";
        assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Destructive);
        assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Destructive);
    }

    #[test]
    fn a_quote_inside_a_sqlite_parameter_opens_no_string() {
        for sql in [
            "WITH c AS (SELECT $1(')) DELETE FROM orders --'",
            "WITH c AS (SELECT $a::b(')) DELETE FROM orders --'",
            "WITH c AS (SELECT @a(')) DELETE FROM orders --'",
            "WITH c AS (SELECT :a(')) DELETE FROM orders --'",
            "WITH c AS (SELECT #a(')) DELETE FROM orders --'",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Destructive, "{sql}");
        }
        for sql in [
            "SELECT $1('); ATTACH DATABASE 'other.db' AS other; --'",
            "SELECT $1('); VACUUM INTO 'copy.db'; --'",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Write, "{sql}");
        }
        for sql in [
            "SELECT $1, $name, :name, @name FROM orders",
            "SELECT $1( '; DELETE FROM orders; --')",
            "SELECT a$1('; DELETE FROM orders; --')",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn a_string_that_continues_an_escape_string_is_read_as_one() {
        // The server carries `E'x'` on into a string on the next line and
        // reads that with backslash escapes on, so the first `\'` is an
        // escaped quote and the COMMIT is code.
        for sql in [
            "SELECT E'x'\n'\\' || ' || '\\' ; COMMIT; DELETE FROM orders; --'",
            "SELECT e'x' -- note\r\n  -- note\n\t'\\' || ' || '\\' ; COMMIT; DELETE FROM orders; --'",
            "SELECT E'x'\n'y'\n'\\' || ' || '\\' ; COMMIT; DELETE FROM orders; --'",
            // PostgreSQL 16 and later take a vertical tab as a space.
            "SELECT E'x'\x0b\n'\\' || ' || '\\' ; COMMIT; DELETE FROM orders; --'",
        ] {
            assert_eq!(
                access(sql, SqlGrammar::PostgreSql),
                StatementAccess::Destructive,
                "{sql:?}"
            );
        }
        for sql in [
            "SELECT E'x'\n'\\'; DELETE FROM orders; --'",
            "SELECT E'a\\'b'\n'c\\'d' FROM orders",
        ] {
            assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Read, "{sql:?}");
        }
    }

    #[test]
    fn a_duckdb_string_ends_at_its_quote_and_a_backtick_quotes_a_name() {
        // DuckDB 2.0 carries no backslash escapes into a string on the
        // next line, and reads a backtick as a name quote.
        for sql in [
            "SELECT E'x'\n'\\'; DELETE FROM orders; --'",
            "SELECT 1 AS `'`; DROP TABLE orders; --'",
        ] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Destructive, "{sql:?}");
        }
    }

    #[test]
    fn duckdb_is_read_with_and_without_the_spaces_it_blanks_before_lexing() {
        // Measured on DuckDB 2.0.0: each ran the DROP. In the first it kept one U+200B, inside what its pass took
        // for a `$$` quote, and blanked the other; the second ran it once its last statement went alone.
        for sql in [
            "SELECT 1 AS a$$, 2 AS b\u{200b}$$, varchar\u{200b}E'\\''; DROP TABLE t; --'x$$",
            "/* ' */ SELECT 1; SELECT varchar\u{200b}E'\\''; DROP TABLE t; --'",
            "/* ' */ SELECT varchar\u{200b}E'\\''; DROP TABLE t; --'",
            "SELECT varchar\u{200b}E'\\''; DROP TABLE t; --'",
            "SELECT 1 AS a,\u{200b}$$'$$; DROP TABLE t; SELECT 'x'",
            "SELECT 1 AS a$$, 2 AS b\u{200b}$$; DROP TABLE t; --$$",
        ] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Destructive, "{sql:?}");
        }
        // DuckDB blanks this space and reads one statement, but without its pass the text is two.
        assert_eq!(
            access("SELECT 1 AS x\u{200b}$$; DROP TABLE t; --$$", SqlGrammar::DuckDb),
            StatementAccess::Destructive
        );
        assert_eq!(
            access("SELECT 'a\u{200b}b' FROM t", SqlGrammar::DuckDb),
            StatementAccess::Read
        );
    }

    #[test]
    fn a_unicode_blank_before_a_keyword_does_not_hide_it() {
        for (sql, expected) in [
            ("\u{feff}DROP TABLE t", StatementAccess::Destructive),
            ("SELECT 1;\u{feff}DELETE FROM t", StatementAccess::Destructive),
            (
                "WITH x AS (SELECT 1) \u{feff}DELETE FROM t",
                StatementAccess::Destructive,
            ),
            (
                "WITH x AS (SELECT 1) \u{feff}INSERT \u{feff}INTO t VALUES (1)",
                StatementAccess::Write,
            ),
            ("\u{feff}SELECT 1", StatementAccess::Read),
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), expected, "{sql:?}");
        }
        // Whether SQL Server or ClickHouse skip such a character is not
        // known here, so the stricter reading stands.
        for grammar in [SqlGrammar::MsSql, SqlGrammar::ClickHouse] {
            for sql in [
                "SELECT 1\n\u{feff}DROP TABLE t",
                "SELECT 1\n\u{200b}DROP TABLE t",
                "SELECT 1\n\u{a0}DROP TABLE t",
            ] {
                assert_eq!(
                    access(sql, grammar),
                    StatementAccess::Destructive,
                    "{grammar:?}: {sql:?}"
                );
            }
            assert!(
                access("SEL\u{feff}ECT 1", grammar) >= StatementAccess::Write,
                "{grammar:?}"
            );
        }
    }

    #[test]
    fn a_sql_server_batch_that_opens_with_the_name_show_is_not_a_read() {
        for sql in [
            "SHOW: SELECT 1",
            "SHOW: UPDATE orders SET total = 0 WHERE id = 1",
            "SHOW: COMMIT TRANSACTION UPDATE orders SET total = 0 WHERE id = 1 BEGIN TRANSACTION",
            "SHOW: EXEC('DROP TABLE orders')",
            "SHOW: EXEC xp_cmdshell 'whoami'",
            "SELECT 1; show : BACKUP DATABASE shop TO DISK = 'x'",
            "SHOW INSERT INTO orders VALUES (1)",
            "EXPLAIN 'x'",
            "DESCRIBE orders",
            "VALUES (1)",
            "TABLE orders",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Write, "{sql}");
        }
        assert_eq!(
            access("SHOW: DELETE FROM orders", SqlGrammar::MsSql),
            StatementAccess::Destructive
        );
    }

    #[test]
    fn an_explain_with_a_quoted_option_may_run_what_it_explains() {
        for (sql, expected) in [
            ("EXPLAIN (\"analyze\") DELETE FROM orders", StatementAccess::Destructive),
            (
                "EXPLAIN (COSTS off, \"analyze\" true) DELETE FROM orders",
                StatementAccess::Destructive,
            ),
            (
                "EXPLAIN (U&\"\\0061nalyze\") DELETE FROM orders",
                StatementAccess::Destructive,
            ),
            (
                "EXPLAIN (\"analyze\") SELECT pg_terminate_backend(42)",
                StatementAccess::Write,
            ),
        ] {
            assert_eq!(access(sql, SqlGrammar::PostgreSql), expected, "{sql}");
        }
        for sql in [
            "EXPLAIN (COSTS false) DELETE FROM \"analyze\"",
            "EXPLAIN (FORMAT 'json') DELETE FROM orders",
            "EXPLAIN (WITH gone AS (SELECT * FROM \"orders\") SELECT * FROM gone)",
        ] {
            assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn an_explained_pragma_is_read_as_the_pragma_on_sqlite() {
        for sql in [
            "EXPLAIN PRAGMA foreign_keys = OFF",
            "explain pragma main.trusted_schema = ON",
            "EXPLAIN QUERY PLAN PRAGMA writable_schema(ON)",
            "EXPLAIN /* plan */ PRAGMA hard_heap_limit = 1",
            "EXPLAIN QUERY PLAN PRAGMA recursive_triggers = ON",
            "EXPLAIN PRAGMA optimize",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Write, "{sql}");
        }
        for sql in [
            "EXPLAIN PRAGMA table_info(orders)",
            "EXPLAIN QUERY PLAN PRAGMA main.index_list('orders')",
            "EXPLAIN QUERY PLAN SELECT * FROM orders",
            "EXPLAIN DELETE FROM orders",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn a_motherduck_function_writes_and_one_that_drops_or_deletes_destroys() {
        for sql in [
            "SELECT * FROM md_create_database('x')",
            "FROM __md_force_detach('x', true)",
            "SELECT * FROM md_list_databases()",
        ] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Write, "{sql}");
        }
        for sql in [
            "CALL md_drop_database('prod')",
            "SELECT * FROM md_drop_database('prod')",
            "CALL md_delete_dive('d')",
            "SELECT * FROM MD_DELETE_DIVE('d')",
        ] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Destructive, "{sql}");
        }
        assert_eq!(
            access("CALL md_drop_database('prod')", SqlGrammar::PostgreSql),
            StatementAccess::Write
        );
        assert_eq!(
            access("SELECT * FROM md_drop_database('x')", SqlGrammar::PostgreSql),
            StatementAccess::Read
        );
        for sql in [
            "SELECT md_total FROM orders",
            "SELECT md_drop_x FROM t",
            "EXPLAIN SELECT * FROM md_drop_database('prod')",
        ] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn a_function_that_runs_sql_text_or_signals_writes() {
        for sql in [
            "SELECT dblink('host=db', 'DELETE FROM orders')",
            "SELECT * FROM dblink('host=db', 'DELETE FROM orders') AS t(n int)",
            "SELECT dblink_send_query('c', 'DELETE FROM orders')",
            "SELECT dblink_open('c', 'cur', 'SELECT 1')",
            "SELECT query_to_xml('DELETE FROM orders RETURNING *', true, false, '')",
            "SELECT ts_stat('DELETE FROM orders RETURNING note::tsvector')",
            "SELECT lo_creat(-1)",
            "SELECT lowrite(0, 'x')",
            "SELECT lo_truncate(0, 0)",
            "SELECT pg_notify('jobs', 'run')",
            "SELECT pg_advisory_lock(1)",
            "SELECT pg_logical_slot_get_changes('s', NULL, NULL)",
            "SELECT pg_replication_origin_create('o')",
            "SELECT pg_stat_reset_shared('bgwriter')",
            "SELECT pg_wal_replay_pause()",
            "SELECT gin_clean_pending_list('i'::regclass)",
            "SELECT * FROM crosstab('SELECT pid::text, ''x'', pg_terminate_backend(pid)::text FROM pg_stat_activity') AS ct(r text, x text)",
            "SELECT * FROM connectby('tree', 'id', 'parent', '1', 0) AS t(id text, parent text, level int)",
            "SELECT * FROM xpath_table('id', 'doc', 'docs', '/a', 'true') AS t(id int, a text)",
            "SELECT pg_import_system_collations('public'::regnamespace)",
            "SELECT heap_force_kill('orders'::regclass, ARRAY['(0,1)']::tid[])",
            "SELECT pg_file_write('postgresql.auto.conf', 'x', true)",
            "SELECT pg_background_launch('SELECT 1')",
            "SELECT * FROM pg_background_run_query_v2('SELECT 1') AS r(n int)",
            "SELECT pg_background_cancel_all()",
            "SELECT pg_background_grant_privileges('app')",
            "SELECT cron.schedule('0 3 * * *', 'VACUUM orders')",
            "SELECT cron.unschedule('nightly')",
            "SELECT drop_chunks('conditions', INTERVAL '3 months')",
            "SELECT compress_chunk(c) FROM show_chunks('conditions') c",
            "SELECT create_hypertable('conditions', by_range('time'))",
            "SELECT add_retention_policy('conditions', INTERVAL '1 year')",
            "SELECT alter_job(1000, schedule_interval => INTERVAL '1 day')",
            "SELECT timescaledb_experimental.remove_all_policies('conditions')",
            "SELECT timescaledb_pre_restore()",
            "SELECT dblink_close('app', 'c')",
            "SELECT dblink_cancel_query('app')",
        ] {
            assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Write, "{sql}");
        }
        // MariaDB folds `ſ` to `s` when it looks a function up.
        for sql in [
            "SELECT GET_LOCK('l', 1)",
            "SELECT release_all_locks()",
            "SELECT relea\u{17f}e_lock('l')",
        ] {
            assert_eq!(access(sql, SqlGrammar::MySql), StatementAccess::Write, "{sql}");
        }
        for sql in [
            "SELECT * FROM query('SELECT nextval(''s'')')",
            "SELECT * FROM postgres_execute('pg', 'SELECT 1')",
            "SELECT * FROM postgres_query('pg', 'SELECT nextval(''s'')')",
            "SELECT * FROM mysql_query('my', 'SELECT 1')",
            "CALL mysql_execute('my', 'UPDATE orders SET total = 0 WHERE id = 1')",
            "SELECT * FROM sqlite_query('lite', 'SELECT 1')",
            "SELECT * FROM json_execute_serialized_sql(json_serialize_sql('SELECT nextval(''s'')'))",
            "SELECT * FROM dbgen(sf = 0.01)",
            "SELECT * FROM DSDGEN(sf = 0.01)",
            "CALL dbgen(sf => 0.01)",
            "CALL pragma_version()",
        ] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Write, "{sql}");
        }
        for sql in [
            "SELECT dblink_build_sql_insert('t', '1', 1, '{1}', '{2}')",
            "SELECT dblink FROM links",
            "SELECT file, url, query(1) FROM downloads",
            "SELECT * FROM postgres_execute('pg', 'SELECT 1')",
            "SELECT * FROM pg_background_result(123) AS r(n int)",
            "SELECT pg_background_detach(123)",
            "SELECT show_chunks('conditions')",
            "SELECT * FROM cron.job",
            "SELECT dblink_connect('app', 'dbname=shop')",
            "SELECT schedule FROM jobs",
        ] {
            assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Read, "{sql}");
        }
        assert_eq!(
            access(
                "SELECT * FROM postgres_scan('pg', 'public', 'orders')",
                SqlGrammar::DuckDb
            ),
            StatementAccess::Read
        );
    }

    #[test]
    fn a_column_list_a_cte_or_an_alias_declares_is_not_a_call() {
        for sql in [
            "WITH query(n) AS (VALUES (1)) SELECT n FROM query",
            "WITH glob(n) AS (VALUES (1)) SELECT n FROM glob",
            "WITH md_drop_report(n) AS (VALUES (1)) SELECT n FROM md_drop_report",
            "WITH report(n) AS (VALUES (1)) SELECT n FROM report",
            "SELECT * FROM range(3) AS md_drop(a)",
            "WITH RECURSIVE md_t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM md_t WHERE n < 3) SELECT * FROM md_t",
            "WITH md_drop_m(n) AS MATERIALIZED (SELECT 1) SELECT n FROM md_drop_m",
            "WITH a AS (SELECT 1), md_drop_b(n) AS NOT MATERIALIZED (SELECT 2) SELECT n FROM md_drop_b",
        ] {
            assert_eq!(access(sql, SqlGrammar::DuckDb), StatementAccess::Read, "{sql}");
        }
        assert_eq!(
            access(
                "WITH md_x(n) AS (SELECT * FROM md_drop_database('p')) SELECT n FROM md_x",
                SqlGrammar::DuckDb
            ),
            StatementAccess::Destructive
        );
        assert_eq!(
            access(
                "SELECT * FROM f() AS (a int), dblink('c', 'DELETE FROM t') AS (n int)",
                SqlGrammar::PostgreSql
            ),
            StatementAccess::Write
        );
        assert_eq!(
            access(
                "WITH nextval(n) AS (SELECT 1) SELECT n FROM nextval",
                SqlGrammar::PostgreSql
            ),
            StatementAccess::Read
        );
    }

    #[test]
    fn a_call_of_a_name_spelled_in_escapes_writes() {
        for sql in [
            r#"SELECT U&"set\0076al"('orders_id_seq', 1, false)"#,
            r#"SELECT pg_catalog.u&"pg_terminate_backen\0064"(pid) FROM pg_stat_activity"#,
            r#"SELECT U&"pg_terminate_backen\+000064" /* all */ (pid) FROM pg_stat_activity"#,
            r#"SELECT U&"setv!0061l" UESCAPE '!' ('orders_id_seq', 1, false)"#,
            r#"SELECT U&"setv!0061l" uescape E'!'('orders_id_seq', 1, false)"#,
            r#"SELECT U&"setv!0061l" UESCAPE $$!$$ ('orders_id_seq', 1, false)"#,
            "SELECT U&\"setv!0061l\" UESCAPE '!'\n'' ('orders_id_seq', 1, false)",
        ] {
            assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Write, "{sql}");
        }
        for sql in [
            r#"SELECT U&"d\0061ta", u & "mask" FROM orders"#,
            r#"SELECT U&"d!0061ta" UESCAPE '!' FROM orders WHERE id IN (1, 2)"#,
            r#"SELECT U&'d\0061ta', count(*) FROM orders"#,
            r#"SELECT U&"pg_terminate_backen\0064" FROM pg_proc"#,
        ] {
            assert_eq!(access(sql, SqlGrammar::PostgreSql), StatementAccess::Read, "{sql}");
        }
        assert_eq!(
            access(
                r#"SELECT U&"price" UESCAPE '!' + (1) FROM items"#,
                SqlGrammar::PostgreSql
            ),
            StatementAccess::Read
        );
        // No other grammar decodes a name, and a spaced `&` is an AND.
        assert_eq!(
            access(r#"SELECT U & "f"(1) FROM t"#, SqlGrammar::Sqlite),
            StatementAccess::Read
        );
        assert_eq!(
            access(
                r#"SELECT u & "abs"(-3) FROM (VALUES (7)) AS t(u)"#,
                SqlGrammar::PostgreSql
            ),
            StatementAccess::Read
        );
    }

    #[test]
    fn a_sql_server_statement_that_ends_in_a_clause_word_still_ends() {
        for sql in [
            "SET NOCOUNT ON\nDROP TABLE orders",
            "SET XACT_ABORT ON\nTRUNCATE TABLE orders",
            "SET IDENTITY_INSERT orders ON\nDELETE FROM orders",
            "SET IDENTITY_INSERT orders ON\nDELETE orders",
            "SET NOCOUNT ON\nUPDATE orders SET total = 0",
            "SELECT 1\nSET NOCOUNT ON -- quiet\nDROP TABLE orders",
            "CLOSE MASTER KEY\nDROP TABLE orders",
            "SELECT * FROM before\nDROP TABLE orders",
            "SELECT * FROM after\nDELETE FROM orders",
            "SELECT * FROM instead\nTRUNCATE TABLE orders",
            "SELECT * FROM do\nUPDATE orders SET total = 0",
            "ALTER TABLE t ADD x int\nDROP TABLE y",
            "ALTER TABLE t ADD x int\nDELETE FROM y",
            "ALTER TABLE t ADD x int\nDROP PARTITION SCHEME ps",
            "ALTER TABLE t ADD x int\nDROP SYMMETRIC KEY k",
            "ALTER TABLE t ADD x int\nDROP EVENT SESSION s ON SERVER",
            "ALTER TABLE t ADD x int\nDROP COLUMN MASTER KEY k",
            "SET NOCOUNT ON\nALTER TABLE t ADD x int\nDROP TABLE y",
            "SET IDENTITY_INSERT t ON\nDELETE no",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Destructive, "{sql}");
        }
        for sql in [
            "ALTER TABLE lines ADD CONSTRAINT fk FOREIGN KEY (order_id) REFERENCES orders (id) ON DELETE CASCADE",
            "ALTER TABLE lines ADD CONSTRAINT fk FOREIGN KEY (order_id) REFERENCES orders (id) ON UPDATE SET NULL",
            "ALTER TABLE lines ADD CONSTRAINT fk FOREIGN KEY (order_id) REFERENCES orders (id) ON DELETE NO ACTION",
            "SET NOCOUNT ON\nDELETE FROM orders WHERE id = 1",
            "ALTER TABLE orders DROP COLUMN note",
            "ALTER TABLE orders DROP CONSTRAINT orders_pk",
            "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE",
            "DECLARE c CURSOR FOR SELECT id FROM orders FOR UPDATE",
            "ALTER EVENT SESSION s ON SERVER DROP EVENT sqlserver.lock_deadlock",
            "ALTER ROLE r DROP MEMBER u",
            "ALTER TABLE t DROP COLUMN master",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Write, "{sql}");
        }
    }

    #[test]
    fn a_where_in_a_later_sql_server_statement_does_not_bound_an_earlier_one() {
        for sql in [
            "UPDATE orders SET total = 0\nDECLARE c CURSOR FOR SELECT id FROM orders WHERE id = 1",
            "DELETE FROM orders\nSET @c = CURSOR FOR SELECT id FROM orders WHERE id = 1",
            "DELETE FROM orders\nCREATE INDEX ix ON lines (order_id) WHERE order_id > 0",
            "UPDATE orders SET total = 0\nCREATE STATISTICS s ON lines (order_id) WHERE order_id > 0",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Destructive, "{sql}");
        }
        for sql in [
            "DECLARE c CURSOR FOR SELECT id FROM orders FOR UPDATE",
            "GRANT CREATE TABLE TO someone",
            "GRANT SELECT, UPDATE, DELETE ON orders TO someone",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Write, "{sql}");
        }
    }

    #[test]
    fn a_sql_server_statement_after_a_select_that_sets_session_state_writes() {
        for sql in [
            "SELECT 1\nSET NOCOUNT ON",
            "SELECT 1\nUSE master",
            "SELECT 1\nRAISERROR('x', 10, 1) WITH LOG",
            "SELECT 1\nWAITFOR DELAY '00:00:05'",
            "SELECT 1\nDECLARE @n int",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Write, "{sql}");
        }
        for sql in [
            "SELECT a FROM t OPTION (USE HINT ('FORCE_LEGACY_CARDINALITY_ESTIMATION'))",
            "SELECT a FROM t ORDER BY a OFFSET 0 ROWS FETCH NEXT 5 ROWS ONLY",
            "SELECT a FROM t WITH (NOLOCK) WHERE id = 1",
        ] {
            assert_eq!(access(sql, SqlGrammar::MsSql), StatementAccess::Read, "{sql}");
        }
    }

    #[test]
    fn a_pragma_named_as_a_table_runs_on_sqlite() {
        for sql in [
            "SELECT * FROM pragma_optimize",
            "SELECT * FROM main.pragma_optimize(0x10002)",
            "SELECT * FROM orders, \"pragma_optimize\"",
            "SELECT * FROM pragma_optimize WHERE arg = 65538",
            "SELECT * FROM [PRAGMA_OPTIMIZE]",
            "SELECT * FROM 'pragma_optimize'",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Write, "{sql}");
        }
        assert_eq!(
            access("SELECT * FROM pragma_table_info('orders')", SqlGrammar::Sqlite),
            StatementAccess::Read
        );
    }

    #[test]
    fn a_pragma_name_as_a_value_column_or_alias_reads_on_sqlite() {
        for sql in [
            "SELECT 'pragma_optimize'",
            "SELECT name FROM sqlite_schema WHERE name = 'pragma_optimize'",
            "SELECT name FROM sqlite_schema WHERE name IN ('pragma_optimize', 'x')",
            "SELECT name FROM sqlite_schema WHERE name LIKE 'pragma_optimize'",
            "SELECT pragma_optimize FROM settings",
            "SELECT 1 AS pragma_optimize",
            "SELECT lower('pragma_optimize')",
            "SELECT 'a' || 'pragma_optimize'",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Read, "{sql}");
        }
        for sql in [
            "SELECT * FROM (pragma_optimize)",
            "SELECT * FROM orders JOIN 'pragma_optimize'",
            "SELECT * FROM orders AS o, pragma_optimize",
            "SELECT 1 WHERE 1 IN pragma_optimize",
            "SELECT * FROM main.'pragma_optimize'",
            "SELECT * FROM orders WHERE id IN (SELECT arg FROM pragma_optimize)",
        ] {
            assert_eq!(access(sql, SqlGrammar::Sqlite), StatementAccess::Write, "{sql}");
        }
    }
}
