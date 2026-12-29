use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::plan::ExplainVariant;
use tablepro_core::{
    ByteLimitSink, CallOptions, CopyInRows, CopyInSummary, DriverError, EditorSession, EditorSessionId,
    EditorSessionState, ResultSink, RunOptions, RunSummary, SessionHeldState, TransactionState, UserSql,
};
use tokio_util::sync::WaitForCancellationFutureOwned;

// Every app opens its editor sessions here, so none can run one without the run's byte limit.
pub(super) struct ByteLimitedEditor {
    inner: Arc<dyn EditorSession>,
}

impl ByteLimitedEditor {
    pub(super) fn wrap(inner: Arc<dyn EditorSession>) -> Arc<dyn EditorSession> {
        Arc::new(Self { inner })
    }
}

#[async_trait]
impl EditorSession for ByteLimitedEditor {
    fn id(&self) -> EditorSessionId {
        self.inner.id()
    }

    fn state(&self) -> EditorSessionState {
        self.inner.state()
    }

    fn lost(&self) -> Option<WaitForCancellationFutureOwned> {
        self.inner.lost()
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let limited = Box::new(ByteLimitSink::new(sink, options.byte_limit));
        self.inner.run(sql, options, limited).await
    }

    async fn transaction_state(&self, options: CallOptions) -> Result<TransactionState, DriverError> {
        self.inner.transaction_state(options).await
    }

    async fn explain_plan(
        &self,
        variant: &ExplainVariant,
        statement: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let limited = Box::new(ByteLimitSink::new(sink, options.byte_limit));
        self.inner.explain_plan(variant, statement, options, limited).await
    }

    async fn copy_in(
        &self,
        statement: UserSql,
        rows: CopyInRows,
        options: RunOptions,
    ) -> Result<CopyInSummary, DriverError> {
        self.inner.copy_in(statement, rows, options).await
    }

    fn database(&self) -> Option<String> {
        self.inner.database()
    }

    async fn use_database(&self, database: &str, options: CallOptions) -> Result<(), DriverError> {
        self.inner.use_database(database, options).await
    }

    fn schema(&self) -> Option<String> {
        self.inner.schema()
    }

    async fn principal_database(&self, options: CallOptions) -> Result<Option<String>, DriverError> {
        self.inner.principal_database(options).await
    }

    async fn use_schema(&self, schema: &str, options: CallOptions) -> Result<(), DriverError> {
        self.inner.use_schema(schema, options).await
    }

    async fn held_state(&self, options: CallOptions) -> Result<SessionHeldState, DriverError> {
        self.inner.held_state(options).await
    }

    async fn reopen(&self, options: CallOptions) -> Result<bool, DriverError> {
        self.inner.reopen(options).await
    }

    async fn close(&self) {
        self.inner.close().await;
    }
}
