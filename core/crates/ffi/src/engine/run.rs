use std::sync::Arc;
use std::time::Duration;

use tablepro_core::app_sql::{AppParameter, fill_placeholders, one_statement};
use tablepro_core::{
    ByteLimit, ByteLimitSink, CallOptions, DriverError, EditorSession, EditorSessionState, ResultSink, RowLimit,
    RunOptions, RunSummary, SessionControl, TransactionState, UnsupportedFeature, UserSql,
};
use tablepro_session::runtime::catch_panic;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::row_stream::{EngineRowStream, EngineStreamPart, Handover, StreamSink, finished};
use super::session::{EngineSession, Shared};
use super::turns::Turn;
use super::value::EngineParameter;
use crate::cancel_token::{CancelToken, token};
use crate::editor::{RunSettings, explained_text, start_run, variant_of};
use crate::error::CoreError;
use crate::run::{QueryRun, RunListener, RunOutcome, TransactionStateTag};
use crate::runtime::on_runtime;

const UNBOUNDED: ByteLimit = match ByteLimit::new(u64::MAX) {
    Some(limit) => limit,
    None => ByteLimit::EDITOR_DEFAULT,
};

#[derive(Debug, Clone, Copy)]
enum End {
    Commit,
    RollBack,
}

#[uniffi::export]
impl EngineSession {
    // What the server prints and the errors of an object it compiled come as notices, a compile error with the severity
    // ERROR or WARNING. `sql` is one statement, with a `?` for each parameter. More than one, as the engine splits text,
    // is `app_sql.several_statements`, and none of them runs.
    pub fn run(
        &self,
        sql: String,
        parameters: Vec<EngineParameter>,
        settings: RunSettings,
        listener: Box<dyn RunListener>,
    ) -> Arc<QueryRun> {
        let shared = self.shared.clone();
        let turn = shared.turns.call();
        start_run(&self.tasks, settings, listener, move |options, sink| async move {
            let turn = turn?;
            one_statement(&sql, shared.connection.dialect().grammar())?;
            let (editor, options, sink) = shared.ready(&turn, options, sink).await?;
            shared.run(&*editor, sql, parameters, options, sink).await
        })
    }

    // As `run`, for more rows than fit in memory. Without limits in `settings` every row comes. Its time, and the
    // session's statement timeout, count only what the server takes, not how long the app keeps it waiting.
    pub fn stream(&self, sql: String, parameters: Vec<EngineParameter>, settings: RunSettings) -> Arc<EngineRowStream> {
        let (sender, receiver) = mpsc::channel(1);
        let cancel = CancellationToken::new();
        let options = RunOptions::new(cancel.clone())
            .with_row_limit(settings.row_limit.and_then(RowLimit::new).unwrap_or(RowLimit::LARGEST))
            .with_byte_limit(settings.byte_limit.and_then(ByteLimit::new).unwrap_or(UNBOUNDED));
        let limit = settings.timeout_ms.map(Duration::from_millis);
        let shared = self.shared.clone();
        let turn = shared.turns.stream(cancel.clone());
        drop(self.tasks.spawn_task(async move {
            let running = async {
                // Given back before the last part, which the app may never take.
                let turn = turn?;
                shared.stream(&turn, sql, parameters, options, &sender, limit).await
            };
            let (outcome, transaction) = match catch_panic(running).await {
                Ok(ran) => ran.unwrap_or_else(|error| (error.into(), TransactionStateTag::Unknown)),
                Err(panic) => (
                    CoreError::failed("ffi.panicked", format!("the run panicked: {panic}")).into(),
                    TransactionStateTag::Unknown,
                ),
            };
            let _ = sender.send(finished(outcome, transaction)).await;
        }));
        Arc::new(EngineRowStream::new(receiver, cancel, self.tasks.clone()))
    }

    // As `QueryEditor::explain` does.
    pub fn explain(
        &self,
        variant_id: String,
        statement: String,
        settings: RunSettings,
        listener: Box<dyn RunListener>,
    ) -> Arc<QueryRun> {
        let shared = self.shared.clone();
        let variant = variant_of(shared.driver.explain_variants(), &variant_id);
        let grammar = shared.connection.dialect().grammar();
        let turn = shared.turns.call();
        let statement = explained_text(&statement, variant, grammar).to_owned();
        start_run(&self.tasks, settings, listener, move |options, sink| async move {
            let variant = variant.ok_or(DriverError::Unsupported {
                feature: UnsupportedFeature::QueryPlan,
            })?;
            let turn = turn?;
            let (editor, options, sink) = shared.ready(&turn, options, sink).await?;
            editor
                .explain_plan(variant, UserSql::new(statement), options, sink)
                .await
        })
    }

    // For each run after this one that names no limit of its own. None is no limit.
    pub fn set_statement_timeout(&self, timeout_ms: Option<u64>) {
        self.shared.set_statement_timeout(timeout_ms.map(Duration::from_millis));
    }

    // Until a commit or a rollback, a statement is no longer saved as it ends.
    pub async fn begin(&self, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        let shared = self.shared.clone();
        let cancel = token(cancel);
        let turn = shared.turns.call()?;
        on_runtime(&self.tasks, async move {
            let editor = shared.editor(&turn, &cancel).await?;
            Ok(control(&*editor)?.begin(shared.call(cancel)).await?)
        })
        .await
    }

    pub async fn commit(&self, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        self.end(End::Commit, cancel).await
    }

    pub async fn roll_back(&self, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        self.end(End::RollBack, cancel).await
    }

    // Waits for the statement that runs now, which may change it.
    pub async fn transaction_state(&self, cancel: Option<Arc<CancelToken>>) -> Result<TransactionStateTag, CoreError> {
        let shared = self.shared.clone();
        let cancel = token(cancel);
        let turn = shared.turns.call()?;
        on_runtime(&self.tasks, async move {
            turn.comes(&cancel).await?;
            let state = match shared.opened_editor() {
                Some(editor) => editor.transaction_state(shared.call(cancel)).await?,
                None => TransactionState::Idle,
            };
            Ok(state.into())
        })
        .await
    }
}

impl EngineSession {
    async fn end(&self, end: End, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        let shared = self.shared.clone();
        let cancel = token(cancel);
        let turn = shared.turns.call()?;
        on_runtime(&self.tasks, async move {
            turn.comes(&cancel).await?;
            // No session yet is no transaction yet.
            let Some(editor) = shared.opened_editor() else {
                return Ok(());
            };
            let options = shared.call(cancel);
            let control = control(&**editor)?;
            match end {
                End::Commit => control.commit(options).await?,
                End::RollBack => control.roll_back(options).await?,
            }
            Ok(())
        })
        .await
    }
}

impl Shared {
    async fn run(
        &self,
        editor: &dyn EditorSession,
        sql: String,
        parameters: Vec<EngineParameter>,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, CoreError> {
        if parameters.is_empty() {
            return Ok(editor.run(UserSql::new(sql), options, sink).await?);
        }
        let parameters: Vec<AppParameter> = parameters.into_iter().map(Into::into).collect();
        let statement = fill_placeholders(&*self.connection.dialect(), &sql, &parameters)?;
        Ok(control(editor)?.run_statement(statement, options, sink).await?)
    }

    async fn stream(
        &self,
        turn: &Turn,
        sql: String,
        parameters: Vec<EngineParameter>,
        options: RunOptions,
        parts: &mpsc::Sender<EngineStreamPart>,
        limit: Option<Duration>,
    ) -> Result<(RunOutcome, TransactionStateTag), CoreError> {
        one_statement(&sql, self.connection.dialect().grammar())?;
        let editor = self.editor(turn, &options.cancel).await?;
        let cancel = options.cancel.clone();
        let handover = Arc::new(Handover::new());
        let sink = StreamSink::new(parts.clone(), &options, handover.clone());
        let sink = Box::new(ByteLimitSink::new(Box::new(sink), options.byte_limit));
        let running = self.run(&*editor, sql, parameters, options, sink);
        let ran = match limit.or_else(|| self.statement_timeout()) {
            None => running.await,
            Some(limit) => tokio::select! {
                ended = running => ended,
                never = handover.enforce(limit, &cancel) => match never {},
            },
        };
        let (outcome, transaction) = RunOutcome::with_transaction(ran);
        // A session given up while it stopped says nothing of what the server still does.
        let answered = editor.state() != EditorSessionState::Lost;
        Ok((handover.outcome(outcome, answered), transaction))
    }

    async fn ready(
        &self,
        turn: &Turn,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<(Arc<dyn EditorSession>, RunOptions, Box<dyn ResultSink>), DriverError> {
        let editor = self.editor(turn, &options.cancel).await?;
        let limit = options.deadline.or_else(|| self.statement_timeout());
        let options = options.with_deadline(limit);
        let limited = Box::new(ByteLimitSink::new(sink, options.byte_limit));
        Ok((editor, options, limited))
    }

    fn call(&self, cancel: CancellationToken) -> CallOptions {
        CallOptions::new(self.statement_timeout().map(|limit| Instant::now() + limit), cancel)
    }
}

fn control(editor: &dyn EditorSession) -> Result<&dyn SessionControl, CoreError> {
    editor
        .control()
        .ok_or_else(|| CoreError::failed("engine.no_session_control", "the engine runs text alone"))
}
