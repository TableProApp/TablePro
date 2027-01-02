//! Running statements on a connection and reading what they return.
//!
//! Everything here blocks: it runs on a thread of the blocking pool
//! with a connection the call holds. A result is read a chunk at a time
//! off DuckDB's streaming result, so a read stops where the reader stops
//! instead of DuckDB producing the whole result first.

use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use duckdb::arrow::array::{Array, StructArray};
use tablepro_core::column::{ColumnOrigin, ResultColumn};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::unicode_spaces::blanked_spaces;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptDiagnostic, ScriptPlan, ScriptToken, ScriptTokenKind};
use tablepro_core::statement::{BoundParam, Statement};
use tablepro_core::value::Value;
use tablepro_core::{
    DriverError, QueryResult, ResultBatch, ResultEvent, RowLimit, TransactionState, Truncation, UnsupportedFeature,
};
use tokio::sync::mpsc;

use crate::decode::value_at;
use crate::duck_type::DuckType;
use crate::encode::bind_all;
use crate::errors::map_error;
use crate::instance::{AttachTarget, Link, attach_unless_open};
use crate::lockdown::{catalog_names, planted_names, planted_names_refused};
use crate::result_origin::{TracedTable, traced_table};
use crate::transaction_state::transaction_state;

/// What a run of statements did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StreamOutcome {
    pub rows: u64,
    /// The reader stopped taking events, so the rest of the run was
    /// skipped.
    pub consumer_gone: bool,
    /// A stop came between two statements, so the rest was not run.
    pub halted: bool,
}

struct Shape {
    names: Vec<String>,
    types: Vec<DuckType>,
    origins: Vec<Option<ColumnOrigin>>,
}

impl Shape {
    fn of(statement: &duckdb::Statement<'_>) -> Self {
        let schema = statement.schema();
        let names: Vec<String> = schema.fields().iter().map(|field| field.name().clone()).collect();
        let types = (0..names.len())
            .map(|index| DuckType::from_logical(&statement.column_logical_type(index)))
            .collect();
        Self {
            names,
            types,
            origins: Vec::new(),
        }
    }

    fn columns(&self) -> Arc<[ResultColumn]> {
        self.names
            .iter()
            .zip(&self.types)
            .enumerate()
            .map(|(index, (name, duck))| {
                ResultColumn::new(name.clone(), duck.column_type())
                    .with_origin(self.origins.get(index).cloned().flatten())
            })
            .collect()
    }

    fn rows(&self, chunk: &StructArray, from: usize, to: usize) -> Vec<Vec<Value>> {
        (from..to).map(|row| self.row(chunk, row)).collect()
    }

    fn row(&self, chunk: &StructArray, row: usize) -> Vec<Value> {
        chunk
            .columns()
            .iter()
            .zip(&self.types)
            .map(|(column, duck)| value_at(column.as_ref(), duck, row))
            .collect()
    }
}

/// Start `sql` with `params` on DuckDB's streaming result, giving back
/// the statement to read from and its columns.
fn start<'c>(link: &'c Link, sql: &str, params: &[BoundParam]) -> Result<(duckdb::Statement<'c>, Shape), DriverError> {
    let values = bind_all(params)?;
    let mut statement = link.connection.prepare(sql).map_err(map_error)?;
    drop(
        statement
            .stream_arrow(duckdb::params_from_iter(values.iter()))
            .map_err(map_error)?,
    );
    let shape = Shape::of(&statement);
    Ok((statement, shape))
}

fn next_chunk(statement: &duckdb::Statement<'_>) -> Result<Option<StructArray>, DriverError> {
    statement.step().map_err(map_error)
}

// How many statements DuckDB's own parser reads in a text, since duckdb-rs doesn't say. It serializes SELECTs alone.
const COUNT_STATEMENTS: &str = "SELECT system.main.json_array_length(s.parsed, '$.statements'), \
     system.main.json_extract_string(s.parsed, '$.error_type') \
     FROM (SELECT system.main.json_serialize_sql(CAST(? AS VARCHAR)) AS parsed) AS s";

fn refuse_more_than_one(link: &Link, sql: &str) -> Result<(), DriverError> {
    if !sql.contains(';') {
        return Ok(());
    }
    let (count, error) = link
        .connection
        .query_row(COUNT_STATEMENTS, [sql], |row| {
            Ok((row.get::<_, Option<u64>>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .map_err(map_error)?;
    let refusal = match count {
        Some(1) => return Ok(()),
        Some(_) => "a read the app built holds more than one statement",
        // The prepare gives DuckDB's own message for a text it can't parse.
        None if error.as_deref() == Some("parser") => return Ok(()),
        // DuckDB serializes no PIVOT, for one.
        None if main_verb(sql).as_deref() == Some("SELECT") => "DuckDB can't check this filter, so the read wasn't run",
        None if split_statements(sql).len() <= 1 => return Ok(()),
        None => "a read the app built holds more than one statement",
    };
    Err(DriverError::Protocol(refusal.to_owned()))
}

/// A read the app built, kept to `limit` rows, and whether there were
/// more.
pub(crate) fn collect(link: &Link, statement: &Statement, limit: Option<RowLimit>) -> Result<QueryResult, DriverError> {
    refuse_more_than_one(link, statement.sql())?;
    let (running, shape) = start(link, statement.sql(), statement.params())?;
    let keep = limit.map(|limit| usize::try_from(limit.get()).unwrap_or(usize::MAX));
    let mut rows = Vec::new();
    let mut truncated = false;
    while let Some(chunk) = next_chunk(&running)? {
        let room = keep.map_or(chunk.len(), |keep| keep.saturating_sub(rows.len()));
        rows.extend(shape.rows(&chunk, 0, room.min(chunk.len())));
        if room < chunk.len() {
            truncated = true;
            break;
        }
    }
    Ok(QueryResult::new(shape.columns(), rows).truncated(truncated))
}

/// The single number a count query returned.
pub(crate) fn count(link: &Link, statement: &Statement) -> Result<u64, DriverError> {
    let result = collect(link, statement, RowLimit::new(1))?;
    match result.cell(0, 0) {
        Some(value) => value
            .as_exact_u64()
            .ok_or_else(|| DriverError::Protocol(format!("a row count read as {value:?}"))),
        None => Err(DriverError::Protocol("the count returned no row".to_owned())),
    }
}

/// Run a statement the app built for its effect, giving the number of
/// rows it changed.
pub(crate) fn execute(link: &Link, statement: &Statement) -> Result<u64, DriverError> {
    let values = bind_all(statement.params())?;
    let mut prepared = link.connection.prepare(statement.sql()).map_err(map_error)?;
    let changed = prepared
        .execute(duckdb::params_from_iter(values.iter()))
        .map_err(map_error)?;
    u64::try_from(changed).map_err(|_| DriverError::Protocol("a row count past u64".to_owned()))
}

/// Run plain SQL with no result to read, such as BEGIN or COMMIT.
pub(crate) fn batch(link: &Link, sql: &str) -> Result<(), DriverError> {
    link.connection.execute_batch(sql).map_err(map_error)
}

/// Where a run's events go: the async side reads them off the channel
/// and hands each to the sink before taking the next, so a sink that
/// falls behind holds the run here.
pub(crate) struct Events {
    sender: mpsc::Sender<ResultEvent>,
    gone: bool,
}

impl Events {
    pub(crate) fn new(sender: mpsc::Sender<ResultEvent>) -> Self {
        Self { sender, gone: false }
    }

    /// Hand one event over; false once nobody reads any more.
    fn send(&mut self, event: ResultEvent) -> bool {
        if !self.gone && self.sender.blocking_send(event).is_err() {
            self.gone = true;
        }
        !self.gone
    }
}

// Each statement goes to DuckDB alone, so each result set streams by itself. `traced` is the file's catalogue when the
// session is outside a transaction: a lookup inside one could fail and abort it. `session` is where the session's
// transaction stands as the run starts.
pub(crate) fn run_script(
    link: &Link,
    sql: &str,
    limit: Option<RowLimit>,
    events: &mut Events,
    halt: &dyn Fn() -> bool,
    mut traced: Option<&str>,
    session: TransactionState,
) -> Result<StreamOutcome, DriverError> {
    let mut outcome = StreamOutcome::default();
    let mut known = Some(session).filter(|state| *state != TransactionState::Unknown);
    for statement in split_statements(sql) {
        if halt() {
            outcome.halted = true;
            break;
        }
        // Only a SELECT can read one table row for row, and parsing every statement of a long script would slow it.
        let source = traced
            .filter(|_| main_verb(statement).as_deref() == Some("SELECT"))
            .and_then(|catalog| traced_table(link, catalog, statement));
        // A stop during the lookup interrupted the lookup, and DuckDB clears an interrupt as a statement starts.
        if traced.is_some() && halt() {
            outcome.halted = true;
            break;
        }
        let controls = controls_transaction(statement);
        if controls {
            traced = None;
        }
        // DuckDB prepares through a statement that never writes, and a binding that does, as nextval() in a SET value
        // or a table function's argument does, invalidates the database once that statement's own transaction
        // commits (ADR 0040). Outside a transaction each statement gets one it runs in; a BEGIN inside one aborts it.
        // A state DuckDB cannot say leaves the statement as it was: no other way returns its result.
        let owns = !controls && {
            let state = known.unwrap_or_else(|| transaction_state(link));
            if state != TransactionState::Unknown {
                known = Some(state);
            }
            state == TransactionState::Idle
        };
        if owns {
            batch(link, "BEGIN TRANSACTION")?;
        }
        let ran = run_one(link, statement, limit, source.as_ref(), events, halt, &mut outcome);
        if owns {
            end_own_transaction(link, &ran)?;
        }
        if !ran? {
            outcome.halted = true;
            break;
        }
        if controls {
            known = transaction_after(statement);
        }
        if outcome.consumer_gone {
            break;
        }
    }
    Ok(outcome)
}

// False when a stop came before the statement started.
fn run_one(
    link: &Link,
    statement: &str,
    limit: Option<RowLimit>,
    source: Option<&TracedTable>,
    events: &mut Events,
    halt: &dyn Fn() -> bool,
    outcome: &mut StreamOutcome,
) -> Result<bool, DriverError> {
    let Some(path) = attach_path(statement) else {
        return run_statement(link, statement, &[], limit, source, events, outcome).map(|()| true);
    };
    // DuckDB leaves a HIDDEN database out of what it lists, so no check
    // could tell another window it is open.
    if attach_hides(statement) {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::HiddenAttach,
        });
    }
    let targets = attach_targets(link, statement, path)?;
    let before = catalog_names(&link.connection)?;
    attach_unless_open(link, &targets, || {
        // A stop that came while the ATTACH waited its turn: DuckDB clears
        // an interrupt as a statement starts.
        if halt() {
            return Ok(false);
        }
        run_statement(link, statement, &[], limit, None, events, outcome)?;
        refuse_attached_planted_names(link, &before)?;
        Ok(true)
    })
}

// The file just attached is detached again, before it is claimed, when it holds a macro under a built-in's name.
fn refuse_attached_planted_names(link: &Link, before: &[String]) -> Result<(), DriverError> {
    let added: Vec<String> = catalog_names(&link.connection)?
        .into_iter()
        .filter(|name| !before.contains(name))
        .collect();
    if added.is_empty() {
        return Ok(());
    }
    let planted = planted_names(&link.connection, Some(added.as_slice()))?;
    if planted.is_empty() {
        return Ok(());
    }
    for name in &added {
        batch(link, &format!("DETACH \"{}\"", name.replace('"', "\"\"")))?;
    }
    Err(planted_names_refused(&planted))
}

// Stops are held off the COMMIT and the ROLLBACK, which a stop would cut short, and back on for the rest of the run. A
// COMMIT of a transaction a read left aborted ends it without an error, as the read's own transaction ends outside one.
fn end_own_transaction(link: &Link, ran: &Result<bool, DriverError>) -> Result<(), DriverError> {
    link.hold_stops();
    let ended = match ran {
        Ok(true) => batch(link, "COMMIT").inspect_err(|_| {
            let _ = batch(link, "ROLLBACK");
        }),
        Ok(false) | Err(_) => {
            let _ = batch(link, "ROLLBACK");
            Ok(())
        }
    };
    link.stop_handle().set_stoppable(true);
    ended
}

/// Run a read the app built, every row of it.
pub(crate) fn run_bound(link: &Link, statement: &Statement, events: &mut Events) -> Result<StreamOutcome, DriverError> {
    refuse_more_than_one(link, statement.sql())?;
    let mut outcome = StreamOutcome::default();
    run_statement(
        link,
        statement.sql(),
        statement.params(),
        None,
        None,
        events,
        &mut outcome,
    )?;
    Ok(outcome)
}

/// A generated read kept to `limit` rows, read a chunk at a time off DuckDB's
/// streaming result straight into `events`, so the read stops where the
/// reader stops instead of the whole result being gathered first. One result
/// set, finished `ReadPastLimit` when rows followed the kept ones, and no
/// `RowLimitReached`: the browse sink reads the cut from the finish, as the
/// other engines send it (`Connection::stream_bound`).
pub(crate) fn stream_bound(
    link: &Link,
    statement: &Statement,
    limit: RowLimit,
    events: &mut Events,
) -> Result<StreamOutcome, DriverError> {
    refuse_more_than_one(link, statement.sql())?;
    let mut outcome = StreamOutcome::default();
    let (running, shape) = start(link, statement.sql(), statement.params())?;
    if !events.send(ResultEvent::ResultSetStarted {
        columns: shape.columns(),
    }) {
        outcome.consumer_gone = true;
        return Ok(outcome);
    }
    let keep = limit.get();
    let mut retained = 0u64;
    let mut truncation = Truncation::Complete;
    let mut batch = ResultBatch::new(shape.columns().len());
    'chunks: while let Some(chunk) = next_chunk(&running)? {
        for row in 0..chunk.len() {
            if retained >= keep {
                truncation = Truncation::ReadPastLimit;
                break 'chunks;
            }
            retained += 1;
            outcome.rows += 1;
            if batch.push_row(shape.row(&chunk, row)) && !events.send(ResultEvent::Rows(batch.take())) {
                outcome.consumer_gone = true;
                return Ok(outcome);
            }
        }
        // A chunk's rows show without waiting for the next chunk.
        if !batch.is_empty() && !events.send(ResultEvent::Rows(batch.take())) {
            outcome.consumer_gone = true;
            return Ok(outcome);
        }
    }
    let mut closing = Vec::new();
    if !batch.is_empty() {
        closing.push(ResultEvent::Rows(batch.take()));
    }
    closing.push(ResultEvent::ResultSetFinished {
        retained,
        total_rows: (truncation == Truncation::Complete).then_some(retained),
        truncation,
    });
    for event in closing {
        if !events.send(event) {
            outcome.consumer_gone = true;
            break;
        }
    }
    Ok(outcome)
}

fn run_statement(
    link: &Link,
    sql: &str,
    params: &[BoundParam],
    limit: Option<RowLimit>,
    source: Option<&TracedTable>,
    events: &mut Events,
    outcome: &mut StreamOutcome,
) -> Result<(), DriverError> {
    let (running, mut shape) = start(link, sql, params)?;
    if let Some(source) = source {
        shape.origins = source.origins(&shape.names);
    }
    match command_result(sql, &shape) {
        Some(Command::ChangedRows) => {
            let changed = match next_chunk(&running)? {
                Some(chunk) => shape.rows(&chunk, 0, chunk.len().min(1)).into_iter().next(),
                None => None,
            };
            while next_chunk(&running)?.is_some() {}
            let rows_affected = changed.and_then(|row| row.first().and_then(Value::as_exact_u64));
            outcome.consumer_gone = !events.send(ResultEvent::CommandCompleted { rows_affected });
            Ok(())
        }
        Some(Command::Nothing) => {
            while next_chunk(&running)?.is_some() {}
            outcome.consumer_gone = !events.send(ResultEvent::CommandCompleted { rows_affected: None });
            Ok(())
        }
        None => stream_rows(&running, &shape, limit, events, outcome),
    }
}

/// A statement DuckDB answers with a status rather than rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    /// One BIGINT `Count`: the rows an INSERT, UPDATE, DELETE, MERGE,
    /// COPY or CREATE TABLE AS changed. A plain CREATE answers with the
    /// same column and no row.
    ChangedRows,
    /// One BOOLEAN `Success` and no row: SET, ATTACH, DROP, a
    /// transaction statement and the like.
    Nothing,
}

/// The words a statement that returns rows starts with. A statement of
/// any other kind returns rows only through RETURNING. What CALL and
/// EXECUTE return is the function's or the prepared statement's, which
/// may be a `Count` or `Success` column of its own, so it stays rows.
const QUERY_WORDS: [&str; 14] = [
    "SELECT",
    "CALL",
    "EXECUTE",
    "VALUES",
    "FROM",
    "TABLE",
    "SHOW",
    "DESCRIBE",
    "DESC",
    "SUMMARIZE",
    "EXPLAIN",
    "PIVOT",
    "UNPIVOT",
    "PRAGMA",
];

/// What DuckDB's statement return type would say, read from the
/// columns it bound and the statement's words, since the duckdb crate
/// does not expose the return type itself.
fn command_result(sql: &str, shape: &Shape) -> Option<Command> {
    let queries = main_verb(sql).is_none_or(|verb| QUERY_WORDS.contains(&verb.as_str()));
    if queries || words(sql).iter().any(|word| word == "RETURNING") || shape.names.len() != 1 {
        return None;
    }
    match (shape.names[0].as_str(), &shape.types[0]) {
        ("Count", DuckType::Integer { .. }) => Some(Command::ChangedRows),
        ("Success", DuckType::Boolean) => Some(Command::Nothing),
        _ => None,
    }
}

fn stream_rows(
    running: &duckdb::Statement<'_>,
    shape: &Shape,
    limit: Option<RowLimit>,
    events: &mut Events,
    outcome: &mut StreamOutcome,
) -> Result<(), DriverError> {
    if !events.send(ResultEvent::ResultSetStarted {
        columns: shape.columns(),
    }) {
        outcome.consumer_gone = true;
        return Ok(());
    }
    let keep = limit.map_or(u64::MAX, RowLimit::get);
    let mut retained = 0u64;
    let mut truncation = Truncation::Complete;
    let mut batch = ResultBatch::new(shape.columns().len());
    'chunks: while let Some(chunk) = next_chunk(running)? {
        for row in 0..chunk.len() {
            if retained >= keep {
                truncation = Truncation::ReadPastLimit;
                break 'chunks;
            }
            retained += 1;
            outcome.rows += 1;
            if batch.push_row(shape.row(&chunk, row)) && !events.send(ResultEvent::Rows(batch.take())) {
                outcome.consumer_gone = true;
                return Ok(());
            }
        }
        // A chunk's rows show without waiting for the next chunk.
        if !batch.is_empty() && !events.send(ResultEvent::Rows(batch.take())) {
            outcome.consumer_gone = true;
            return Ok(());
        }
    }
    let mut closing = Vec::new();
    if !batch.is_empty() {
        closing.push(ResultEvent::Rows(batch.take()));
    }
    if truncation == Truncation::ReadPastLimit {
        closing.push(ResultEvent::RowLimitReached { retained });
    }
    closing.push(ResultEvent::ResultSetFinished {
        retained,
        total_rows: (truncation == Truncation::Complete).then_some(retained),
        truncation,
    });
    for event in closing {
        if !events.send(event) {
            outcome.consumer_gone = true;
            break;
        }
    }
    Ok(())
}

/// Whether the statement changes rows and returns no rows of its own,
/// so its one value is the number it changed.
pub(crate) fn changes_rows(sql: &str) -> bool {
    let changes = matches!(
        main_verb(sql).as_deref(),
        Some("INSERT" | "UPDATE" | "DELETE" | "MERGE" | "COPY" | "UPSERT")
    );
    changes && !words(sql).iter().any(|word| word == "RETURNING")
}

/// The statement's own verb, upper case: its first word, or past a WITH
/// clause the first word outside its parentheses that starts a
/// statement, as in `WITH src AS (...) INSERT INTO ...`.
fn main_verb(sql: &str) -> Option<String> {
    const VERBS: [&str; 15] = [
        "SELECT",
        "INSERT",
        "UPDATE",
        "DELETE",
        "MERGE",
        "UPSERT",
        "VALUES",
        "FROM",
        "TABLE",
        "PIVOT",
        "UNPIVOT",
        "SUMMARIZE",
        "DESCRIBE",
        "SHOW",
        "EXPLAIN",
    ];
    let grammar = SqlGrammar::DuckDb;
    let plan = ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar));
    let mut depth = 0usize;
    let mut code = plan.tokens(0..sql.len()).filter(|token| !token.kind.is_trivia());
    let first = code.next()?;
    let word = |range: std::ops::Range<usize>| sql.get(range).map(str::to_ascii_uppercase);
    let first_word = match first.kind {
        ScriptTokenKind::Word => word(first.range)?,
        ScriptTokenKind::OpenParen => return Some("SELECT".to_owned()),
        _ => return None,
    };
    if first_word != "WITH" {
        return Some(first_word);
    }
    // A CTE may be named `update`, but its name follows WITH, RECURSIVE
    // or a comma, while the statement follows the last body's `)`.
    let mut after_body = false;
    for token in code {
        match token.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen => {
                depth = depth.saturating_sub(1);
                after_body = depth == 0;
                continue;
            }
            ScriptTokenKind::Word if depth == 0 && after_body => {
                let candidate = word(token.range)?;
                if VERBS.contains(&candidate.as_str()) {
                    return Some(candidate);
                }
            }
            _ => {}
        }
        if depth == 0 {
            after_body = false;
        }
    }
    None
}

/// Whether a statement of `sql` begins, ends or replaces a transaction.
/// A streamed read's own read-only transaction holds only while the
/// user's SQL leaves it alone.
pub(crate) fn controls_transaction(sql: &str) -> bool {
    split_statements(sql).into_iter().any(|statement| {
        words(statement).first().is_some_and(|first| {
            matches!(
                first.as_str(),
                "BEGIN" | "START" | "COMMIT" | "END" | "ROLLBACK" | "ABORT"
            )
        })
    })
}

/// Where a transaction statement that ran leaves the session.
fn transaction_after(statement: &str) -> Option<TransactionState> {
    match words(statement).first()?.as_str() {
        "BEGIN" | "START" => Some(TransactionState::InTransaction),
        "COMMIT" | "END" | "ROLLBACK" | "ABORT" => Some(TransactionState::Idle),
        _ => None,
    }
}

/// The words an ATTACH may carry before its path.
const ATTACH_WORDS: [&str; 6] = ["DATABASE", "IF", "NOT", "EXISTS", "OR", "REPLACE"];

/// Where the path an ATTACH statement names stands, which only an alias or
/// the options may follow. DuckDB 2.0 takes an expression there: a
/// parenthesis right after a word is a call's or a type's, and the options
/// are a last group of their own.
fn attach_path(statement: &str) -> Option<Range<usize>> {
    let grammar = SqlGrammar::DuckDb;
    let plan = ScriptPlan::build(statement, grammar, LexicalSettings::default_for(grammar));
    let tokens: Vec<ScriptToken> = plan
        .tokens(0..statement.len())
        .filter(|token| !token.kind.is_trivia() && token.kind != ScriptTokenKind::Semicolon)
        .collect();
    let word = |token: &ScriptToken, words: &[&str]| {
        token.kind == ScriptTokenKind::Word
            && statement
                .get(token.range.clone())
                .is_some_and(|text| words.iter().any(|word| text.eq_ignore_ascii_case(word)))
    };
    if !word(tokens.first()?, &["ATTACH"]) {
        return None;
    }
    let first = 1 + tokens.get(1..)?.iter().position(|token| !word(token, &ATTACH_WORDS))?;
    let start = tokens.get(first)?.range.start;
    let mut depth = 0usize;
    let mut end = statement.len();
    for (index, token) in tokens.iter().enumerate().skip(first) {
        match token.kind {
            ScriptTokenKind::OpenParen => {
                let glued = index > first
                    && tokens.get(index - 1).is_some_and(|before| {
                        before.kind == ScriptTokenKind::Word && before.range.end == token.range.start
                    });
                if depth == 0 && index > first && !glued && closes_last(&tokens, index) {
                    end = token.range.start;
                    break;
                }
                depth += 1;
            }
            ScriptTokenKind::CloseParen => depth = depth.saturating_sub(1),
            _ if depth == 0 && index > first && word(token, &["AS"]) => {
                end = token.range.start;
                break;
            }
            _ => {}
        }
    }
    let path = statement.get(start..end)?.trim_end();
    Some(start..start + path.len())
}

/// Whether the group the parenthesis at `open` starts is the last thing
/// in the statement.
fn closes_last(tokens: &[ScriptToken], open: usize) -> bool {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            ScriptTokenKind::OpenParen => depth += 1,
            ScriptTokenKind::CloseParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1 == tokens.len();
                }
            }
            _ => {}
        }
    }
    false
}

/// The files an ATTACH may open. DuckDB evaluates the path and opens its
/// text, so escapes, continued strings and expressions, a BLOB's or a
/// number's included, read as DuckDB reads them, then it is expanded the
/// way DuckDB opens it. Both readings of a `name:` prefix are kept, since
/// a TYPE option leaves it in the name.
///
/// A path that does not evaluate refuses the ATTACH: a misread boundary
/// would otherwise let DuckDB open a file nothing checked.
fn attach_targets(link: &Link, statement: &str, path: Range<usize>) -> Result<Vec<AttachTarget>, DriverError> {
    // DuckDB turns some non-ASCII spaces into spaces before it reads the
    // ATTACH, as far as its own reading of quotes goes, and starts again
    // in the query below. So the path goes in as DuckDB reads it there.
    let mut literal = String::new();
    let mut at = path.start;
    for space in blanked_spaces(statement)
        .into_iter()
        .filter(|space| path.start <= space.start && space.end <= path.end)
    {
        literal.push_str(statement.get(at..space.start).unwrap_or_default());
        literal.push(' ');
        at = space.end;
    }
    literal.push_str(statement.get(at..path.end).unwrap_or_default());
    // The path stands on lines of its own, so a comment after it hides
    // nothing.
    let head = "SELECT system.main.current_setting('home_directory'), CAST(path AS VARCHAR) FROM (SELECT\n";
    let query = format!("{head}{literal}\n) AS attach_path(path)");
    // `query_row` runs every statement of its text, and the pass must
    // leave the path as it is.
    let in_path = head.len()..head.len() + literal.len();
    let reads_alike = one_statement(&query)
        && blanked_spaces(&query)
            .iter()
            .all(|space| space.end <= in_path.start || space.start >= in_path.end);
    if !reads_alike {
        return Err(DriverError::server("the ATTACH path does not read as one value"));
    }
    let read = link.connection.query_row(&query, [], |row| {
        Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?))
    });
    let (home, path) = match read.map_err(map_error)? {
        (home, Some(path)) => (home, path),
        // DuckDB refuses a NULL path itself.
        (_, None) => return Ok(Vec::new()),
    };
    let home = home
        .filter(|home| !home.is_empty())
        .map(OsString::from)
        .or_else(|| std::env::var_os("HOME"));
    let mut readings = vec![path.as_str()];
    if let Some(prefixed) = extension_prefix(&path) {
        readings.push(path.get(prefixed.len() + 1..).unwrap_or_default());
    }
    Ok(readings
        .into_iter()
        .filter(|path| !path.is_empty() && !path.starts_with(":memory:"))
        .map(|path| {
            let asked = expand_path(path, home.as_deref());
            AttachTarget {
                opened: resolved_like_duckdb(asked.clone()),
                asked,
            }
        })
        .collect())
}

/// The path as DuckDB opens it: made absolute, each part that is there
/// resolved with its links, and `..` taken by its text past one that is
/// not, so `d/missing/../a.duckdb` is `d/a.duckdb` and `link/../a.duckdb`
/// is beside where the link points.
fn resolved_like_duckdb(path: PathBuf) -> PathBuf {
    use std::path::Component;
    let absolute = match path.is_absolute() {
        true => path,
        false => std::env::current_dir().map_or(path.clone(), |directory| directory.join(&path)),
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => {
                resolved.push(other);
                if let Ok(canonical) = std::fs::canonicalize(&resolved) {
                    resolved = canonical;
                }
            }
        }
    }
    resolved
}

/// Whether an ATTACH asks for a HIDDEN database, which DuckDB leaves out
/// of `duckdb_databases()`. Its options are the parenthesis after the
/// path, each a name, quoted or not, and an optional value; measured on
/// DuckDB 1.5, `HIDDEN false` attaches a listed database.
fn attach_hides(statement: &str) -> bool {
    let grammar = SqlGrammar::DuckDb;
    let plan = ScriptPlan::build(statement, grammar, LexicalSettings::default_for(grammar));
    let tokens: Vec<(ScriptTokenKind, &str)> = plan
        .tokens(0..statement.len())
        .filter(|token| !token.kind.is_trivia())
        .map(|token| (token.kind, statement.get(token.range).unwrap_or_default()))
        .collect();
    let mut depth = 0usize;
    let mut option_starts = false;
    for (index, &(kind, text)) in tokens.iter().enumerate() {
        let is_option_name = option_starts;
        option_starts = false;
        match kind {
            ScriptTokenKind::OpenParen => {
                depth += 1;
                option_starts = depth == 1;
            }
            ScriptTokenKind::CloseParen => depth = depth.saturating_sub(1),
            ScriptTokenKind::Punct if depth == 1 && text == "," => option_starts = true,
            ScriptTokenKind::Word | ScriptTokenKind::QuotedIdentifier if is_option_name => {
                let name = text
                    .strip_prefix('"')
                    .and_then(|name| name.strip_suffix('"'))
                    .unwrap_or(text);
                let turned_off = tokens.get(index + 1).is_some_and(|&(kind, value)| {
                    let value = match kind {
                        ScriptTokenKind::StringLiteral => value.trim_matches('\''),
                        _ => value,
                    };
                    value.eq_ignore_ascii_case("false") || value == "0"
                });
                if name.eq_ignore_ascii_case("hidden") && !turned_off {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// A `name:` before the path, which DuckDB reads as the engine that
/// opens it: at least two letters, digits or underscores, not a URL.
fn extension_prefix(path: &str) -> Option<&str> {
    let colon = path.find(':').filter(|colon| *colon >= 2)?;
    let prefix = path.get(..colon)?;
    let is_url = path.get(colon..colon + 3) == Some("://");
    let is_name = prefix.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    (is_name && !is_url).then_some(prefix)
}

/// The path as DuckDB's file system opens it: a leading `~` is the home
/// directory, and a `file:` URL is the path it holds.
fn expand_path(path: &str, home: Option<&OsStr>) -> PathBuf {
    if let Some(rest) = path.strip_prefix('~') {
        let mut expanded = home.map(OsString::from).unwrap_or_default();
        expanded.push(rest);
        return PathBuf::from(expanded);
    }
    let url_offset = match path.strip_prefix("file:/") {
        None => 0,
        Some(rest) if !rest.starts_with('/') => 5,
        Some(rest) if rest.starts_with("//") => 7,
        Some(rest) if rest.get(1..).is_some_and(|host| host.starts_with("localhost/")) => 16,
        Some(_) => 0,
    };
    PathBuf::from(path.get(url_offset..).unwrap_or(path))
}

/// Whether DuckDB reads `sql`, sent whole, as one statement with nothing
/// left open. With no `;` the lexer reads it as DuckDB does in one call.
fn one_statement(sql: &str) -> bool {
    let grammar = SqlGrammar::DuckDb;
    let plan = ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar));
    plan.diagnostics().is_empty()
        && !plan
            .tokens(0..sql.len())
            .any(|token| token.kind == ScriptTokenKind::Semicolon)
}

/// The words of `sql`, upper case, past comments and outside strings
/// and quoted names.
fn words(sql: &str) -> Vec<String> {
    let grammar = SqlGrammar::DuckDb;
    let plan = ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar));
    plan.tokens(0..sql.len())
        .filter(|token| token.kind == ScriptTokenKind::Word)
        .filter_map(|token| sql.get(token.range))
        .map(str::to_ascii_uppercase)
        .collect()
}

/// The statements of a script, split where DuckDB's parser ends one.
///
/// An unterminated string, identifier or block comment runs to the end
/// of the text, and the statement it opens or continues goes to DuckDB as
/// it stands, so the error is DuckDB's own. Cutting an open comment off
/// would run what came before it: `DELETE FROM t /* where ...` would
/// empty the table.
pub(crate) fn split_statements(sql: &str) -> Vec<&str> {
    let grammar = SqlGrammar::DuckDb;
    let plan = ScriptPlan::build(sql, grammar, LexicalSettings::default_for(grammar));
    let open_at = plan
        .diagnostics()
        .iter()
        .map(|ScriptDiagnostic::Unterminated { start, .. }| *start)
        .min();
    let Some(open_at) = open_at else {
        return plan.statements().iter().map(|statement| statement.text(sql)).collect();
    };
    let mut statements = Vec::with_capacity(plan.statements().len());
    let mut tail_start = open_at;
    for statement in plan.statements() {
        if statement.range.start >= open_at {
            break;
        }
        let ended = statement.range.end <= open_at
            && plan
                .tokens(statement.range.end..open_at)
                .any(|token| token.kind == ScriptTokenKind::Semicolon);
        if !ended {
            tail_start = statement.range.start;
            break;
        }
        statements.push(statement.text(sql));
    }
    let tail = sql.get(tail_start..).unwrap_or_default().trim_end();
    if !tail.is_empty() {
        statements.push(tail);
    }
    statements
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_split_as_duckdb_parses_them() {
        assert_eq!(
            split_statements("SELECT 1; SELECT $$a;b$$; /* c; */ SELECT 'd;e'"),
            ["SELECT 1", "SELECT $$a;b$$", "SELECT 'd;e'"]
        );
        assert_eq!(split_statements("SELECT 1; SELECT 'open"), ["SELECT 1", "SELECT 'open"]);
        assert_eq!(split_statements("SELECT 1; /* open"), ["SELECT 1", "/* open"]);
        assert_eq!(
            split_statements("SELECT 1; DELETE FROM t /* WHERE a = 1"),
            ["SELECT 1", "DELETE FROM t /* WHERE a = 1"]
        );
        assert_eq!(
            split_statements("DELETE FROM t -- why;\n/* open"),
            ["DELETE FROM t -- why;\n/* open"]
        );
        assert!(split_statements("  -- only a comment\n").is_empty());
    }

    // DuckDB turns U+200B and U+00A0 into spaces before it lexes, so the E'' string ends at its second quote.
    #[test]
    fn a_space_duckdb_blanks_ends_the_name_before_a_string() {
        assert_eq!(
            split_statements("SELECT varchar\u{200b}E'\\''; DROP TABLE t; --'"),
            ["SELECT varchar\u{200b}E'\\''", "DROP TABLE t"]
        );
        assert_eq!(
            split_statements("/* ' */ SELECT 1; SELECT varchar\u{200b}E'\\''; DROP TABLE t; --'"),
            ["SELECT 1", "SELECT varchar\u{200b}E'\\''", "DROP TABLE t"]
        );
        assert!(controls_transaction(
            "SELECT varchar\u{a0}E'\\''; COMMIT; DROP TABLE t; --'"
        ));
        assert_eq!(main_verb("SELECT\u{a0}1").as_deref(), Some("SELECT"));
        // DuckDB gets each statement without the comment before it, so the quote in it does not count.
        assert_eq!(
            split_statements("/* ' */ SELECT varchar\u{200b}E'\\''; DROP TABLE t; --'"),
            ["SELECT varchar\u{200b}E'\\''", "DROP TABLE t"]
        );
        assert!(controls_transaction(
            "SELECT 1; /* ' */ SELECT varchar\u{200b}E'\\''; COMMIT; --'"
        ));
    }

    #[test]
    fn a_text_is_one_statement_only_without_a_semicolon_or_an_open_construct() {
        assert!(one_statement("SELECT\n'p' || varchar\u{200b}E'x'\n) AS a"));
        assert!(one_statement("SELECT 'a;b' -- c;\n, 1"));
        assert!(!one_statement(
            "SELECT\n'p' || varchar\u{200b}E'\\'') x(path); DROP TABLE t; --'\n) AS a"
        ));
        assert!(!one_statement("SELECT 1;"));
        assert!(!one_statement("SELECT 'open"));
    }

    #[test]
    fn a_cte_named_like_a_verb_is_not_the_statement() {
        assert_eq!(
            main_verb("WITH update AS (SELECT true AS \"Success\") SELECT * FROM update").as_deref(),
            Some("SELECT")
        );
        assert_eq!(
            main_verb("WITH RECURSIVE insert (n) AS (SELECT 1), delete AS MATERIALIZED (SELECT 2) DELETE FROM t")
                .as_deref(),
            Some("DELETE")
        );
        assert_eq!(
            main_verb("WITH src AS (SELECT 1 AS a) INSERT INTO t SELECT a FROM src").as_deref(),
            Some("INSERT")
        );
    }

    #[test]
    fn only_a_row_change_without_returning_reports_a_count() {
        assert!(changes_rows("INSERT INTO t VALUES (1)"));
        assert!(changes_rows("/* why */ update t SET a = 1"));
        assert!(changes_rows("COPY t FROM 'x.csv'"));
        assert!(!changes_rows("DELETE FROM t RETURNING *"));
        assert!(!changes_rows("SELECT 1 AS \"Count\""));
        assert!(!changes_rows("CREATE TABLE t (a INTEGER)"));
        assert!(changes_rows("INSERT INTO t VALUES ('returning')"));
        assert!(changes_rows(
            "WITH src AS (SELECT 1 AS a) INSERT INTO t SELECT a FROM src"
        ));
        assert!(!changes_rows("WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x"));
        assert_eq!(
            main_verb("WITH RECURSIVE r AS (SELECT 1) SELECT * FROM r").as_deref(),
            Some("SELECT")
        );
        assert_eq!(main_verb("(SELECT 1)").as_deref(), Some("SELECT"));
    }

    fn attach_literal(statement: &str) -> Option<&str> {
        statement.get(attach_path(statement)?)
    }

    #[test]
    fn an_attach_path_runs_up_to_its_alias_or_options() {
        assert_eq!(
            attach_literal("ATTACH $db$/srv/b.db$db$ AS b"),
            Some("$db$/srv/b.db$db$")
        );
        assert_eq!(attach_literal(r"ATTACH E'\x2fsrv/c.db'"), Some(r"E'\x2fsrv/c.db'"));
        assert_eq!(
            attach_literal("/* x */ attach database if not exists 'it''s.db' (READ_ONLY)"),
            Some("'it''s.db'")
        );
        assert_eq!(
            attach_literal("ATTACH OR REPLACE U&'d\\0061ta.db' AS d"),
            Some("U&'d\\0061ta.db'")
        );
        assert_eq!(
            attach_literal("ATTACH '/srv/'\n-- more\n'a.db' AS a"),
            Some("'/srv/'\n-- more\n'a.db'")
        );
        assert_eq!(
            attach_literal("ATTACH '/srv/' || ('a.db') AS a"),
            Some("'/srv/' || ('a.db')")
        );
        assert_eq!(
            attach_literal("ATTACH concat('/srv/', 'a.db') (READ_ONLY)"),
            Some("concat('/srv/', 'a.db')")
        );
        assert_eq!(
            attach_literal("ATTACH concat('/srv/', 'a.db')"),
            Some("concat('/srv/', 'a.db')")
        );
        assert_eq!(
            attach_literal("ATTACH '/srv/a.db'::BLOB (READ_ONLY);"),
            Some("'/srv/a.db'::BLOB")
        );
        assert_eq!(attach_literal("ATTACH ('/srv/a.db') AS a"), Some("('/srv/a.db')"));
        assert_eq!(attach_literal("SELECT 'ATTACH x'"), None);
        assert_eq!(attach_literal("DETACH s"), None);
    }

    #[test]
    fn a_path_is_expanded_as_duckdb_opens_it() {
        let home = Some(OsStr::new("/home/ana"));

        assert_eq!(expand_path("~/a.db", home), PathBuf::from("/home/ana/a.db"));
        assert_eq!(expand_path("~a.db", home), PathBuf::from("/home/anaa.db"));
        assert_eq!(expand_path("file:///srv/a.db", home), PathBuf::from("/srv/a.db"));
        assert_eq!(
            expand_path("file://localhost/srv/a.db", home),
            PathBuf::from("/srv/a.db")
        );
        assert_eq!(expand_path("file:/srv/a.db", home), PathBuf::from("/srv/a.db"));
        assert_eq!(
            expand_path("file://host/srv/a.db", home),
            PathBuf::from("file://host/srv/a.db")
        );
        assert_eq!(expand_path("rel/a.db", home), PathBuf::from("rel/a.db"));
    }

    /// Measured against DuckDB 1.5: a missing part is passed by its text,
    /// a link is followed before the `..` after it.
    // Windows makes a symbolic link only in Developer Mode or with an administrator's right.
    #[cfg(unix)]
    #[test]
    fn a_path_is_resolved_as_duckdb_opens_it() {
        let root = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(root.path()).unwrap();
        std::fs::create_dir_all(base.join("srv/sub")).unwrap();
        std::fs::create_dir(base.join("links")).unwrap();
        std::os::unix::fs::symlink(base.join("srv/sub"), base.join("links/sub")).unwrap();

        assert_eq!(
            resolved_like_duckdb(base.join("missing/../held.duckdb")),
            base.join("held.duckdb")
        );
        assert_eq!(
            resolved_like_duckdb(base.join("links/sub/../x.duckdb")),
            base.join("srv/x.duckdb")
        );
        assert_eq!(
            resolved_like_duckdb(base.join("./srv/./a.duckdb")),
            base.join("srv/a.duckdb")
        );
        assert!(resolved_like_duckdb(PathBuf::from("rel.duckdb")).is_absolute());
    }

    /// Measured against DuckDB 1.5: a quoted option name is read as the
    /// bare one, and `false` turns the option off.
    #[test]
    fn a_hidden_attach_is_told_by_its_options() {
        assert!(attach_hides("ATTACH 'a.duckdb' AS a (HIDDEN)"));
        assert!(attach_hides("ATTACH 'a.duckdb' (READ_ONLY, hidden true)"));
        assert!(attach_hides("ATTACH 'a.duckdb' AS a (\"hidden\")"));
        assert!(attach_hides("ATTACH 'a.duckdb' AS a (\"read_only\" false,hidden)"));
        assert!(!attach_hides("ATTACH 'a.duckdb' AS a (HIDDEN false)"));
        assert!(!attach_hides("ATTACH 'a.duckdb' AS a (TYPE duckdb, HIDDEN 0)"));
        assert!(!attach_hides("ATTACH 'a.duckdb' AS a (HIDDEN 'false')"));
        assert!(!attach_hides("ATTACH 'a.duckdb' AS hidden"));
        assert!(!attach_hides("ATTACH 'hidden.duckdb' AS a (READ_ONLY)"));
        assert!(!attach_hides("ATTACH 'a.duckdb' AS a (TYPE hidden)"));
    }

    #[test]
    fn an_engine_prefix_is_a_name_before_a_colon() {
        assert_eq!(extension_prefix("duckdb:/srv/a.db"), Some("duckdb"));
        assert_eq!(extension_prefix("sqlite:a.db"), Some("sqlite"));
        assert_eq!(extension_prefix("s3://bucket/a.db"), None);
        assert_eq!(extension_prefix("c:/a.db"), None);
        assert_eq!(extension_prefix("my file:a.db"), None);
        assert_eq!(extension_prefix("/srv/a.db"), None);
    }

    #[test]
    fn what_a_call_or_an_execute_returns_stays_rows() {
        let count = Shape {
            names: vec!["Count".to_owned()],
            types: vec![DuckType::Integer {
                width: tablepro_core::column::IntegerWidth::W64,
                signed: true,
            }],
            origins: Vec::new(),
        };

        assert_eq!(command_result("EXECUTE q", &count), None);
        assert_eq!(command_result("CALL counted()", &count), None);
        assert_eq!(
            command_result("INSERT INTO t VALUES (1)", &count),
            Some(Command::ChangedRows)
        );
    }

    #[test]
    fn transaction_control_is_found_in_any_statement() {
        assert!(controls_transaction("SELECT 1; COMMIT; DELETE FROM t"));
        assert!(controls_transaction("/* x */ begin transaction"));
        assert!(controls_transaction("SELECT 1; ABORT"));
        assert!(!controls_transaction("SELECT 'COMMIT'; SELECT \"end\" FROM t"));
        assert!(!controls_transaction("WITH x AS (SELECT 1) SELECT * FROM x"));
    }
}
