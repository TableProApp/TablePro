use async_trait::async_trait;

use crate::statement::Statement;
use crate::{CallOptions, DriverError, ResultSink, RunOptions, RunSummary};

// What an app that runs a whole connection on one editor session asks of it beyond running text. An engine that offers
// it says so through `EditorSession::control`.
#[async_trait]
pub trait SessionControl: Send + Sync {
    // Whether the server still answers this session. One that runs something is `EditorSessionBusy`, and one that gave
    // no answer is lost.
    async fn probe(&self, options: CallOptions) -> Result<(), DriverError>;

    // One statement with its parameters, which ends as `EditorSession::run` does.
    async fn run_statement(
        &self,
        statement: Statement,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError>;

    // What runs after this is saved by `commit`, not as each statement ends.
    async fn begin(&self, options: CallOptions) -> Result<(), DriverError>;

    async fn commit(&self, options: CallOptions) -> Result<(), DriverError>;

    async fn roll_back(&self, options: CallOptions) -> Result<(), DriverError>;
}
