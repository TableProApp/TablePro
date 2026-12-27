use std::sync::Arc;
use std::time::Duration;

use tablepro_core::app_sql::{AppParameter, fill_placeholders};
use tablepro_core::{
    ByteLimit, ByteLimitSink, CallOptions, DriverError, EditorSession, ResultSink, RowLimit, RunOptions, RunSummary,
    SessionControl, TransactionState, UnsupportedFeature, UserSql,
};
use tablepro_session::runtime::catch_panic;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::row_stream::{EngineRowStream, EngineStreamPart, RunClock, StreamSink, finished};
use super::session::{EngineSession, Shared, Streaming};
use super::value::EngineParameter;
use crate::cancel_token::{CancelToken, token};
use crate::editor::{RunSettings, explain_variant, explained_text, start_run};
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
    // ERROR or WARNING. With parameters `sql` is one statement that has a `?` for each.
    pub fn run(
        &self,
        sql: String,
        parameters: Vec<EngineParameter>,
        settings: RunSettings,
        listener: Box<dyn RunListener>,
    ) -> Arc<QueryRun> {
        let shared = self.shared.clone();
        start_run(&self.tasks, settings, listener, move |options, sink| async move {
            let (editor, options, sink) = shared.ready(options, sink).await?;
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
        let ended = CancellationToken::new();
        shared.starts_streaming(Streaming {
            cancel: cancel.clone(),
            ended: ended.clone(),
        });
        drop(self.tasks.spawn_task(async move {
            let ended = ended.drop_guard();
            let clock = Arc::new(RunClock::new());
            let running = shared.stream(sql, parameters, options, &sender, limit, &clock);
            let (outcome, transaction) = match catch_panic(running).await {
                Ok(result) => RunOutcome::with_transaction(result),
                Err(panic) => (
                    CoreError::failed("ffi.panicked", format!("the run panicked: {panic}")).into(),
                    TransactionStateTag::Unknown,
                ),
            };
            // The app may never take the last part, and the session is free by now.
            drop(ended);
            let _ = sender.send(finished(clock.outcome(outcome), transaction)).await;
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
        let variant = explain_variant(shared.driver.id(), &variant_id);
        let grammar = shared.connection.dialect().grammar();
        let statement = explained_text(&statement, variant, grammar).to_owned();
        start_run(&self.tasks, settings, listener, move |options, sink| async move {
            let variant = variant.ok_or(DriverError::Unsupported {
                feature: UnsupportedFeature::QueryPlan,
            })?;
            let (editor, options, sink) = shared.ready(options, sink).await?;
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
        on_runtime(&self.tasks, async move {
            let editor = shared.editor(&cancel).await?;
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
        on_runtime(&self.tasks, async move {
            shared.streams_let_go(&cancel).await?;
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
        on_runtime(&self.tasks, async move {
            // No session yet is no transaction yet.
            let Some(editor) = shared.opened_editor() else {
                return Ok(());
            };
            shared.streams_let_go(&cancel).await?;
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
        sql: String,
        parameters: Vec<EngineParameter>,
        options: RunOptions,
        parts: &mpsc::Sender<EngineStreamPart>,
        limit: Option<Duration>,
        clock: &Arc<RunClock>,
    ) -> Result<RunSummary, CoreError> {
        let editor = self.editor(&options.cancel).await?;
        let cancel = options.cancel.clone();
        let sink = StreamSink::new(parts.clone(), &options, clock.clone());
        let sink = Box::new(ByteLimitSink::new(Box::new(sink), options.byte_limit));
        let running = self.run(&*editor, sql, parameters, options, sink);
        match limit.or_else(|| self.statement_timeout()) {
            None => running.await,
            Some(limit) => tokio::select! {
                ended = running => ended,
                never = clock.enforce(limit, &cancel) => match never {},
            },
        }
    }

    async fn ready(
        &self,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<(Arc<dyn EditorSession>, RunOptions, Box<dyn ResultSink>), DriverError> {
        let editor = self.editor(&options.cancel).await?;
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
