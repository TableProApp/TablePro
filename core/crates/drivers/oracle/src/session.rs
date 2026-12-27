use std::sync::Arc;

use oracledb::{Connection, Cursor, Error, Row, ToDbValue};
use tablepro_core::column::ResultColumn;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};
use tablepro_core::statement::Statement;
use tablepro_core::{DriverError, ResultBatch, ResultEvent, RowLimit, Truncation, Value};
use tokio::sync::{mpsc, oneshot};

use crate::catalog::column_type;
use crate::column_type::{lob_name, result_column};
use crate::decode::{RegionNames, Zones, decode_row};
use crate::describe::{Described, Description, load_object_types};
use crate::dialect::ROW_NUMBER;
use crate::encode::{Bind, as_binds, encode_params};
use crate::errors::{ends_connection, map_error, map_statement_error};
use crate::server::Version;
use crate::stop::StopGate;

// The server sends this many rows at a time. Large values come inside their rows, so more would hold too much at once.
const ROWS_PER_FETCH: u32 = 100;
const MAX_ROWS_PER_FETCH: u32 = 1_000;

// A connection while a call has it. Everything here blocks.
pub(crate) struct Session<'a> {
    client: &'a Connection,
    gate: &'a StopGate,
    regions: &'a RegionNames,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Streamed {
    Finished { rows: u64 },
    ConsumerGone { rows: u64 },
}

impl<'a> Session<'a> {
    pub(crate) fn new(client: &'a Connection, gate: &'a StopGate, regions: &'a RegionNames) -> Self {
        Self { client, gate, regions }
    }

    pub(crate) fn client(&self) -> &Connection {
        self.client
    }

    pub(crate) fn gate(&self) -> &StopGate {
        self.gate
    }

    pub(crate) fn run(&self, sql: &str) -> Result<u64, DriverError> {
        self.run_with(sql, &[])
    }

    pub(crate) fn run_with(&self, sql: &str, binds: &[&dyn ToDbValue]) -> Result<u64, DriverError> {
        let outcome = self.client.execute(sql, binds);
        self.answer(outcome.map_err(|error| map_statement_error(&error, sql)))
            .map(|done| done.rows_affected())
    }

    pub(crate) fn execute(&self, statement: &Statement) -> Result<u64, DriverError> {
        let params = encode_params(statement.params())?;
        self.run_with(statement.sql(), &as_binds(&params))
    }

    pub(crate) fn version(&self) -> Result<Version, DriverError> {
        let version = self.client.version().map_err(|error| map_error(&error))?;
        let part = |part: usize| u32::try_from(part).unwrap_or(u32::MAX);
        Ok(Version {
            major: part(version.0),
            minor: part(version.1),
            patch: part(version.2),
            component: part(version.3),
            platform: part(version.4),
        })
    }

    // Runs many rows of one statement in one round trip. The server stops at the first it refuses.
    pub(crate) fn execute_many(&self, sql: &str, rows: &[&Statement]) -> Result<u64, DriverError> {
        let params = rows
            .iter()
            .map(|row| encode_params(row.params()))
            .collect::<Result<Vec<_>, _>>()?;
        let binds: Vec<Vec<&dyn ToDbValue>> = params.iter().map(|row| as_binds(row)).collect();
        let binds: Vec<&[&dyn ToDbValue]> = binds.iter().map(Vec::as_slice).collect();
        let outcome = self.client.execute_batch(sql, binds.as_slice());
        self.answer(outcome.map_err(|error| map_statement_error(&error, sql)))
            .map(|done| done.rows_affected())
    }

    pub(crate) fn query(&self, sql: &str, binds: &[&dyn ToDbValue], first: u64) -> Result<Cursor, DriverError> {
        self.query_by(sql, binds, first, ROWS_PER_FETCH)
    }

    fn query_by(&self, sql: &str, binds: &[&dyn ToDbValue], first: u64, fetch: u32) -> Result<Cursor, DriverError> {
        let first = u32::try_from(first.clamp(1, u64::from(MAX_ROWS_PER_FETCH))).unwrap_or(ROWS_PER_FETCH);
        let binds = by_occurrence(sql, binds);
        let outcome = self
            .client
            .statement(sql)
            .and_then(|builder| {
                builder
                    .prefetch_rows(first.next_multiple_of(ROWS_PER_FETCH))
                    .fetch_array_size(fetch)
                    .build()
            })
            .and_then(|statement| statement.query(&binds));
        self.answer(outcome.map_err(|error| map_statement_error(&error, sql)))
    }

    // A read whose columns may hold anything, with the rows wanted first.
    pub(crate) fn open_query(&self, sql: &str, binds: &[&dyn ToDbValue], first: u64) -> Result<OpenRead, DriverError> {
        self.open(sql, binds, Some(first))
    }

    // A read of everything, a fetch at a time.
    pub(crate) fn open_export(&self, sql: &str, binds: &[&dyn ToDbValue]) -> Result<OpenRead, DriverError> {
        self.open(sql, binds, None)
    }

    fn open(&self, sql: &str, binds: &[&dyn ToDbValue], first: Option<u64>) -> Result<OpenRead, DriverError> {
        let described = match Described::read(self, sql)? {
            Description::Columns(described) => Some(described),
            Description::Unknown => None,
            Description::NotRead => {
                load_object_types(self, sql)?;
                None
            }
        };
        let fetch = match &described {
            Some(described) if !described.holds_large_values() => MAX_ROWS_PER_FETCH,
            _ => ROWS_PER_FETCH,
        };
        if let Some(described) = &described {
            described.load_object_types(self)?;
        }
        let lobs = described.as_ref().map(Described::lobs).unwrap_or_default();
        let readable = described.and_then(|described| described.readable(sql));
        let (sql, texts) = match &readable {
            Some(readable) => (readable.sql.as_str(), readable.texts.clone()),
            None => (sql, Vec::new()),
        };
        Ok(OpenRead {
            cursor: self.query_by(sql, binds, first.unwrap_or(u64::from(fetch)), fetch)?,
            fetch,
            texts,
            lobs,
        })
    }

    pub(crate) fn load_type(&self, name: &str) -> Result<(), DriverError> {
        self.answer(self.client.get_type(name).map(drop).map_err(|error| map_error(&error)))
    }

    // Every row of a query about the catalogue.
    pub(crate) fn rows(&self, sql: &str, binds: &[Bind]) -> Result<Vec<Vec<Value>>, DriverError> {
        let mut cursor = self.query(sql, &as_binds(binds), u64::from(MAX_ROWS_PER_FETCH))?;
        let zones = self.zones();
        let mut rows = Vec::new();
        while let Some(row) = self.next(&mut cursor, &zones)? {
            rows.push(row);
        }
        Ok(rows)
    }

    // The rows as the crate has them, for what no value says.
    pub(crate) fn each_row(
        &self,
        sql: &str,
        mut read: impl FnMut(&mut Row) -> Result<(), Error>,
    ) -> Result<(), DriverError> {
        let mut cursor = self.query_by(sql, &[], u64::from(MAX_ROWS_PER_FETCH), MAX_ROWS_PER_FETCH)?;
        while let Some(row) = self.next_row(&mut cursor)? {
            let mut row = row;
            read(&mut row).map_err(|error| map_error(&error))?;
        }
        Ok(())
    }

    fn zones(&self) -> Zones<'_> {
        Zones::new(self, self.regions)
    }

    pub(crate) fn count(&self, statement: &Statement) -> Result<u64, DriverError> {
        let params = encode_params(statement.params())?;
        let rows = self.rows(statement.sql(), &params)?;
        match rows.first().and_then(|row| row.first()) {
            Some(value) => value
                .as_exact_u64()
                .ok_or_else(|| DriverError::Protocol(format!("the count returned {value:?}"))),
            None => Err(DriverError::Protocol("the count returned no row".to_owned())),
        }
    }

    pub(crate) fn commit(&self) -> Result<(), DriverError> {
        self.committing(|| self.answer(self.client.commit().map_err(|error| map_error(&error))))
    }

    // `send` sends a COMMIT. One whose answer never came may have been carried out.
    pub(crate) fn committing<T>(&self, send: impl FnOnce() -> Result<T, DriverError>) -> Result<T, DriverError> {
        self.gate.set_committing(true);
        let sent = send();
        self.gate.set_committing(false);
        sent.map_err(|error| match ends_connection(&error) {
            true => commit_unknown(error),
            false => error,
        })
    }

    // A break sent for the statement before may end the first try.
    pub(crate) fn roll_back(&self) -> Result<(), DriverError> {
        match self.roll_back_once() {
            Err(DriverError::Cancelled) => self.roll_back_once(),
            outcome => outcome,
        }
    }

    fn roll_back_once(&self) -> Result<(), DriverError> {
        self.answer(self.client.rollback().map_err(|error| map_error(&error)))
    }

    // Lets a break that found nothing to stop end a call that does nothing.
    pub(crate) fn settle(&self) -> Result<(), DriverError> {
        if !self.gate.is_unanswered() {
            return Ok(());
        }
        match self.answer(self.client.ping().map_err(|error| map_error(&error))) {
            Ok(()) => {
                self.gate.answered();
                Ok(())
            }
            Err(DriverError::Cancelled) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn drain(&self, read: &mut OpenRead) -> Result<(), DriverError> {
        while self.next_row(&mut read.cursor)?.is_some() {}
        Ok(())
    }

    fn next(&self, cursor: &mut Cursor, zones: &Zones<'_>) -> Result<Option<Vec<Value>>, DriverError> {
        let Some(mut row) = self.next_row(cursor)? else {
            return Ok(None);
        };
        let values = decode_row(&mut row, zones);
        zones.take_failure().map_or(Ok(Some(values)), Err)
    }

    fn next_row(&self, cursor: &mut Cursor) -> Result<Option<Row>, DriverError> {
        cursor
            .next()
            .map(|row| self.answer(row.map_err(|error| map_error(&error))))
            .transpose()
    }

    fn answer<T>(&self, outcome: Result<T, DriverError>) -> Result<T, DriverError> {
        if matches!(outcome, Err(DriverError::Cancelled)) {
            self.gate.answered();
        }
        outcome
    }

    // Sends one result set, up to the limit, and reads one row more to know whether it was cut.
    pub(crate) fn stream(
        &self,
        read: &mut OpenRead,
        limit: Option<RowLimit>,
        events: &Events,
    ) -> Result<Streamed, DriverError> {
        let columns = read.columns();
        let shown = columns.len();
        let fetch = u64::from(read.fetch);
        let cursor = &mut read.cursor;
        let mut batch = ResultBatch::new(columns.len());
        let mut rows = 0;
        if !events.send(ResultEvent::ResultSetStarted { columns }) {
            return Ok(Streamed::ConsumerGone { rows });
        }
        let keep = limit.map_or(u64::MAX, RowLimit::get);
        let mut truncation = Truncation::Complete;
        let zones = self.zones();
        while let Some(mut row) = self.next(cursor, &zones)? {
            row.truncate(shown);
            if rows >= keep {
                truncation = Truncation::ReadPastLimit;
                break;
            }
            rows += 1;
            // The next row may wait for the server, so what one fetch brought is shown first.
            let fetched = rows.is_multiple_of(fetch);
            if (batch.push_row(row) || fetched) && !events.send(ResultEvent::Rows(batch.take())) {
                return Ok(Streamed::ConsumerGone { rows });
            }
        }
        let cut = truncation == Truncation::ReadPastLimit;
        let closing = [
            (!batch.is_empty()).then(|| ResultEvent::Rows(batch.take())),
            cut.then_some(ResultEvent::RowLimitReached { retained: rows }),
            Some(ResultEvent::ResultSetFinished {
                retained: rows,
                total_rows: (!cut).then_some(rows),
                truncation,
            }),
        ];
        match closing.into_iter().flatten().all(|event| events.send(event)) {
            true => Ok(Streamed::Finished { rows }),
            false => Ok(Streamed::ConsumerGone { rows }),
        }
    }
}

pub(crate) fn commit_unknown(error: DriverError) -> DriverError {
    DriverError::CommitOutcomeUnknown {
        token: None,
        source: Box::new(error),
    }
}

// The crate takes a value for each marker in the text, and a paging condition writes one twice. By name it takes one
// for both, and then sends the values after it under the wrong types.
fn by_occurrence<'b>(sql: &str, binds: &[&'b dyn ToDbValue]) -> Vec<&'b dyn ToDbValue> {
    markers(sql)
        .into_iter()
        .filter_map(|number| binds.get(number.checked_sub(1)?).copied())
        .collect()
}

// The numbers of the `:1` markers, which stand in no string, quoted name or comment.
fn markers(sql: &str) -> Vec<usize> {
    if !sql.contains(':') {
        return Vec::new();
    }
    let plan = ScriptPlan::build(
        sql,
        SqlGrammar::Oracle,
        LexicalSettings::default_for(SqlGrammar::Oracle),
    );
    let tokens: Vec<_> = plan.tokens(0..sql.len()).collect();
    tokens
        .windows(2)
        .filter_map(|pair| {
            let [colon, number] = pair else { return None };
            let marked = sql.get(colon.range.clone()) == Some(":") && number.kind == ScriptTokenKind::Number;
            sql.get(number.range.clone()).filter(|_| marked)?.parse().ok()
        })
        .collect()
}

pub(crate) struct OpenRead {
    cursor: Cursor,
    fetch: u32,
    // Columns read as the text of a type the crate has none for.
    texts: Vec<(usize, String)>,
    // Columns whose LOB comes inside the row, which the client calls a LONG.
    lobs: Vec<usize>,
}

impl OpenRead {
    fn columns(&self) -> Arc<[ResultColumn]> {
        let columns = self.cursor.columns();
        let shown = match columns {
            [shown @ .., last] if !shown.is_empty() && last.name() == ROW_NUMBER => shown,
            all => all,
        };
        shown
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let mut column = result_column(column);
                if self.lobs.contains(&index) {
                    column.column_type.name = lob_name(column.column_type.name);
                }
                match self.texts.iter().find(|(text, _)| *text == index) {
                    Some((_, name)) => ResultColumn::new(column.name, column_type(name)),
                    None => column,
                }
            })
            .collect()
    }
}

// An event, and what says that the sink took it.
pub(crate) type Handed = (ResultEvent, oneshot::Sender<()>);

// The way from the thread that reads to the sink. Nothing more is read off the wire until the sink took what came.
pub(crate) struct Events(mpsc::Sender<Handed>);

impl Events {
    pub(crate) fn new(sender: mpsc::Sender<Handed>) -> Self {
        Self(sender)
    }

    // False once nobody reads.
    pub(crate) fn send(&self, event: ResultEvent) -> bool {
        let (taken, taking) = oneshot::channel();
        self.0.blocking_send((event, taken)).is_ok() && taking.blocking_recv().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_written_twice_is_counted_twice() {
        assert_eq!(
            markers("SELECT ':9', \":8\" FROM t WHERE a > :1 OR (a = :1 AND b > :12)"),
            [1, 1, 12]
        );
        assert_eq!(markers("SELECT 'it''s :3' FROM dual"), Vec::<usize>::new());
        assert_eq!(markers("SELECT q'[it's :3]' -- don't :4\nFROM t WHERE a = :1"), [1]);
    }
}
