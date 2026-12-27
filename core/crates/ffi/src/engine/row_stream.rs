use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::column::ResultColumn;
use tablepro_core::{ResultBatch, ResultEvent, ResultSink, RunOptions, SinkFlow, Truncation};
use tablepro_session::runtime::Tasks;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::error::CoreError;
use crate::results::{ResultColumnInfo, ResultSet, ResultStore};
use crate::run::{RunEvent, RunOutcome, TransactionStateTag};
use crate::runtime::on_runtime;

// How soon a run past its limit is noticed once the app takes rows again.
const CLOCK_STEP: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, uniffi::Enum)]
pub enum EngineStreamPart {
    // The next rows of the result set, which nothing else in the core keeps.
    Rows { rows: Arc<ResultSet> },
    // Everything else a run says, in its order, and `Finished` last. `RowsAppended` never comes.
    Event { event: RunEvent },
}

// The rows of one run, each handed over once. The server waits while nobody asks for the next ones, and the session
// is the stream's alone from `stream` on: any other call for it is `driver.editor_session_busy`. Letting go of it stops
// the run.
#[derive(uniffi::Object)]
pub struct EngineRowStream {
    parts: Arc<tokio::sync::Mutex<mpsc::Receiver<EngineStreamPart>>>,
    cancel: CancellationToken,
    tasks: Tasks,
}

#[uniffi::export]
impl EngineRowStream {
    // None after `Finished`.
    pub async fn next(&self) -> Result<Option<EngineStreamPart>, CoreError> {
        let parts = self.parts.clone();
        on_runtime(&self.tasks, async move { Ok(parts.lock().await.recv().await) }).await
    }

    // The run still ends with `Finished`. A statement asked for before that waits for it.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl EngineRowStream {
    pub(super) fn new(parts: mpsc::Receiver<EngineStreamPart>, cancel: CancellationToken, tasks: Tasks) -> Self {
        Self {
            parts: Arc::new(tokio::sync::Mutex::new(parts)),
            cancel,
            tasks,
        }
    }
}

impl Drop for EngineRowStream {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl std::fmt::Debug for EngineRowStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineRowStream").finish_non_exhaustive()
    }
}

// What a run took, without the time it stood still for the app, and whether the app missed any of it.
#[derive(Debug)]
pub(super) struct Handover {
    state: Mutex<(Duration, Option<Instant>)>,
    ran_out: AtomicBool,
    cut_short: AtomicBool,
}

impl Handover {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new((Duration::ZERO, Some(Instant::now()))),
            ran_out: AtomicBool::new(false),
            cut_short: AtomicBool::new(false),
        }
    }

    fn pause(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(since) = state.1.take() {
            state.0 += since.elapsed();
        }
    }

    fn resume(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(Instant::now());
    }

    fn spent(&self) -> Duration {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 + state.1.map_or(Duration::ZERO, |since| since.elapsed())
    }

    // Cancels the run once it took longer than `limit`, and never returns.
    pub(super) async fn enforce(&self, limit: Duration, cancel: &CancellationToken) -> Infallible {
        while let Some(left) = limit.checked_sub(self.spent()).filter(|left| !left.is_zero()) {
            tokio::time::sleep(left.max(CLOCK_STEP)).await;
        }
        self.ran_out.store(true, Ordering::SeqCst);
        cancel.cancel();
        std::future::pending().await
    }

    // A run its limit stopped comes back cancelled, and one the server had already finished may come back completed
    // without all it sent. `answered` says whether the server confirmed that the run is over.
    pub(super) fn outcome(&self, outcome: RunOutcome, answered: bool) -> RunOutcome {
        let stopped = match outcome {
            RunOutcome::Cancelled => true,
            RunOutcome::Completed { .. } => self.cut_short.load(Ordering::SeqCst),
            _ => false,
        };
        match stopped {
            false => outcome,
            true if self.ran_out.load(Ordering::SeqCst) => RunOutcome::TimedOut {
                server_cancelled: answered,
            },
            true => RunOutcome::Cancelled,
        }
    }
}

pub(super) struct StreamSink {
    parts: mpsc::Sender<EngineStreamPart>,
    cancel: CancellationToken,
    handover: Arc<Handover>,
    limit_bytes: u64,
    sets: u32,
    columns: Arc<[ResultColumn]>,
    rows: u64,
}

impl StreamSink {
    pub(super) fn new(parts: mpsc::Sender<EngineStreamPart>, options: &RunOptions, handover: Arc<Handover>) -> Self {
        Self {
            parts,
            cancel: options.cancel.clone(),
            handover,
            limit_bytes: options.byte_limit.get(),
            sets: 0,
            columns: Arc::new([]),
            rows: 0,
        }
    }

    // Waits for the app to take what came before. A cancelled run is on its way to its own end, so what it still sends
    // is dropped and not waited for.
    async fn hand_over(&self, part: EngineStreamPart) -> SinkFlow {
        self.handover.pause();
        let flow = tokio::select! {
            biased;
            () = self.cancel.cancelled() => {
                self.handover.cut_short.store(true, Ordering::SeqCst);
                SinkFlow::Continue
            }
            sent = self.parts.send(part) => match sent {
                Ok(()) => SinkFlow::Continue,
                Err(_) => SinkFlow::ConsumerGone,
            },
        };
        self.handover.resume();
        flow
    }

    fn set_index(&self) -> u32 {
        self.sets.saturating_sub(1)
    }

    fn page(&mut self, batch: ResultBatch) -> EngineStreamPart {
        self.rows += batch.len() as u64;
        let store = ResultStore::new(self.columns.clone());
        store.append(batch);
        store.finish_as(None, Truncation::Complete);
        EngineStreamPart::Rows {
            rows: Arc::new(ResultSet::new(self.set_index(), Arc::new(store))),
        }
    }
}

#[async_trait]
impl ResultSink for StreamSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        let event = match event {
            ResultEvent::Rows(batch) if batch.is_empty() => return SinkFlow::Continue,
            ResultEvent::Rows(batch) => {
                let page = self.page(batch);
                return self.hand_over(page).await;
            }
            ResultEvent::ResultSetStarted { columns } => {
                let infos = columns.iter().map(ResultColumnInfo::from).collect();
                self.columns = columns;
                self.rows = 0;
                self.sets = self.sets.saturating_add(1);
                RunEvent::ResultSetStarted {
                    set_index: self.set_index(),
                    columns: infos,
                }
            }
            ResultEvent::ColumnsResolved { set_index, columns } => {
                let set_index = u32::try_from(set_index).unwrap_or(u32::MAX);
                let infos = columns.iter().map(ResultColumnInfo::from).collect();
                if set_index == self.set_index() {
                    self.columns = columns;
                }
                RunEvent::ColumnsResolved {
                    set_index,
                    columns: infos,
                }
            }
            ResultEvent::RowLimitReached { retained } => RunEvent::RowLimitReached {
                set_index: self.set_index(),
                retained,
            },
            ResultEvent::ByteLimitReached { retained } => RunEvent::ByteLimitReached {
                set_index: self.set_index(),
                retained,
                limit_bytes: self.limit_bytes,
            },
            ResultEvent::ResultSetFinished {
                total_rows, truncation, ..
            } => RunEvent::ResultSetFinished {
                set_index: self.set_index(),
                row_count: self.rows,
                total_rows,
                truncation: truncation.into(),
            },
            ResultEvent::CommandCompleted { rows_affected } => RunEvent::CommandCompleted { rows_affected },
            ResultEvent::Notice(notice) => notice.into(),
            ResultEvent::NoticeLimitReached { retained } => RunEvent::NoticeLimitReached { retained },
        };
        self.hand_over(EngineStreamPart::Event { event }).await
    }
}

pub(super) fn finished(outcome: RunOutcome, transaction: TransactionStateTag) -> EngineStreamPart {
    EngineStreamPart::Event {
        event: RunEvent::Finished { outcome, transaction },
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::Value;
    use tablepro_core::column::ColumnType;

    use super::*;

    fn batch(first: i64) -> ResultEvent {
        let rows = (first..first + 2).map(|number| vec![Value::Int(number)]).collect();
        ResultEvent::Rows(ResultBatch::from_rows(rows))
    }

    fn streaming() -> (StreamSink, mpsc::Receiver<EngineStreamPart>, CancellationToken) {
        let cancel = CancellationToken::new();
        let (sender, receiver) = mpsc::channel(1);
        let options = RunOptions::new(cancel.clone());
        let mut sink = StreamSink::new(sender, &options, Arc::new(Handover::new()));
        sink.columns = vec![ResultColumn::new("n", ColumnType::untyped_text(""))].into();
        sink.sets = 1;
        (sink, receiver, cancel)
    }

    async fn first_cell(receiver: &mut mpsc::Receiver<EngineStreamPart>) -> (u64, Option<String>) {
        match receiver.recv().await {
            Some(EngineStreamPart::Rows { rows }) => (rows.row_count(), rows.cell_text(0, 0).unwrap()),
            other => panic!("no rows: {other:?}"),
        }
    }

    #[tokio::test]
    async fn the_run_waits_until_the_rows_before_are_taken() {
        let (mut sink, mut receiver, _cancel) = streaming();
        assert_eq!(sink.accept(batch(0)).await, SinkFlow::Continue);

        let waiting = tokio::time::timeout(Duration::from_millis(50), sink.accept(batch(2))).await;
        assert!(waiting.is_err());

        assert_eq!(first_cell(&mut receiver).await, (2, Some("0".to_owned())));
        assert_eq!(sink.accept(batch(4)).await, SinkFlow::Continue);
        assert_eq!(first_cell(&mut receiver).await, (2, Some("4".to_owned())));
    }

    #[tokio::test]
    async fn a_cancel_and_a_reader_that_left_free_a_run_that_waits() {
        let (mut sink, receiver, cancel) = streaming();
        sink.accept(batch(0)).await;
        let cancelling = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            cancel.cancel();
        };
        let (flow, ()) = tokio::join!(sink.accept(batch(2)), cancelling);
        assert_eq!(flow, SinkFlow::Continue);

        let (mut left, gone, _cancel) = streaming();
        drop((gone, receiver));
        assert_eq!(left.accept(batch(0)).await, SinkFlow::ConsumerGone);
    }

    #[tokio::test(start_paused = true)]
    async fn the_time_the_app_takes_is_not_the_run_s() {
        let (clock, cancel) = (Handover::new(), CancellationToken::new());
        let limit = Duration::from_secs(10);
        let app = async {
            tokio::time::sleep(Duration::from_secs(4)).await;
            clock.pause();
            tokio::time::sleep(Duration::from_secs(60)).await;
            assert!(!cancel.is_cancelled());
            clock.resume();
            tokio::time::sleep(Duration::from_secs(5)).await;
            assert!(!cancel.is_cancelled());
            tokio::time::sleep(Duration::from_secs(2)).await;
        };
        tokio::select! {
            never = clock.enforce(limit, &cancel) => match never {},
            () = app => {}
        }

        assert!(cancel.is_cancelled());
        assert_eq!(
            clock.outcome(RunOutcome::Cancelled, true),
            RunOutcome::TimedOut { server_cancelled: true }
        );
        assert_eq!(
            clock.outcome(RunOutcome::Cancelled, false),
            RunOutcome::TimedOut {
                server_cancelled: false
            }
        );
    }
}
