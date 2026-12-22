//! Where the mysql client splits a script, and when that split may not be
//! the server's.

use std::ops::Range;

use super::{ScriptPlan, ScriptToken, ScriptTokenKind};

/// The statements of a MySQL script as the mysql client splits it: at
/// each `;`, or at the delimiter a DELIMITER line sets, each without the
/// blanks and plain comments at its edges. `None` where the text goes to
/// the server as written: a construct left open, one statement with no
/// DELIMITER line, or a statement only the server can end.
pub fn mysql_statements(sql: &str, plan: &ScriptPlan) -> Option<Vec<Range<usize>>> {
    // A string or comment that never closes: the server reports it.
    if !plan.diagnostics().is_empty() {
        return None;
    }
    let tokens: Vec<ScriptToken> = plan.tokens(0..sql.len()).collect();
    let units = units(&tokens);
    let directives = tokens.iter().any(|token| token.kind == ScriptTokenKind::Directive);
    // One statement goes as written: the client's view of where it ends
    // can differ from the server's, as under NO_BACKSLASH_ESCAPES.
    if !directives && (units.len() <= 1 || whole_by_server(sql, &tokens, &units)) {
        return None;
    }
    Some(units)
}

/// The text between each two terminators, less the whitespace and plain
/// comments at its edges.
fn units(tokens: &[ScriptToken]) -> Vec<Range<usize>> {
    let mut units = Vec::new();
    let mut code: Option<Range<usize>> = None;
    for token in tokens {
        if matches!(token.kind, ScriptTokenKind::Semicolon | ScriptTokenKind::Directive) {
            units.extend(code.take());
        } else if !token.kind.is_trivia() {
            code = Some(code.map_or(token.range.clone(), |code| code.start..token.range.end));
        }
    }
    units.extend(code);
    units
}

/// The client's split holds only for statements it reads as the server
/// does. A statement it does not know may have a body, which only the
/// server's grammar can end, and the session's sql_mode decides how some
/// text reads: a backslash in a string, `[name]` under MariaDB's MSSQL
/// mode, `$$` quotes on MySQL 8.4. A `/*!` comment may split on its own.
fn whole_by_server(sql: &str, tokens: &[ScriptToken], units: &[Range<usize>]) -> bool {
    let read_by_the_server = |token: &ScriptToken| {
        let text = sql.get(token.range.clone()).unwrap_or_default();
        match token.kind {
            ScriptTokenKind::ExecutableMarker => true,
            ScriptTokenKind::StringLiteral => text.contains('\\'),
            ScriptTokenKind::Word => text.contains('$'),
            ScriptTokenKind::Punct => !PLAIN_PUNCTUATION.contains(text),
            _ => false,
        }
    };
    tokens.iter().any(read_by_the_server)
        || units.iter().any(|unit| {
            let first = tokens.partition_point(|token| token.range.end <= unit.start);
            let last = tokens.partition_point(|token| token.range.start < unit.end);
            !plain(sql, tokens.get(first..last).unwrap_or_default())
        })
}

const PLAIN_PUNCTUATION: &str = ",.=<>!+-*/%&|^~:@?";

/// The words that start a statement with no body of its own.
const PLAIN_STARTS: [&str; 54] = [
    "ANALYZE",
    "BACKUP",
    "BINLOG",
    "CACHE",
    "CALL",
    "CHANGE",
    "CHECK",
    "CHECKSUM",
    "CLONE",
    "COMMIT",
    "DEALLOCATE",
    "DELETE",
    "DESC",
    "DESCRIBE",
    "DO",
    "DROP",
    "EXECUTE",
    "EXPLAIN",
    "FLUSH",
    "GRANT",
    "HANDLER",
    "HELP",
    "IMPORT",
    "INSERT",
    "INSTALL",
    "KILL",
    "LOAD",
    "LOCK",
    "OPTIMIZE",
    "PREPARE",
    "PURGE",
    "RELEASE",
    "RENAME",
    "REPAIR",
    "REPLACE",
    "RESET",
    "RESTART",
    "REVOKE",
    "ROLLBACK",
    "SAVEPOINT",
    "SELECT",
    "SET",
    "SHOW",
    "SHUTDOWN",
    "START",
    "TABLE",
    "TRUNCATE",
    "UNINSTALL",
    "UNLOCK",
    "UPDATE",
    "USE",
    "VALUES",
    "WITH",
    "XA",
];

/// Objects whose definition never holds a `;`.
const PLAIN_OBJECTS: [&str; 18] = [
    "TABLE",
    "TEMPORARY",
    "VIEW",
    "INDEX",
    "UNIQUE",
    "FULLTEXT",
    "SPATIAL",
    "DATABASE",
    "SCHEMA",
    "USER",
    "ROLE",
    "SERVER",
    "SEQUENCE",
    "TABLESPACE",
    "LOGFILE",
    "RESOURCE",
    "UNDO",
    "INSTANCE",
];

fn plain(sql: &str, tokens: &[ScriptToken]) -> bool {
    let text = |token: &ScriptToken| sql.get(token.range.clone()).unwrap_or_default();
    let mut rest = tokens;
    let Some(first) = next_significant(&mut rest) else {
        return true;
    };
    if first.kind != ScriptTokenKind::Word {
        return false;
    }
    let word = text(first);
    if is(word, &["CREATE", "ALTER"]) {
        return !creates_program(sql, rest);
    }
    // BEGIN and BEGIN WORK start a transaction; anything else after it
    // is a block: BEGIN NOT ATOMIC, or sql_mode=ORACLE.
    if is(word, &["BEGIN"]) {
        return next_significant(&mut rest)
            .is_none_or(|token| token.kind == ScriptTokenKind::Word && is(text(token), &["WORK"]));
    }
    is(word, &PLAIN_STARTS)
}

/// Whether the header after CREATE or ALTER may name a stored program,
/// read past `OR REPLACE`, `AGGREGATE`, `DEFINER = user`, `SQL SECURITY`
/// and `ALGORITHM`. Anything but a plain object counts, since sending a
/// plain statement whole costs less than cutting a body apart.
fn creates_program(sql: &str, tokens: &[ScriptToken]) -> bool {
    let text = |token: &ScriptToken| sql.get(token.range.clone()).unwrap_or_default();
    let mut rest = tokens;
    loop {
        let Some(token) = next_significant(&mut rest) else {
            return false;
        };
        if token.kind != ScriptTokenKind::Word {
            return true;
        }
        let word = text(token);
        match word.to_ascii_uppercase().as_str() {
            "OR" | "REPLACE" | "AGGREGATE" => {}
            "SQL" | "ALGORITHM" => {
                next_significant(&mut rest);
                next_significant(&mut rest);
            }
            "DEFINER" => {
                next_significant(&mut rest);
                skip_user(sql, &mut rest);
            }
            _ => return !is(word, &PLAIN_OBJECTS),
        }
    }
}

/// Past `CURRENT_USER`, `CURRENT_USER()`, `name`, or `name@host` with the
/// host written as one run of tokens: `@'%'`, or the one word `@127.0.0.1`
/// the lexer reads a bare host as.
fn skip_user(sql: &str, tokens: &mut &[ScriptToken]) {
    let is_punct = |token: Option<&ScriptToken>, punct: &str| {
        token.is_some_and(|token| sql.get(token.range.clone()) == Some(punct))
    };
    let Some(name) = next_significant(tokens) else {
        return;
    };
    let peek = |tokens: &[ScriptToken]| tokens.iter().find(|token| !token.kind.is_trivia()).cloned();
    if sql
        .get(name.range.clone())
        .is_some_and(|text| text.eq_ignore_ascii_case("CURRENT_USER"))
    {
        if peek(tokens).is_some_and(|token| token.kind == ScriptTokenKind::OpenParen) {
            next_significant(tokens);
            next_significant(tokens);
        }
        return;
    }
    let at_sign = peek(tokens);
    let bare_host = at_sign.as_ref().is_some_and(|token| {
        token.kind == ScriptTokenKind::Word && sql.get(token.range.clone()).is_some_and(|text| text.starts_with('@'))
    });
    if bare_host || is_punct(at_sign.as_ref(), "@") {
        next_significant(tokens);
        if !bare_host {
            next_significant(tokens);
        }
        let joined = tokens
            .iter()
            .position(|token| token.kind.is_trivia())
            .unwrap_or(tokens.len());
        *tokens = tokens.get(joined..).unwrap_or_default();
    }
}

fn next_significant<'a>(tokens: &mut &'a [ScriptToken]) -> Option<&'a ScriptToken> {
    let at = tokens.iter().position(|token| !token.kind.is_trivia())?;
    let token = tokens.get(at)?;
    *tokens = tokens.get(at + 1..).unwrap_or_default();
    Some(token)
}

fn is(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.eq_ignore_ascii_case(word))
}
