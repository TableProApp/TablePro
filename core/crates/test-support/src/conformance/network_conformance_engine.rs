use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{ConnectOptions, EditorSession, LivenessPolicy, WorkspaceSettings};

use crate::FaultTransport;
use crate::conformance::support::count_running;
use crate::conformance::{ConformanceEngine, ConformanceFailure};

/// An engine reached over the network, whose route a case can break.
#[async_trait]
pub trait NetworkConformanceEngine: ConformanceEngine {
    /// Options whose transport is the returned `FaultTransport`, so the
    /// case can drop the route under a live connection.
    async fn faulty_connect_options(
        &self,
        settings: WorkspaceSettings,
        liveness: LivenessPolicy,
    ) -> Result<(ConnectOptions, Arc<FaultTransport>), ConformanceFailure>;
}

/// A network engine with a stop of its own, whose server can be asked
/// what is still running, so a case can see the stop reach it.
#[async_trait]
pub trait ServerStopEngine: NetworkConformanceEngine {
    /// How many statements carrying `marker` the server is running.
    /// `monitor` is a session of the case's own to ask through.
    async fn running_statements(&self, monitor: &dyn EditorSession, marker: &str) -> Result<u64, ConformanceFailure>;
}

/// A server that lists the statements it runs, which is most of them. One
/// that does not implements `ServerStopEngine` itself.
pub trait StatementListEngine: NetworkConformanceEngine {
    /// A query returning one integer: how many statements carrying
    /// `marker` the server is running, not counting itself.
    fn running_statement_count_sql(&self, marker: &str) -> String;
}

#[async_trait]
impl<E: StatementListEngine> ServerStopEngine for E {
    async fn running_statements(&self, monitor: &dyn EditorSession, marker: &str) -> Result<u64, ConformanceFailure> {
        count_running(monitor, &self.running_statement_count_sql(marker)).await
    }
}
