use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use crate::call_options::CallOptions;
use crate::editor_session::{EditorSession, EditorSessionState};
use crate::error::DriverError;
use crate::loss_phase::LossPhase;
use crate::plan::ExplainVariant;
use crate::read_only_refusal::ReadOnlyRefusal;
use crate::result_event::ResultEvent;
use crate::result_sink::{ResultSink, SinkFlow};
use crate::run_options::{RunOptions, ScriptPart};
use crate::sql_syntax::may_last_unanswered;
use crate::transaction_state::TransactionState;
use crate::user_sql::UserSql;

use super::budget::{Kept, ScriptRun, room_after};
use super::collector::BatchCollector;
use super::entry::{AfterRun, ScriptBatchReport, ScriptEntry, Verdict, continues};
use super::session_hold::SessionHold;
use super::store::ScriptResultStore;

/// Whether the caller still wants the rest of the run's reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFlow {
    Continue,
    /// Nobody is reading any more, so the run stops.
    ConsumerGone,
}

/// Hears one report per batch, in order, as the loop finishes each batch.
/// The FFI posts an event the app drains; the Linux app words it and
/// sends it to the results pane.
pub trait BatchReporter: Send {
    fn report<'a>(&'a mut self, report: ScriptBatchReport) -> Pin<Box<dyn Future<Output = ReportFlow> + Send + 'a>>;
}

/// Send each batch in turn, reporting each one as it ends. `held` is what
/// earlier runs left on the session. Rows go to `store`; the reports point at
/// each set by its store index. The caller says the run is finished once the
/// tab knows where it left the session.
pub async fn run_batches(
    editor: &Arc<dyn EditorSession>,
    run: &ScriptRun,
    cancel: &CancellationToken,
    store: &Arc<dyn ScriptResultStore>,
    reporter: &mut dyn BatchReporter,
    held: SessionHold,
) -> AfterRun {
    let mut after = AfterRun { held, loss_told: false };
    let mut kept = Kept::default();
    let last_sent = run.batches.iter().rposition(|batch| !batch.refused);
    let texts: Arc<[String]> = run
        .batches
        .iter()
        .filter(|batch| !batch.refused)
        .map(|batch| batch.text.clone())
        .collect();
    let mut started = false;
    // The script stopped before its last statement, so the driver has not
    // yet asked where it left the session.
    let mut unsettled = false;
    'batches: for (index, batch) in run.batches.iter().enumerate() {
        if batch.refused {
            if reporter.report(refusal(index)).await == ReportFlow::ConsumerGone {
                return after;
            }
            if !continues(Verdict::Failed, run.policy) {
                break;
            }
            continue;
        }
        let repeat = batch.repeat.max(1);
        for time in 0..repeat {
            if cancel.is_cancelled() {
                // The runs of the batch before the stop are listed, so the stop is too.
                if time > 0 {
                    reporter.report(stopped(index)).await;
                }
                break 'batches;
            }
            let last = last_sent == Some(index) && time + 1 == repeat;
            let part = script_part(std::mem::replace(&mut started, true), last, &texts);
            let script_continues = part.continues();
            let sql = UserSql::new(batch.text.as_str());
            let (room, row_limit, byte_limit) = room_after(run, kept.rows, kept.bytes);
            let collector = Arc::new(Mutex::new(BatchCollector::new(store.clone()).within(room)));
            let options = RunOptions::new(cancel.child_token())
                .with_deadline(run.statement_timeout)
                .with_row_limit(row_limit)
                .with_byte_limit(byte_limit)
                .with_script_part(part);
            let sink = Box::new(CollectingSink {
                collector: collector.clone(),
            });
            let started = Instant::now();
            let ran = match run.explain {
                Some(variant) => editor.explain_plan(variant, sql, options, sink).await,
                None => editor.run(sql, options, sink).await,
            };
            let elapsed_ms = started.elapsed().as_millis();
            // An error of the session itself, such as one still busy, comes before the server gets the text.
            let reached_server = ran.is_ok();
            let collected = std::mem::replace(&mut *lock(&collector), BatchCollector::new(store.clone()));
            let state = editor.state();
            let lost = state == EditorSessionState::Lost;
            let mut outcome = collected.finish(ran, state, &after.held, batch.error_base);
            leave_out_prefix(&mut outcome.entries, run.explain, batch.error_base);
            note_unknown_outcome(&mut outcome.entries, run, &batch.text);
            let unsaid = outcome.transaction == Some(TransactionState::Unknown);
            unsettled = script_continues && !lost;
            // A lost session's last word describes a connection that is
            // gone, not the transaction the user had; a driver that held
            // its question back says nothing new.
            if !lost && outcome.transaction.is_some() && !(script_continues && unsaid) {
                after.held.transaction = outcome.transaction;
            }
            if !lost && reached_server && run.explain.is_none_or(ExplainVariant::runs_statement) {
                after
                    .held
                    .sent(&batch.text, run.grammar, outcome.verdict == Verdict::Completed);
            }
            after.loss_told |= lost
                && outcome
                    .entries
                    .iter()
                    .any(|entry| matches!(entry, ScriptEntry::Failed { .. }));
            kept.rows += outcome.kept_rows;
            kept.bytes = kept.bytes.saturating_add(outcome.kept_bytes);
            let verdict = outcome.verdict;
            let report = ScriptBatchReport {
                batch: index,
                entries: outcome.entries,
                verdict,
                transaction: outcome.transaction,
                lost,
                elapsed_ms,
            };
            if reporter.report(report).await == ReportFlow::ConsumerGone {
                // Nobody is left to show the rest.
                return after;
            }
            if !continues(verdict, run.policy) {
                break 'batches;
            }
        }
    }
    if unsettled {
        settle(editor, &mut after).await;
    }
    after
}

fn script_part(started: bool, last: bool, texts: &Arc<[String]>) -> ScriptPart {
    match (started, last) {
        (false, true) => ScriptPart::Whole,
        (false, false) => ScriptPart::First(texts.clone()),
        (true, false) => ScriptPart::Middle,
        (true, true) => ScriptPart::Last,
    }
}

// The server counts an error's position in the text it got, which a prefix variant starts with words the buffer does
// not have. An error in those words is nowhere in the buffer.
fn leave_out_prefix(entries: &mut [ScriptEntry], explain: Option<&ExplainVariant>, error_base: usize) {
    let Some(before) = explain.map(ExplainVariant::chars_before_statement) else {
        return;
    };
    for entry in entries {
        if let ScriptEntry::Failed { error_char, .. } = entry {
            *error_char = error_char
                .and_then(|at| at.checked_sub(before))
                .filter(|at| *at >= error_base);
        }
    }
}

// A server that answered with an error did not do what it was asked, so only a silent loss leaves it open.
fn note_unknown_outcome(entries: &mut [ScriptEntry], run: &ScriptRun, text: &str) {
    if !run.explain.is_none_or(ExplainVariant::runs_statement) {
        return;
    }
    for entry in entries {
        if let ScriptEntry::Failed {
            error,
            lost: true,
            in_transaction,
            outcome_unknown,
            ..
        } = entry
            && let DriverError::ConnectionLost {
                during: LossPhase::Statement | LossPhase::Commit,
            } = error.cause()
        {
            *outcome_unknown = may_last_unanswered(text, run.grammar, *in_transaction);
        }
    }
}

// A fresh token: a stopped script still has to know where it left the session.
async fn settle(editor: &Arc<dyn EditorSession>, after: &mut AfterRun) {
    if editor.state() == EditorSessionState::Lost {
        return;
    }
    let asked = CallOptions::new(
        Some(tokio::time::Instant::now() + SETTLE_WAIT),
        CancellationToken::new(),
    );
    if let Ok(state) = editor.transaction_state(asked).await {
        after.held.transaction = Some(state);
    }
}

// How long a script waits to hear where it left the session.
const SETTLE_WAIT: Duration = Duration::from_secs(5);

/// A batch stopped before its next run, as `GO n` repeats it.
fn stopped(batch: usize) -> ScriptBatchReport {
    ScriptBatchReport {
        batch,
        entries: vec![ScriptEntry::Cancelled],
        verdict: Verdict::Stopped,
        transaction: None,
        lost: false,
        elapsed_ms: 0,
    }
}

/// A batch Safe Mode kept from the server, which fails the way a write
/// the server refused would.
pub(super) fn refusal(batch: usize) -> ScriptBatchReport {
    ScriptBatchReport {
        batch,
        entries: vec![ScriptEntry::Failed {
            error: DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard),
            error_char: None,
            lost: false,
            in_transaction: false,
            session_state: BTreeSet::new(),
            outcome_unknown: false,
        }],
        verdict: Verdict::Failed,
        transaction: None,
        lost: false,
        elapsed_ms: 0,
    }
}

struct CollectingSink {
    collector: Arc<Mutex<BatchCollector>>,
}

impl ResultSink for CollectingSink {
    fn accept<'life0, 'async_trait>(
        &'life0 mut self,
        event: ResultEvent,
    ) -> Pin<Box<dyn Future<Output = SinkFlow> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        lock(&self.collector).record(event);
        Box::pin(std::future::ready(SinkFlow::Continue))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
