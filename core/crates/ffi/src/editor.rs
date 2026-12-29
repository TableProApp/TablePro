use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tablepro_core::plan::{self, ExplainStep, ExplainVariant};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::{
    ByteLimit, CallOptions, DriverError, EditorSession, EditorSessionState, ResultSink, RowLimit, RunOptions,
    RunSummary, UnsupportedFeature, UserSql,
};
use tablepro_session::runtime::{Tasks, catch_panic};
use tokio_util::sync::CancellationToken;

use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::run::{QueryRun, RunListener, RunOutcome, RunSink, RunState, TransactionStateTag};
use crate::runtime::on_runtime;
use crate::script::{BatchErrorPolicyTag, ScriptBatch, ScriptRun, run_script};
use crate::session_loss::{EditorHold, SessionLoss, SessionStateTag};

/// An editor tab's own connection, which keeps its transaction and
/// session settings from one run to the next.
#[derive(uniffi::Object)]
pub struct QueryEditor {
    editor: Arc<dyn EditorSession>,
    tasks: Tasks,
    variants: &'static [ExplainVariant],
    grammar: SqlGrammar,
    hold: Arc<EditorHold>,
    closed: CancellationToken,
}

/// What one run may do. `None` takes the editor's defaults: 10,000 rows,
/// 256,000,000 bytes of rows across the run, and no deadline beyond the
/// connection's.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct RunSettings {
    pub row_limit: Option<u64>,
    pub timeout_ms: Option<u64>,
    pub byte_limit: Option<u64>,
}

impl QueryEditor {
    pub(crate) fn new(
        editor: Arc<dyn EditorSession>,
        tasks: Tasks,
        variants: &'static [ExplainVariant],
        grammar: SqlGrammar,
    ) -> Self {
        Self {
            editor,
            tasks,
            variants,
            grammar,
            hold: Arc::default(),
            closed: CancellationToken::new(),
        }
    }

    fn start<Work, Running>(&self, settings: RunSettings, listener: Box<dyn RunListener>, work: Work) -> Arc<QueryRun>
    where
        Work: FnOnce(Arc<dyn EditorSession>, RunOptions, Box<dyn ResultSink>) -> Running + Send + 'static,
        Running: Future<Output = Result<RunSummary, DriverError>> + Send + 'static,
    {
        let editor = self.editor.clone();
        start_run(&self.tasks, settings, listener, move |options, sink| {
            work(editor, options, sink)
        })
    }
}

pub(crate) fn start_run<Work, Running, Error>(
    tasks: &Tasks,
    settings: RunSettings,
    listener: Box<dyn RunListener>,
    work: Work,
) -> Arc<QueryRun>
where
    Work: FnOnce(RunOptions, Box<dyn ResultSink>) -> Running + Send + 'static,
    Running: Future<Output = Result<RunSummary, Error>> + Send + 'static,
    Error: Into<CoreError> + Send + 'static,
{
    let state = Arc::new(RunState::new(listener));
    let mut options =
        RunOptions::new(state.cancel.clone()).with_deadline(settings.timeout_ms.map(Duration::from_millis));
    if let Some(limit) = settings.row_limit.and_then(RowLimit::new) {
        options = options.with_row_limit(limit);
    }
    if let Some(limit) = settings.byte_limit.and_then(ByteLimit::new) {
        options = options.with_byte_limit(limit);
    }
    let sink = RunSink::new(state.clone(), options.byte_limit);
    let run = state.clone();
    drop(tasks.spawn_task(async move {
        let ran = catch_panic(work(options, Box::new(sink))).await;
        let (outcome, transaction) = match ran {
            Ok(result) => RunOutcome::with_transaction(result),
            Err(panic) => (
                CoreError::failed("ffi.panicked", format!("the run panicked: {panic}")).into(),
                TransactionStateTag::Unknown,
            ),
        };
        run.finish(outcome, transaction);
    }));
    Arc::new(QueryRun::new(state, tasks.clone()))
}

pub(crate) fn variant_of(variants: &'static [ExplainVariant], id: &str) -> Option<&'static ExplainVariant> {
    variants.iter().find(|variant| variant.id == id)
}

// The part of `text` a plan is of. A driver's own plan takes the whole batch.
pub(crate) fn explained_text<'a>(text: &'a str, variant: Option<&ExplainVariant>, grammar: SqlGrammar) -> &'a str {
    if !variant.is_some_and(|variant| variant.step == ExplainStep::SqlPrefix) {
        return text;
    }
    plan::first_statement(text, grammar)
        .and_then(|range| text.get(range))
        .unwrap_or(text)
}

#[uniffi::export]
impl QueryEditor {
    /// Starts `sql` and returns at once. `listener` hears when events
    /// are waiting; the run ends with a `Finished` event.
    pub fn run(&self, sql: String, settings: RunSettings, listener: Box<dyn RunListener>) -> Arc<QueryRun> {
        let hold = self.hold.clone();
        let grammar = self.grammar;
        self.start(settings, listener, move |editor, options, sink| async move {
            let ran = editor.run(UserSql::new(sql.as_str()), options, sink).await;
            if editor.state() != EditorSessionState::Lost {
                hold.after_run(&sql, grammar, &ran);
            }
            ran
        })
    }

    // Returns at once, as `run` does. The plan's text comes as the run's result sets, which `parse_query_plan` reads
    // with the variant's format; a variant the engine does not offer fails the run with `unsupported.query_plan`.
    // A variant with a prefix plans the first statement alone.
    pub fn explain(
        &self,
        variant_id: String,
        statement: String,
        settings: RunSettings,
        listener: Box<dyn RunListener>,
    ) -> Arc<QueryRun> {
        let variant = variant_of(self.variants, &variant_id);
        let statement = explained_text(&statement, variant, self.grammar).to_owned();
        self.start(settings, listener, move |editor, options, sink| async move {
            match variant {
                Some(variant) => {
                    editor
                        .explain_plan(variant, UserSql::new(statement), options, sink)
                        .await
                }
                None => Err(DriverError::Unsupported {
                    feature: UnsupportedFeature::QueryPlan,
                }),
            }
        })
    }

    /// Runs a whole script of `batches` with an error policy, each one a
    /// statement or a `GO` batch, and returns at once. `listener` hears
    /// when events are waiting; the run reports one `Batch` per batch and
    /// ends with `Finished`. Rows go to the core's store, read through
    /// `ScriptRun::result_set`.
    pub fn run_script(
        &self,
        batches: Vec<ScriptBatch>,
        policy: BatchErrorPolicyTag,
        settings: RunSettings,
        listener: Box<dyn RunListener>,
    ) -> Arc<ScriptRun> {
        run_script(
            self.editor.clone(),
            self.tasks.clone(),
            batches,
            policy,
            (self.grammar, self.hold.clone()),
            settings,
            listener,
        )
    }

    // What the runs so far left on the connection, which goes with it when the tab moves to a database the engine
    // opens a new connection for.
    pub fn held(&self) -> Vec<SessionStateTag> {
        self.hold.kinds()
    }

    /// What went with the editor's connection, as the runs before the loss left it. `None` while the connection is
    /// there. It is never opened again by itself, since none of this would come back with it, so the tab opens a new
    /// editor.
    pub fn loss(&self) -> Option<SessionLoss> {
        (self.editor.state() == EditorSessionState::Lost).then(|| self.hold.loss())
    }

    /// Waits until the editor's connection is lost while open. Returns
    /// `Cancelled` once `close()` begins or `cancel` fires.
    pub async fn wait_for_loss(&self, cancel: Option<Arc<CancelToken>>) -> Result<SessionLoss, CoreError> {
        let editor = self.editor.clone();
        let hold = self.hold.clone();
        let closed = self.closed.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            if closed.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if editor.state() == EditorSessionState::Lost {
                return Ok(hold.loss());
            }
            match editor.lost() {
                Some(lost) => {
                    tokio::select! {
                        biased;
                        () = closed.cancelled() => Err(CoreError::Cancelled),
                        () = cancel.cancelled() => Err(CoreError::Cancelled),
                        () = lost => {
                            if closed.is_cancelled() {
                                Err(CoreError::Cancelled)
                            } else {
                                Ok(hold.loss())
                            }
                        }
                    }
                }
                None => {
                    tokio::select! {
                        () = closed.cancelled() => {}
                        () = cancel.cancelled() => {}
                    }
                    Err(CoreError::Cancelled)
                }
            }
        })
        .await
    }

    // The database an unqualified name resolves to now, as the server last said, a typed USE included. None where
    // the engine does not follow it.
    pub fn database(&self) -> Option<String> {
        self.editor.database().filter(|name| !name.is_empty())
    }

    // Moves the editor's connection, keeping its transaction. An engine that binds the database at connect refuses.
    pub async fn use_database(&self, database: String, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        let editor = self.editor.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            Ok(editor.use_database(&database, CallOptions::new(None, cancel)).await?)
        })
        .await
    }

    /// Closes the editor's connection, ending its transaction.
    pub async fn close(&self) -> Result<(), CoreError> {
        // Cancel before closing the driver so its close transition never reports a loss.
        self.closed.cancel();
        let editor = self.editor.clone();
        on_runtime(&self.tasks, async move {
            editor.close().await;
            Ok(())
        })
        .await
    }
}

impl std::fmt::Debug for QueryEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueryEditor")
            .field("id", &self.editor.id())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::plan::ExplainPlanFormat;

    use super::*;

    #[test]
    fn a_prefix_explains_the_first_statement_and_a_driver_plan_takes_the_batch() {
        let prefix = ExplainVariant::prefix("e", "EXPLAIN", "EXPLAIN", ExplainPlanFormat::PLAIN_TEXT);
        let driver = ExplainVariant::driver("p", "Estimated", ExplainPlanFormat::PLAIN_TEXT, false);
        let script = "SELECT 1; INSERT INTO t VALUES (1)";

        assert_eq!(
            explained_text(script, Some(&prefix), SqlGrammar::PostgreSql),
            "SELECT 1"
        );
        assert_eq!(explained_text(script, Some(&driver), SqlGrammar::MsSql), script);
        assert_eq!(explained_text(script, None, SqlGrammar::PostgreSql), script);
    }
}
