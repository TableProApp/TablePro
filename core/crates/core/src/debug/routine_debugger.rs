use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use super::{DebugError, DebugPlan, DebugRequest, DebugSession, DebugTarget};
use crate::CallOptions;
use crate::meta::ObjectKind;

#[async_trait]
pub trait RoutineDebugger: Send + Sync {
    // For a routine of the sidebar, without asking the server. None when this kind of object cannot be debugged.
    fn debug_target(&self, schema: Option<&str>, name: &str, kind: ObjectKind) -> Option<DebugTarget>;

    async fn debug_targets(&self, schema: Option<&str>, options: CallOptions) -> Result<Vec<DebugTarget>, DebugError>;

    // Fails with `PrivilegeMissing` when the login may not debug the target.
    async fn prepare_debug(&self, target: &DebugTarget, options: CallOptions) -> Result<DebugPlan, DebugError>;

    // Opens the session's own connections and holds the routine before its first line. A cancelled start ends what it
    // began as `DebugSession::stop` does, then fails with `DriverError::Cancelled`.
    async fn start_debug(
        &self,
        request: DebugRequest,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn DebugSession>, DebugError>;
}
