use std::sync::Arc;

use tablepro_core::column::ResultColumn;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{BatchErrorPolicy, LexicalSettings, ScriptPlan};
use tablepro_core::{
    DriverError, ResultBatch, ResultEvent, ResultSink, RowLimit, RunEnd, SinkFlow, StopReason, StopRequest,
    TransactionState, Truncation, Value,
};
use tiberius::QueryItem;

use crate::cancel::MssqlStop;
use crate::catalog::{Cells, result_column};
use crate::decode::{decode_row, push_row};
use crate::errors::{ends_connection, map_error};
use crate::in_band_request::{Interrupt, StopPolicy, Watch, conclude, cut_short};
use crate::physical::MssqlClient;
use crate::result_origin::describe;
use crate::transport_io::ReadTally;

/// How a run ended, and whether its connection can take the next one.
#[derive(Debug)]
pub(crate) struct ScriptOutcome {
    pub(crate) end: RunEnd,
    pub(crate) reusable: bool,
}

/// One run of user SQL on an editor session's own connection.
pub(crate) struct EditorRun<'a> {
    pub(crate) client: &'a mut MssqlClient,
    pub(crate) tally: ReadTally,
    pub(crate) request: StopRequest,
    pub(crate) policy: StopPolicy,
    pub(crate) limit: RowLimit,
    pub(crate) sink: &'a mut dyn ResultSink,
    // A describe is a statement too, which a plan setting would plan instead of run.
    pub(crate) describe: bool,
}

/// The result set an exchange is reading.
#[derive(Debug)]
struct OpenSet {
    retained: u64,
    total: u64,
    batch: ResultBatch,
    limit_reported: bool,
}

impl OpenSet {
    fn new(width: usize) -> Self {
        Self {
            retained: 0,
            total: 0,
            batch: ResultBatch::new(width),
            limit_reported: false,
        }
    }
}

/// How one batch ended without failing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BatchEnd {
    Done,
    ConsumerGone,
}

impl EditorRun<'_> {
    /// Run the script one GO batch at a time, as sqlcmd and SSMS do. Each
    /// batch goes as a SQL batch rather than through sp_executesql, so a
    /// USE or a SET in it lasts for the rest of the session.
    pub(crate) async fn script(&mut self, sql: &str) -> Result<ScriptOutcome, DriverError> {
        let plan = ScriptPlan::build(sql, SqlGrammar::MsSql, LexicalSettings::default_for(SqlGrammar::MsSql));
        let batches: Vec<(std::ops::Range<usize>, u32)> = match plan.diagnostics().is_empty() {
            true => plan
                .batches()
                .iter()
                .map(|batch| (batch.range.clone(), batch.repeat.get()))
                .collect(),
            // Text the splitter cannot finish goes to the server whole,
            // so the error is the server's own.
            false => vec![(0..sql.len(), 1)],
        };
        let continue_after_error = plan.batch_error_policy() == BatchErrorPolicy::ContinueNextBatch;
        let mut first_error = None;
        for (range, repeat) in batches {
            let text = sql.get(range).unwrap_or_default().trim();
            if text.is_empty() {
                continue;
            }
            for _ in 0..repeat {
                let watch = Watch::new(self.request.clone(), self.tally.clone(), self.policy);
                let outcome = self.batch(&watch, text).await;
                match outcome {
                    Ok(BatchEnd::Done) => {}
                    Ok(BatchEnd::ConsumerGone) => {
                        cut_short(self.client, &watch, false).await;
                        return Ok(ScriptOutcome {
                            end: RunEnd::Cancelled,
                            reusable: !watch.spoiled(),
                        });
                    }
                    Err(Interrupt::Failed(error)) if ends_connection(&error) => return Err(error),
                    Err(Interrupt::Failed(error)) => {
                        first_error.get_or_insert(error);
                        if !continue_after_error {
                            break;
                        }
                    }
                    Err(Interrupt::Stopped(halt)) => {
                        let stopped = Err::<(), _>(Interrupt::Stopped(halt));
                        let concluded = conclude(self.client, &watch, stopped, &MssqlStop::new(), false).await;
                        return Ok(ScriptOutcome {
                            end: end_after_stop(&self.request, concluded.result.err()),
                            reusable: concluded.reusable,
                        });
                    }
                }
            }
            if first_error.is_some() && !continue_after_error {
                break;
            }
        }
        Ok(ScriptOutcome {
            end: first_error.map_or(RunEnd::Completed, RunEnd::Failed),
            reusable: true,
        })
    }

    // `on`, a plan setting, then the script under it; a setting that did not take leaves the script unsent.
    pub(crate) async fn planned(&mut self, on: &str, sql: &str) -> Result<ScriptOutcome, DriverError> {
        let set = self.script(on).await?;
        if set.end != RunEnd::Completed || !set.reusable {
            return Ok(set);
        }
        self.script(sql).await
    }

    async fn batch(&mut self, watch: &Watch, text: &str) -> Result<BatchEnd, Interrupt> {
        let limit = self.limit.get();
        let mut origins = match self.describe {
            true => describe(self.client, watch, text).await?,
            false => None,
        };
        let sink = &mut *self.sink;
        let mut stream = watch.start(self.client.simple_query(text)).await?;
        let mut open: Option<OpenSet> = None;
        let mut produced = false;
        loop {
            let item = match watch.next(&mut stream).await {
                Ok(Some(item)) => item,
                Ok(None) => break,
                // A server error or a stop ends the response: the rows before it still go, and the set gets no end.
                Err(interrupt) => {
                    if let Some(set) = open.take() {
                        cut(sink, set).await;
                    }
                    return Err(interrupt);
                }
            };
            let flow = match item {
                QueryItem::Metadata(metadata) => {
                    produced = true;
                    if let Some(set) = open.take()
                        && finish(sink, set).await == SinkFlow::ConsumerGone
                    {
                        return Ok(BatchEnd::ConsumerGone);
                    }
                    let columns: Vec<ResultColumn> = metadata.columns().iter().map(result_column).collect();
                    open = Some(OpenSet::new(columns.len()));
                    let columns: Arc<[ResultColumn]> = match origins.take() {
                        Some(origins) => origins.attach(columns),
                        None => columns,
                    }
                    .into();
                    sink.accept(ResultEvent::ResultSetStarted { columns }).await
                }
                QueryItem::Row(row) => match open.as_mut() {
                    Some(set) => keep(sink, set, limit, |batch| push_row(&row, batch)).await,
                    None => SinkFlow::Continue,
                },
            };
            if flow == SinkFlow::ConsumerGone {
                return Ok(BatchEnd::ConsumerGone);
            }
        }
        if let Some(set) = open.take()
            && finish(sink, set).await == SinkFlow::ConsumerGone
        {
            return Ok(BatchEnd::ConsumerGone);
        }
        // TDS reports a statement's row count in a DONE token, which
        // tiberius's batch stream does not hand out.
        if !produced
            && sink.accept(ResultEvent::CommandCompleted { rows_affected: None }).await == SinkFlow::ConsumerGone
        {
            return Ok(BatchEnd::ConsumerGone);
        }
        Ok(BatchEnd::Done)
    }
}

// Past the limit a row is only counted, never decoded, so the total can still be reported.
async fn keep(
    sink: &mut dyn ResultSink,
    set: &mut OpenSet,
    limit: u64,
    push: impl FnOnce(&mut ResultBatch) -> bool,
) -> SinkFlow {
    set.total += 1;
    if set.retained < limit {
        let full = push(&mut set.batch);
        set.retained += 1;
        if !full {
            return SinkFlow::Continue;
        }
        return sink.accept(ResultEvent::Rows(set.batch.take())).await;
    }
    if set.limit_reported {
        return SinkFlow::Continue;
    }
    set.limit_reported = true;
    if !set.batch.is_empty() && sink.accept(ResultEvent::Rows(set.batch.take())).await == SinkFlow::ConsumerGone {
        return SinkFlow::ConsumerGone;
    }
    sink.accept(ResultEvent::RowLimitReached { retained: set.retained })
        .await
}

async fn cut(sink: &mut dyn ResultSink, mut set: OpenSet) {
    if !set.batch.is_empty() {
        sink.accept(ResultEvent::Rows(set.batch.take())).await;
    }
}

async fn finish(sink: &mut dyn ResultSink, mut set: OpenSet) -> SinkFlow {
    if !set.batch.is_empty() && sink.accept(ResultEvent::Rows(set.batch.take())).await == SinkFlow::ConsumerGone {
        return SinkFlow::ConsumerGone;
    }
    sink.accept(ResultEvent::ResultSetFinished {
        retained: set.retained,
        total_rows: Some(set.total),
        truncation: match set.total > set.retained {
            true => Truncation::ReadPastLimit,
            false => Truncation::Complete,
        },
    })
    .await
}

/// How a stopped run ends: as its reason, and as a server-side stop
/// only where the server confirmed it.
fn end_after_stop(request: &StopRequest, error: Option<DriverError>) -> RunEnd {
    let confirmed = matches!(error, Some(DriverError::Cancelled));
    match request.reason() {
        Some(StopReason::DeadlineElapsed) => RunEnd::TimedOut {
            server_cancelled: confirmed,
        },
        Some(StopReason::Cancelled | StopReason::Shutdown) | None => RunEnd::Cancelled,
    }
}

/// Where the session's transaction stands, from the server itself.
pub(crate) async fn transaction_state(client: &mut MssqlClient) -> Result<TransactionState, DriverError> {
    let stream = client
        .simple_query("SELECT CAST(@@TRANCOUNT AS int), CAST(XACT_STATE() AS int)")
        .await
        .map_err(map_error)?;
    let row = stream.into_row().await.map_err(map_error)?;
    let Some(row) = row else {
        return Ok(TransactionState::Unknown);
    };
    let values = decode_row(&row);
    let cells = Cells::new(&values, "@@TRANCOUNT");
    Ok(state_of(cells.int(0), cells.int(1)))
}

/// Move the session to `database`. A bracketed name carries any name: a
/// `]` in it is doubled.
pub(crate) async fn use_database(client: &mut MssqlClient, database: &str) -> Result<(), DriverError> {
    let statement = format!("USE {}", crate::dialect::quote(database));
    let stream = client.simple_query(statement).await.map_err(map_error)?;
    stream.into_results().await.map_err(map_error)?;
    Ok(())
}

/// The database the session is in, from the server itself.
pub(crate) async fn current_database(client: &mut MssqlClient) -> Result<Option<String>, DriverError> {
    let stream = client.simple_query("SELECT DB_NAME()").await.map_err(map_error)?;
    let row = stream.into_row().await.map_err(map_error)?;
    match row.and_then(|row| decode_row(&row).into_iter().next()) {
        Some(Value::Text(name)) => Ok(Some(name)),
        // A name it cannot read would leave the host on the previous database, so the session ends instead.
        Some(Value::Undecodable(_)) => Err(DriverError::Decode {
            column: "DB_NAME()".to_owned(),
            detail: "text its encoding rejects".to_owned(),
        }),
        _ => Ok(None),
    }
}

/// XACT_STATE is -1 when an error has doomed the transaction: it can
/// only be rolled back.
fn state_of(transaction_count: Option<i64>, xact_state: Option<i64>) -> TransactionState {
    match (transaction_count, xact_state) {
        (Some(0), _) => TransactionState::Idle,
        (Some(_), Some(-1)) => TransactionState::Failed,
        (Some(_), Some(_)) => TransactionState::InTransaction,
        _ => TransactionState::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;

    use super::*;

    #[derive(Clone, Default)]
    struct Recording(Arc<Mutex<Vec<ResultEvent>>>);

    #[async_trait]
    impl ResultSink for Recording {
        async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
            self.0.lock().unwrap().push(event);
            SinkFlow::Continue
        }
    }

    #[test]
    fn transaction_state_in_transaction_and_failed() {
        assert_eq!(state_of(Some(0), Some(0)), TransactionState::Idle);
        assert_eq!(state_of(Some(1), Some(1)), TransactionState::InTransaction);
        assert_eq!(state_of(Some(2), Some(1)), TransactionState::InTransaction);
        assert_eq!(state_of(Some(1), Some(-1)), TransactionState::Failed);
        assert_eq!(state_of(None, None), TransactionState::Unknown);
    }

    #[test]
    fn a_stop_ends_the_run_as_its_reason() {
        let deadline = StopRequest::new();
        deadline.request(StopReason::DeadlineElapsed);
        let cancel = StopRequest::new();
        cancel.request(StopReason::Cancelled);

        assert_eq!(
            end_after_stop(&deadline, Some(DriverError::Cancelled)),
            RunEnd::TimedOut { server_cancelled: true }
        );
        assert_eq!(
            end_after_stop(&deadline, None),
            RunEnd::TimedOut {
                server_cancelled: false
            }
        );
        assert_eq!(end_after_stop(&cancel, None), RunEnd::Cancelled);
    }

    fn numbers(range: std::ops::Range<i64>) -> ResultBatch {
        ResultBatch::with_rows(1, range.map(|n| vec![Value::Int(n)]).collect())
    }

    #[tokio::test]
    async fn rows_past_the_limit_are_counted_not_kept() {
        let recording = Recording::default();
        let mut sink = recording.clone();
        let mut set = OpenSet::new(1);

        for row in 0..5 {
            keep(&mut sink, &mut set, 2, |batch| batch.push_row(vec![Value::Int(row)])).await;
        }
        finish(&mut sink, set).await;

        let events = recording.0.lock().unwrap().clone();
        assert_eq!(
            events,
            vec![
                ResultEvent::Rows(numbers(0..2)),
                ResultEvent::RowLimitReached { retained: 2 },
                ResultEvent::ResultSetFinished {
                    retained: 2,
                    total_rows: Some(5),
                    truncation: Truncation::ReadPastLimit,
                },
            ]
        );
    }

    // The server failed the statement, or a stop came, after 3 rows and before the set's own end.
    #[tokio::test]
    async fn a_set_an_error_or_a_stop_cuts_sends_its_rows_and_no_end() {
        let recording = Recording::default();
        let mut sink = recording.clone();
        let mut set = OpenSet::new(1);

        for row in 0..3 {
            keep(&mut sink, &mut set, 10, |batch| batch.push_row(vec![Value::Int(row)])).await;
        }
        cut(&mut sink, set).await;

        let events = recording.0.lock().unwrap().clone();
        assert_eq!(events, vec![ResultEvent::Rows(numbers(0..3))]);
    }
}
