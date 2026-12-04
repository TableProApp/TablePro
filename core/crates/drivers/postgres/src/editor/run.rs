use std::sync::Arc;
use std::sync::atomic::Ordering;

use futures_util::StreamExt;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptToken};
use tablepro_core::sql_syntax::{SourceTable, SqlGrammar, turns_read_write};
use tablepro_core::{
    DriverError, ReadOnlyRefusal, ResultBatch, ResultEvent, ResultSink, RowLimit, RunEnd, SinkFlow, Truncation, Value,
};
use tokio_postgres::types::{Format, Type};
use tokio_postgres::{Column, Row, RowStream, SimpleQueryMessage, SimpleQueryStream};
use tracing::debug;

use super::cursor_flight::{
    CLOSE, RELEASE_SAVEPOINT, ROLLBACK_TO_SAVEPOINT, SAVEPOINT, correct_position, declare, fetch,
    needs_plain_statement, rebase_position,
};
use super::editor_dispatch::{CursorOwner, Flight, Wrap, fallback, plan};
use super::result_origin::{self, TracedTable, traceable};
use super::session_core::{Lost, SessionCore};
use super::statement_class::{StatementClass, classify};
use super::stop_watch::{Interrupt, StopWatch};
use super::transaction_tracker::{KnownState, Next, PROBE_RELEASE, PROBE_SAVEPOINT, probe_answer};
use crate::cancel::acknowledges_stop;
use crate::catalog::{result_column, text_column};
use crate::codec::{RawCell, TextCell, result_format};
use crate::errors::{map_error, read_only_refusal, sqlstate};

/// What a message is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The driver's own statement: its results and notices are not the
    /// user's data.
    Control,
    /// The driver's own statement around the user's, as the cursor's
    /// DECLARE and the COMMIT that ends it: no rows of its own, but what
    /// the server says while it runs belongs to the user's statement.
    Wrapper,
    User {
        class: StatementClass,
        cursor: bool,
    },
}

pub(crate) struct Run<'a> {
    pub(super) core: &'a mut SessionCore,
    sink: &'a mut dyn ResultSink,
    pub(super) watch: StopWatch,
    limit: RowLimit,
    sink_gone: bool,
    notices_sent: u64,
    notice_limit_reported: bool,
    // Set only while a cursor's FETCH is read, for its RowDescription.
    traced: Option<TracedTable>,
}

/// The result set an exchange is reading.
#[derive(Debug, Default)]
struct ResultSet {
    open: bool,
    retained: u64,
    total: u64,
    batch: ResultBatch,
    limit_reported: bool,
}

impl<'a> Run<'a> {
    pub(crate) fn new(
        core: &'a mut SessionCore,
        sink: &'a mut dyn ResultSink,
        watch: StopWatch,
        limit: RowLimit,
    ) -> Self {
        Self {
            core,
            sink,
            watch,
            limit,
            sink_gone: false,
            notices_sent: 0,
            notice_limit_reported: false,
            traced: None,
        }
    }

    pub(crate) fn stopped(&self) -> bool {
        self.watch.fired().is_some()
    }

    /// Run the script one statement at a time, as psql does, stopping at
    /// the first failure.
    pub(crate) async fn script(&mut self, sql: &str) -> Result<RunEnd, Lost> {
        let mut offset = 0;
        'plans: loop {
            let conforming = self.core.standard_conforming_strings();
            let rest = sql.get(offset..).unwrap_or_default();
            let plan = ScriptPlan::build(
                rest,
                SqlGrammar::PostgreSql,
                LexicalSettings {
                    backslash_escapes: !conforming,
                },
            );
            for statement in plan.statements() {
                if let Some(interrupt) = self.watch.due() {
                    self.watch.fire(interrupt, None);
                }
                if let Some(interrupt) = self.watch.fired() {
                    return Ok(end_after_stop(interrupt, &DriverError::Cancelled));
                }
                let tokens: Vec<ScriptToken> = plan.tokens(statement.range.clone()).collect();
                let class = classify(rest, &tokens);
                self.watch.begin_statement(self.core.statement_timeout());
                if let Some(error) = self.statement(statement.text(rest), class).await? {
                    let before = sql.get(..offset + statement.range.start).unwrap_or_default();
                    let error = rebase_position(error, before.chars().count());
                    return Ok(match self.watch.fired() {
                        Some(interrupt) => end_after_stop(interrupt, &error),
                        None => RunEnd::Failed(error),
                    });
                }
                // A statement that switched standard_conforming_strings
                // changes how the rest of the script reads.
                if self.core.standard_conforming_strings() != conforming {
                    offset += statement.extent.end;
                    continue 'plans;
                }
            }
            return Ok(match self.watch.fired() {
                Some(interrupt) => end_after_stop(interrupt, &DriverError::Cancelled),
                None => RunEnd::Completed,
            });
        }
    }

    async fn statement(&mut self, text: &str, class: StatementClass) -> Result<Option<DriverError>, Lost> {
        // Until its first query the user's transaction can still be made writable, after the SET TRANSACTION READ ONLY
        // the driver sends behind their BEGIN too.
        if self.core.read_only && turns_read_write(text, SqlGrammar::PostgreSql) {
            return Ok(Some(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)));
        }
        match plan(class, self.core.tracker.state(), self.core.read_only) {
            Flight::Refuse(error) => Ok(Some(error)),
            Flight::Simple(wrap) => self.simple(text, class, wrap).await,
            Flight::Cursor(owner) => self.cursor(text, class, owner).await,
        }
    }

    async fn simple(&mut self, text: &str, class: StatementClass, wrap: Wrap) -> Result<Option<DriverError>, Lost> {
        let user = Role::User { class, cursor: false };
        match wrap {
            Wrap::None => {
                let error = self.exchange(text, user).await?;
                self.track(class, error.is_none()).await?;
                Ok(error)
            }
            Wrap::ReadOnlyTransaction => {
                if let Some(error) = self.exchange("START TRANSACTION READ ONLY", Role::Control).await? {
                    return Ok(Some(error));
                }
                let error = self.exchange(text, user).await?;
                // After a failure the COMMIT ends the aborted block as a
                // rollback, so either way the session is idle again.
                self.exchange("COMMIT", Role::Control).await?;
                self.core.tracker.set(KnownState::Idle);
                Ok(error.map(read_only_refusal))
            }
            Wrap::ReadOnlyAfterStart => {
                let error = self.exchange(text, user).await?;
                if error.is_none() {
                    self.exchange("SET TRANSACTION READ ONLY", Role::Control).await?;
                }
                self.track(class, error.is_none()).await?;
                Ok(error)
            }
        }
    }

    // A row source goes through a cursor, so a result larger than the limit stops on the server. It costs two flights,
    // each sent whole and answered in order: the open with the DECLARE, then the FETCH with the end of the cursor.
    async fn cursor(
        &mut self,
        text: &str,
        class: StatementClass,
        owner: CursorOwner,
    ) -> Result<Option<DriverError>, Lost> {
        // With backslash escapes on, the statement the parser reads may not be the one the server ran.
        let traced = traceable(text, owner)
            .filter(|_| self.core.standard_conforming_strings() && !self.stopped() && self.watch.due().is_none());
        let opening = self.open_cursor(text, owner, traced).await?;
        if let Some(error) = opening.opened {
            self.core.discard_notices();
            return Ok(Some(error));
        }
        let declared = opening.declared.map(correct_position);
        if declared
            .as_ref()
            .is_some_and(|error| needs_plain_statement(error) && !self.stopped())
        {
            // The statement raises the same notices again when it goes plain.
            self.core.discard_notices();
            self.abandon_cursor(owner, true).await?;
            return self.simple(text, class, fallback(owner)).await;
        }
        self.forward_notices().await;
        if let Some(error) = declared {
            self.abandon_cursor(owner, false).await?;
            return Ok(Some(error));
        }
        let traced = match opening.trace {
            Some(answers) => self.traced_table(answers).await?,
            None => None,
        };
        self.watch.settle().await;
        if self.stopped() {
            self.abandon_cursor(owner, true).await?;
            return Ok(Some(DriverError::Cancelled));
        }
        self.fetch_rows(owner, traced).await
    }

    // A failed open fails the DECLARE before it plans anything, so no part of the statement runs outside the
    // transaction or savepoint it needs. The origin lookup rides along, after the DECLARE that took the lock it reads.
    async fn open_cursor(
        &mut self,
        text: &str,
        owner: CursorOwner,
        traced: Option<SourceTable>,
    ) -> Result<Opening, Lost> {
        let open = match owner {
            CursorOwner::Driver { read_only: true } => "START TRANSACTION READ ONLY",
            CursorOwner::Driver { read_only: false } => "BEGIN",
            CursorOwner::Savepoint => SAVEPOINT,
        };
        self.watch.settle().await;
        let opening = self.queue(open).await?;
        let declaring = self.queue(&declare(text)).await?;
        let client = &self.core.client;
        let mut flight = std::pin::pin!(async move {
            let trace = async move {
                match traced {
                    Some(statement) => Some(futures_util::join!(
                        client.batch_execute(result_origin::SAVEPOINT),
                        result_origin::lookup(client, statement),
                        client.batch_execute(result_origin::RELEASE_SAVEPOINT),
                    )),
                    None => None,
                }
            };
            futures_util::join!(answer(opening), answer(declaring), trace)
        });
        let (opened, declared, trace) = loop {
            tokio::select! {
                biased;
                answers = &mut flight => break answers,
                interrupt = self.watch.triggered(), if self.watch.fired().is_none() => {
                    let running = Some((Arc::clone(&self.core.endpoint), self.core.cancel_token.clone()));
                    self.watch.fire(interrupt, running);
                }
                () = self.watch.gave_up(), if self.watch.fired().is_some() => return Err(Lost),
            }
        };
        Ok(Opening {
            opened: opened?,
            declared: declared?,
            trace,
        })
    }

    // A lookup that failed is rolled back to its own savepoint, which leaves the cursor's transaction and the user's
    // rows as they were.
    async fn traced_table(&mut self, (saved, found, released): TraceAnswers) -> Result<Option<TracedTable>, Lost> {
        if saved.is_ok() && released.is_err() && !self.stopped() {
            self.exchange(result_origin::ROLLBACK_TO_SAVEPOINT, Role::Control)
                .await?;
        }
        Ok(match (found, released) {
            (Ok(traced), Ok(())) => traced,
            (Ok(_), Err(_)) => None,
            (Err(error), _) => {
                debug!(%error, "the origin lookup of a result failed");
                None
            }
        })
    }

    // The FETCH goes through the extended protocol so each result column comes back binary where the driver decodes
    // it exactly and text otherwise: a numeric column reads as a number, not as the text that sorts "10" before "9".
    // Its describe round trip is why it cannot share the open's flight. COMMIT closes a cursor declared without HOLD
    // and ends a block the FETCH aborted as a rollback, so it needs no answer before it goes; RELEASE leaves a cursor
    // open, so the savepoint's cursor is closed first. Both pipeline behind the FETCH's Execute. The connection reads
    // ahead into the notice queue, so a notice the COMMIT raises can reach the sink before the last rows.
    async fn fetch_rows(
        &mut self,
        owner: CursorOwner,
        traced: Option<TracedTable>,
    ) -> Result<Option<DriverError>, Lost> {
        let opened = self.open_fetch().await?;
        let closing = match owner {
            CursorOwner::Driver { .. } => None,
            CursorOwner::Savepoint => Some(self.queue(CLOSE).await?),
        };
        let ending = match owner {
            CursorOwner::Driver { .. } => self.queue("COMMIT").await?,
            CursorOwner::Savepoint => self.queue(RELEASE_SAVEPOINT).await?,
        };
        self.traced = traced;
        let fetched = match opened {
            Ok(stream) => self.drain_rows(stream).await,
            // The FETCH failed before any row; the cursor's end still runs to undo its transaction or savepoint.
            Err(error) => Ok(Some(error)),
        };
        self.traced = None;
        let fetched = fetched?;
        self.forward_notices().await;
        if let Some(closing) = closing {
            self.drain(closing, Role::Control).await?;
        }
        // Deferred triggers fire at the COMMIT, for the user's statement.
        let ended = self.drain(ending, Role::Wrapper).await?;
        self.forward_notices().await;
        match owner {
            CursorOwner::Driver { .. } => {
                // A cancel that reached the COMMIT before it ran leaves the block open and aborted.
                if ended.is_some() {
                    self.exchange("ROLLBACK", Role::Control).await?;
                }
                self.core.tracker.set(KnownState::Idle);
            }
            CursorOwner::Savepoint if fetched.is_some() => self.core.tracker.set(KnownState::Failed),
            CursorOwner::Savepoint => {}
        }
        Ok(fetched.or(ended))
    }

    /// Undo the cursor's own transaction or savepoint after a failure.
    ///
    /// Inside the user's transaction a statement that really failed still
    /// aborts it, as it would without the row limit; a cursor whose
    /// statement never ran, refused at its DECLARE or stopped before its
    /// FETCH, is rolled back to the savepoint, which also closes it.
    async fn abandon_cursor(&mut self, owner: CursorOwner, never_ran: bool) -> Result<(), Lost> {
        match (owner, never_ran) {
            (CursorOwner::Driver { .. }, _) => {
                self.exchange("ROLLBACK", Role::Control).await?;
                self.core.tracker.set(KnownState::Idle);
            }
            (CursorOwner::Savepoint, true) => {
                self.exchange(ROLLBACK_TO_SAVEPOINT, Role::Control).await?;
                self.exchange(RELEASE_SAVEPOINT, Role::Control).await?;
            }
            (CursorOwner::Savepoint, false) => self.core.tracker.set(KnownState::Failed),
        }
        Ok(())
    }

    async fn track(&mut self, class: StatementClass, succeeded: bool) -> Result<(), Lost> {
        match self.core.tracker.after(class, succeeded) {
            Next::Known(state) => {
                self.core.tracker.set(state);
                Ok(())
            }
            Next::Probe => self.probe().await,
        }
    }

    /// Ask the server where the session stands: SAVEPOINT succeeds only
    /// inside a healthy block, and its two errors name the other states.
    pub(crate) async fn probe(&mut self) -> Result<(), Lost> {
        for _ in 0..2 {
            let error = self.exchange(PROBE_SAVEPOINT, Role::Control).await?;
            match probe_answer(error.as_ref().and_then(sqlstate)) {
                Some(KnownState::InTransaction) => {
                    self.exchange(PROBE_RELEASE, Role::Control).await?;
                    self.core.tracker.set(KnownState::InTransaction);
                    return Ok(());
                }
                Some(state) => {
                    self.core.tracker.set(state);
                    return Ok(());
                }
                // A cancel that landed on the probe itself; ask again.
                None => {}
            }
        }
        Err(Lost)
    }

    /// One of the driver's own statements, its notices dropped.
    pub(super) async fn control(&mut self, sql: &str) -> Result<Option<DriverError>, Lost> {
        self.exchange(sql, Role::Control).await
    }

    /// Send one message and read everything it returns, keeping the first
    /// error. Its notices reach the sink unless it is the driver's own.
    async fn exchange(&mut self, sql: &str, role: Role) -> Result<Option<DriverError>, Lost> {
        let error = self.read(sql, role).await?;
        match role {
            Role::User { .. } | Role::Wrapper => self.forward_notices().await,
            Role::Control => self.core.discard_notices(),
        }
        Ok(error)
    }

    /// An exchange that leaves its notices queued. A stop that fires
    /// meanwhile sends the cancel request and keeps reading, because the
    /// statement's answer, its 57014 or its rows, is still on the wire.
    async fn read(&mut self, sql: &str, role: Role) -> Result<Option<DriverError>, Lost> {
        self.watch.settle().await;
        if self.stopped() && matches!(role, Role::User { .. }) {
            return Ok(Some(DriverError::Cancelled));
        }
        let stream = self.queue(sql).await?;
        self.drain(stream, role).await
    }

    // tokio-postgres writes a message as soon as it is queued, and the server answers in order, so messages queued
    // before any answer is read share one round trip.
    async fn queue(&mut self, sql: &str) -> Result<SimpleQueryStream, Lost> {
        self.core.client.simple_query_raw(sql).await.map_err(|_| Lost)
    }

    async fn drain(&mut self, stream: SimpleQueryStream, role: Role) -> Result<Option<DriverError>, Lost> {
        let mut stream = std::pin::pin!(stream);
        let mut set = ResultSet::default();
        let mut first_error = None;
        loop {
            let next = tokio::select! {
                biased;
                next = stream.next() => next,
                interrupt = self.watch.triggered(), if !self.stopped() => {
                    let running = Some((Arc::clone(&self.core.endpoint), self.core.cancel_token.clone()));
                    self.watch.fire(interrupt, running);
                    continue;
                }
                () = self.watch.gave_up(), if self.stopped() => return Err(Lost),
            };
            match next {
                None => break,
                Some(Ok(message)) => {
                    if let Role::User { class, cursor } = role {
                        self.deliver(message, &mut set, class, cursor).await;
                    }
                }
                // Anything but a server error means the connection itself
                // failed, and the stream will not reach its end.
                Some(Err(error)) if error.as_db_error().is_none() => return Err(Lost),
                Some(Err(error)) => {
                    first_error.get_or_insert_with(|| map_error(&error));
                }
            }
        }
        Ok(first_error)
    }

    async fn deliver(&mut self, message: SimpleQueryMessage, set: &mut ResultSet, class: StatementClass, cursor: bool) {
        match message {
            SimpleQueryMessage::RowDescription(columns) => {
                set.open = true;
                let names: Vec<String> = columns.iter().map(|column| column.name().to_owned()).collect();
                let mut origins = self
                    .traced
                    .take()
                    .map(|traced| traced.origins(&names))
                    .unwrap_or_default()
                    .into_iter();
                let columns = names
                    .iter()
                    .map(|name| text_column(name).with_origin(origins.next().flatten()))
                    .collect();
                // The batch defaults to zero width; the editor learns its columns only here.
                set.batch.set_width(names.len());
                self.send(ResultEvent::ResultSetStarted { columns }).await;
            }
            SimpleQueryMessage::Row(row) => {
                set.total += 1;
                if set.retained < self.limit.get() {
                    let values = (0..row.len())
                        .map(|index| match row.get(index) {
                            Some(text) => Value::Text(text.to_owned()),
                            None => Value::Null,
                        })
                        .collect();
                    let full = set.batch.push_row(values);
                    set.retained += 1;
                    if full {
                        self.flush(set).await;
                    }
                } else if !set.limit_reported {
                    set.limit_reported = true;
                    self.flush(set).await;
                    self.send(ResultEvent::RowLimitReached { retained: set.retained }).await;
                }
            }
            SimpleQueryMessage::CommandComplete(count) => {
                if set.open {
                    self.flush(set).await;
                    let truncated = set.total > set.retained;
                    self.send(ResultEvent::ResultSetFinished {
                        retained: set.retained,
                        // A cursor stops one row past the limit, so how
                        // many rows there were in all is not known.
                        total_rows: (!(cursor && truncated)).then_some(set.total),
                        truncation: truncation(truncated, cursor),
                    })
                    .await;
                    *set = ResultSet::default();
                } else {
                    self.send(ResultEvent::CommandCompleted {
                        rows_affected: class.reports_rows().then_some(count),
                    })
                    .await;
                }
            }
            _ => {}
        }
    }

    // Open the FETCH as a typed query. `result_format` picks text or binary for each column from its description,
    // so a cancel that fires during the describe round trip sends its request while this keeps reading, as a drain
    // does. The cursor is already declared, so the FETCH carries no parameters.
    async fn open_fetch(&mut self) -> Result<Result<RowStream, DriverError>, Lost> {
        self.watch.settle().await;
        let sql = fetch(self.limit);
        let client = &self.core.client;
        let mut flight = std::pin::pin!(client.query_typed_raw_with_formats(
            &sql,
            Vec::<(i32, Type)>::new(),
            |column: &Column| result_format(column.type_()),
        ));
        let opened = loop {
            tokio::select! {
                biased;
                opened = &mut flight => break opened,
                interrupt = self.watch.triggered(), if self.watch.fired().is_none() => {
                    let running = Some((Arc::clone(&self.core.endpoint), self.core.cancel_token.clone()));
                    self.watch.fire(interrupt, running);
                }
                () = self.watch.gave_up(), if self.watch.fired().is_some() => return Err(Lost),
            }
        };
        Ok(opened.map_err(|error| map_error(&error)))
    }

    // Read the FETCH's rows, keeping the first error and stopping on a cancel the same way `drain` does. The columns
    // are known from the describe before any row, so the set opens even when none come back.
    async fn drain_rows(&mut self, stream: RowStream) -> Result<Option<DriverError>, Lost> {
        let mut stream = std::pin::pin!(stream);
        let mut set = ResultSet::default();
        let natives = self.start_set(&mut set, stream.columns()).await;
        let mut first_error = None;
        loop {
            let next = tokio::select! {
                biased;
                next = stream.next() => next,
                interrupt = self.watch.triggered(), if !self.stopped() => {
                    let running = Some((Arc::clone(&self.core.endpoint), self.core.cancel_token.clone()));
                    self.watch.fire(interrupt, running);
                    continue;
                }
                () = self.watch.gave_up(), if self.stopped() => return Err(Lost),
            };
            match next {
                None => break,
                Some(Ok(row)) => {
                    if let Err(error) = self.deliver_row(&mut set, &row, &natives).await {
                        first_error.get_or_insert(error);
                    }
                }
                // Anything but a server error means the connection itself failed.
                Some(Err(error)) if error.as_db_error().is_none() => return Err(Lost),
                Some(Err(error)) => {
                    first_error.get_or_insert_with(|| map_error(&error));
                }
            }
        }
        // An error leaves the set open, as the simple path does when no CommandComplete closes it.
        if first_error.is_none() {
            self.flush(&mut set).await;
            let truncated = set.total > set.retained;
            self.send(ResultEvent::ResultSetFinished {
                retained: set.retained,
                // A cursor stops one row past the limit, so how many rows there were in all is not known.
                total_rows: (!truncated).then_some(set.total),
                truncation: truncation(truncated, true),
            })
            .await;
        }
        Ok(first_error)
    }

    // Start the set from the FETCH's columns, typed from their OIDs, and return which columns came back binary.
    async fn start_set(&mut self, set: &mut ResultSet, columns: &[Column]) -> Vec<bool> {
        set.open = true;
        let names: Vec<String> = columns.iter().map(|column| column.name().to_owned()).collect();
        let mut origins = self
            .traced
            .take()
            .map(|traced| traced.origins(&names))
            .unwrap_or_default()
            .into_iter();
        let started = columns
            .iter()
            .map(|column| result_column(column).with_origin(origins.next().flatten()))
            .collect();
        set.batch.set_width(columns.len());
        self.send(ResultEvent::ResultSetStarted { columns: started }).await;
        columns
            .iter()
            .map(|column| matches!(result_format(column.type_()), Format::Binary))
            .collect()
    }

    async fn deliver_row(&mut self, set: &mut ResultSet, row: &Row, natives: &[bool]) -> Result<(), DriverError> {
        set.total += 1;
        if set.retained < self.limit.get() {
            let full = set.batch.push_row(decode_fetch_row(row, natives)?);
            set.retained += 1;
            if full {
                self.flush(set).await;
            }
        } else if !set.limit_reported {
            set.limit_reported = true;
            self.flush(set).await;
            self.send(ResultEvent::RowLimitReached { retained: set.retained }).await;
        }
        Ok(())
    }

    async fn flush(&mut self, set: &mut ResultSet) {
        if set.batch.is_empty() {
            return;
        }
        let rows = set.batch.take();
        self.send(ResultEvent::Rows(rows)).await;
    }

    async fn send(&mut self, event: ResultEvent) {
        self.forward_notices().await;
        self.accept(event).await;
    }

    async fn accept(&mut self, event: ResultEvent) {
        if self.sink_gone {
            return;
        }
        if self.sink.accept(event).await == SinkFlow::ConsumerGone {
            self.sink_gone = true;
            let running = Some((Arc::clone(&self.core.endpoint), self.core.cancel_token.clone()));
            self.watch.fire(Interrupt::ConsumerGone, running);
        }
    }

    pub(crate) async fn forward_notices(&mut self) {
        // Read first: a drop comes after every notice queued before it.
        let dropped = self.core.notices_dropped();
        while let Some(notice) = self.core.next_notice() {
            self.notices_sent += 1;
            self.accept(ResultEvent::Notice(notice)).await;
        }
        if dropped && !self.notice_limit_reported {
            self.notice_limit_reported = true;
            self.accept(ResultEvent::NoticeLimitReached {
                retained: self.notices_sent,
            })
            .await;
        }
    }
}

struct Opening {
    opened: Option<DriverError>,
    declared: Option<DriverError>,
    trace: Option<TraceAnswers>,
}

type TraceAnswers = (
    Result<(), tokio_postgres::Error>,
    Result<Option<TracedTable>, DriverError>,
    Result<(), tokio_postgres::Error>,
);

/// The values of one FETCH row: each cell read binary where its column came back binary, text otherwise. Neither
/// decoder refuses a type or returns an error, so a cell that will not decode becomes an undecodable value, not a
/// failure of the whole row.
fn decode_fetch_row(row: &Row, natives: &[bool]) -> Result<Vec<Value>, DriverError> {
    (0..row.len())
        .map(|index| {
            let cell = if natives.get(index).copied().unwrap_or(false) {
                row.try_get::<_, RawCell>(index).map(|cell| cell.0)
            } else {
                row.try_get::<_, TextCell>(index).map(|cell| cell.0)
            };
            cell.map_err(|error| map_error(&error))
        })
        .collect()
}

/// The first error of a driver message that returns no rows.
async fn answer(stream: SimpleQueryStream) -> Result<Option<DriverError>, Lost> {
    let mut stream = std::pin::pin!(stream);
    let mut first_error = None;
    while let Some(message) = stream.next().await {
        match message {
            Ok(_) => {}
            Err(error) if error.as_db_error().is_none() => return Err(Lost),
            Err(error) => {
                first_error.get_or_insert_with(|| map_error(&error));
            }
        }
    }
    Ok(first_error)
}

/// Why a set ended where it did. A cursor that stopped at the limit
/// stopped the statement with it: what the statement does per row, a
/// function it calls in its select list included, never happened for the
/// rows past the limit, and that is what the result has to say.
fn truncation(truncated: bool, cursor: bool) -> Truncation {
    match (truncated, cursor) {
        (false, _) => Truncation::Complete,
        (true, true) => Truncation::ServerStopped,
        (true, false) => Truncation::ReadPastLimit,
    }
}

/// How a run that was stopped ends. The server's 57014 is the
/// acknowledgement; any other error was the statement's own.
pub(super) fn end_after_stop(interrupt: Interrupt, error: &DriverError) -> RunEnd {
    match interrupt {
        Interrupt::Cancelled | Interrupt::ConsumerGone => RunEnd::Cancelled,
        Interrupt::DeadlineElapsed => RunEnd::TimedOut {
            server_cancelled: acknowledges_stop(error),
        },
    }
}

impl SessionCore {
    fn standard_conforming_strings(&self) -> bool {
        self.conforming.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::TimeoutPhase;

    use super::*;

    #[test]
    fn a_cursor_cut_at_the_limit_says_the_statement_stopped() {
        assert_eq!(truncation(true, true), Truncation::ServerStopped);
        assert_eq!(truncation(true, false), Truncation::ReadPastLimit);
        assert_eq!(truncation(false, true), Truncation::Complete);
    }

    #[test]
    fn a_stopped_run_ends_by_what_stopped_it() {
        let acknowledged = DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: true,
        };

        assert_eq!(end_after_stop(Interrupt::Cancelled, &acknowledged), RunEnd::Cancelled);
        assert_eq!(
            end_after_stop(Interrupt::ConsumerGone, &DriverError::Cancelled),
            RunEnd::Cancelled
        );
        assert_eq!(
            end_after_stop(Interrupt::DeadlineElapsed, &acknowledged),
            RunEnd::TimedOut { server_cancelled: true }
        );
        assert_eq!(
            end_after_stop(Interrupt::DeadlineElapsed, &DriverError::Cancelled),
            RunEnd::TimedOut {
                server_cancelled: false
            }
        );
    }
}
