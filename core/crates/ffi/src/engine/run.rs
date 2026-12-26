use std::sync::Arc;
use std::time::Duration;

use tablepro_core::app_sql::{AppParameter, fill_placeholders};
use tablepro_core::{
    ByteLimitSink, CallOptions, DriverError, EditorSession, ResultSink, RunOptions, RunSummary, SessionControl,
    TransactionState, UnsupportedFeature, UserSql,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::session::{EngineSession, Shared};
use super::value::EngineParameter;
use crate::cancel_token::{CancelToken, token};
use crate::editor::{RunSettings, explain_variant, explained_text, start_run};
use crate::error::CoreError;
use crate::run::{QueryRun, RunListener, TransactionStateTag};
use crate::runtime::on_runtime;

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
            if parameters.is_empty() {
                return Ok::<RunSummary, CoreError>(editor.run(UserSql::new(sql), options, sink).await?);
            }
            let parameters: Vec<AppParameter> = parameters.into_iter().map(Into::into).collect();
            let statement = fill_placeholders(&*shared.connection.dialect(), &sql, &parameters)?;
            Ok(control(&*editor)?.run_statement(statement, options, sink).await?)
        })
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
