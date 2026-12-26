use tablepro_core::{
    DriverError, ErrorCategory, ReadEmitter, ResultEvent, ResultSink, RowLimit, RunOptions, UserSql, deadline_elapsed,
};
use tablepro_sqlite_dialect::{PendingColumns, first_word, reports_changes, split_statements};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::check::{Require, check};
use crate::cursor_reader::CursorEntry;
use crate::errors::transaction_ended;
use crate::hrana::{Batch, Condition, Step, Stmt};
use crate::result_stream::pending;
use crate::stream::HranaStream;

/// The step that runs the statement, and the one that runs only outside
/// a transaction, which is how the answer says where the statement left
/// it.
const STATEMENT: usize = 0;
const AUTOCOMMIT: usize = 1;

/// The stream an editor session runs on, and what it holds that the next
/// run expects to find.
pub(crate) struct SessionStream {
    pub stream: HranaStream,
    pub in_transaction: bool,
    // Whether the last run left a transaction open, which the server may
    // have ended for another writer since. The next statement was written
    // to be part of it, so it must not run without it.
    left_open: bool,
    // A PRAGMA that set something holds for its stream alone.
    configured: bool,
}

impl SessionStream {
    pub(crate) fn new(stream: HranaStream) -> Self {
        Self {
            stream,
            in_transaction: false,
            left_open: false,
            configured: false,
        }
    }

    pub(crate) fn holds_state(&self) -> bool {
        self.stream.is_open() && (self.in_transaction || self.left_open || self.configured)
    }

    /// A stream cut off half way is over, with everything on it: the
    /// server rolled its transaction back.
    pub(crate) fn settle(&mut self) {
        if !self.stream.is_open() {
            self.in_transaction = false;
            self.left_open = false;
            self.configured = false;
        }
    }
}

/// Why a run stopped before its statements did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interrupt {
    Cancelled,
    DeadlineElapsed,
}

pub(crate) struct Stop {
    pub cancel: CancellationToken,
    pub shutdown: CancellationToken,
    pub deadline: Option<Instant>,
}

impl Stop {
    async fn triggered(&self) -> Interrupt {
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => Interrupt::Cancelled,
            () = self.shutdown.cancelled() => Interrupt::Cancelled,
            () = deadline_elapsed(self.deadline) => Interrupt::DeadlineElapsed,
        }
    }

    /// `work`, or the stop that came first. The stop is looked at first,
    /// so rows that keep coming cannot hold it off.
    async fn or<T>(&self, work: impl Future<Output = Result<T, DriverError>>) -> Result<T, Halt> {
        tokio::select! {
            biased;
            interrupt = self.triggered() => Err(Halt::Stopped(interrupt)),
            done = work => done.map_err(Halt::from),
        }
    }
}

/// What ended a run before its last statement.
#[derive(Debug)]
pub(crate) enum Halt {
    Stopped(Interrupt),
    /// The server refused a statement.
    Failed(DriverError),
    /// The route failed, and what the session held went with it.
    Lost(DriverError),
}

impl From<DriverError> for Halt {
    fn from(error: DriverError) -> Self {
        match error.category() {
            ErrorCategory::Network | ErrorCategory::ConnectionLost | ErrorCategory::Tls => Self::Lost(error),
            _ => Self::Failed(error),
        }
    }
}

pub(crate) struct EditorRun<'a> {
    pub session: &'a mut SessionStream,
    pub read_only: bool,
    pub stop: Stop,
}

impl EditorRun<'_> {
    /// Run the text's statements in order, up to the first that fails.
    pub(crate) async fn run(
        &mut self,
        sql: &UserSql,
        options: &RunOptions,
        sink: &mut dyn ResultSink,
    ) -> Result<(), Halt> {
        let mut emitter = ReadEmitter::new(sink);
        let mut sets = 0;
        for statement in split_statements(sql.as_str()) {
            let ran = self
                .run_one(statement, options.row_limit, &mut emitter, &mut sets)
                .await;
            self.session.settle();
            if ran.is_err() {
                // Rows read before an error or a stop still go, in a set
                // that gets no end.
                let _ = emitter.flush().await;
            }
            ran?;
        }
        Ok(())
    }

    async fn run_one(
        &mut self,
        statement: &str,
        limit: RowLimit,
        emitter: &mut ReadEmitter<'_>,
        sets: &mut usize,
    ) -> Result<(), Halt> {
        let Self {
            session,
            read_only,
            stop,
        } = self;
        let holds_state = session.holds_state();
        if *read_only {
            stop.or(check(&mut session.stream, statement, Require::ReadOnly))
                .await?;
        } else if holds_state {
            stop.or(check(&mut session.stream, statement, Require::Readable))
                .await?;
        }
        let endpoint = session.stream.endpoint().clone();
        let left_open = session.left_open;
        let step = Step::new(Stmt::query(statement));
        let batch = Batch {
            steps: vec![
                match left_open {
                    true => step.when(Condition::in_transaction()),
                    false => step,
                },
                Step::new(Stmt::command("SELECT 1")).when(Condition::IsAutocommit),
            ],
        };
        let mut cursor = stop.or(session.stream.cursor(&batch)).await?;
        let mut columns = PendingColumns::default();
        let mut reading = STATEMENT;
        let mut begun = false;
        let mut retained = 0;
        let mut affected = 0;
        let mut autocommit = false;
        let mut failed = None;
        let mut past_limit = false;
        while let Some(entry) = stop.or(cursor.entry()).await? {
            match entry {
                CursorEntry::StepBegin { step, .. } if step == AUTOCOMMIT => {
                    reading = step;
                    autocommit = true;
                }
                CursorEntry::StepBegin { columns: wire, .. } => {
                    begun = true;
                    columns = pending(wire);
                    if !columns.is_empty() {
                        emitter.start(columns.shared()).await?;
                    }
                }
                CursorEntry::Row(_) if reading != STATEMENT || past_limit => {}
                CursorEntry::Row(_) if retained >= limit.get() => {
                    past_limit = true;
                    // Leaving the answer unread stops the statement, and
                    // takes the stream with it. So one whose state is to
                    // stay, and one that writes, is read to its end.
                    if !holds_state && only_reads(&endpoint, statement, stop).await? {
                        break;
                    }
                }
                CursorEntry::Row(row) => {
                    if retained == 0 && !columns.is_resolved() {
                        columns.resolve(&row);
                        let resolved = ResultEvent::ColumnsResolved {
                            set_index: *sets,
                            columns: columns.shared(),
                        };
                        emitter.send(resolved).await?;
                    }
                    emitter.row(row).await?;
                    retained += 1;
                }
                CursorEntry::StepEnd { affected: changed } if reading == STATEMENT => affected = changed,
                CursorEntry::StepEnd { .. } => {}
                CursorEntry::StepError { step, error } if step == STATEMENT => failed = Some(error),
                CursorEntry::StepError { .. } => {}
            }
        }
        session.in_transaction = !autocommit;
        session.left_open = session.in_transaction;
        if let Some(error) = failed {
            return Err(Halt::Failed(error));
        }
        if left_open && !begun {
            return Err(Halt::Failed(transaction_ended()));
        }
        // `PRAGMA foreign_keys(OFF)` sets too, where `PRAGMA table_info(t)`
        // answers with rows.
        session.configured |= first_word(statement).is_some_and(|word| word.eq_ignore_ascii_case("PRAGMA"))
            && (statement.contains('=') || (columns.is_empty() && statement.contains('(')));
        if columns.is_empty() {
            let rows_affected = reports_changes(statement).then_some(affected);
            emitter.send(ResultEvent::CommandCompleted { rows_affected }).await?;
            return Ok(());
        }
        *sets += 1;
        if past_limit {
            emitter.flush().await?;
            emitter.send(ResultEvent::RowLimitReached { retained }).await?;
        }
        emitter.finish_with(past_limit).await?;
        Ok(())
    }
}

/// Whether the statement can be left half read. `WITH` may lead a write,
/// so there the server is asked.
async fn only_reads(
    endpoint: &std::sync::Arc<crate::endpoint::LibsqlEndpoint>,
    statement: &str,
    stop: &Stop,
) -> Result<bool, Halt> {
    let word = first_word(statement).unwrap_or_default();
    if ["SELECT", "VALUES", "EXPLAIN"]
        .iter()
        .any(|read| word.eq_ignore_ascii_case(read))
    {
        return Ok(true);
    }
    if !word.eq_ignore_ascii_case("WITH") {
        return Ok(false);
    }
    let mut asking = HranaStream::new(endpoint.clone());
    match stop.or(check(&mut asking, statement, Require::ReadOnly)).await {
        Ok(()) => Ok(true),
        Err(Halt::Failed(_)) => Ok(false),
        Err(halt) => Err(halt),
    }
}
