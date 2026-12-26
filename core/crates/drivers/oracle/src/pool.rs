use std::sync::Arc;
use std::time::Duration;

use deadpool::Runtime;
use deadpool::managed::{Manager, Metrics, Pool, RecycleResult, Timeouts};
use tablepro_core::{DriverError, LivenessPolicy};
use tokio_util::sync::CancellationToken;

use crate::endpoint::OracleEndpoint;
use crate::link::OracleLink;

pub const WORKSPACE_POOL_MAX_SIZE: usize = 4;

pub(crate) type OraclePool = Pool<LinkManager>;

pub(crate) struct LinkManager {
    endpoint: Arc<OracleEndpoint>,
}

impl Manager for LinkManager {
    type Type = OracleLink;
    type Error = DriverError;

    async fn create(&self) -> Result<OracleLink, DriverError> {
        self.endpoint.open_workspace(&CancellationToken::new()).await
    }

    // One round trip that finds a dead connection and ends a transaction a read left open.
    async fn recycle(&self, link: &mut OracleLink, _: &Metrics) -> RecycleResult<DriverError> {
        Ok(link.roll_back().await?)
    }
}

pub(crate) fn build_pool(endpoint: Arc<OracleEndpoint>) -> Result<OraclePool, DriverError> {
    let timeouts = workspace_timeouts(endpoint.liveness());
    Pool::builder(LinkManager { endpoint })
        .max_size(WORKSPACE_POOL_MAX_SIZE)
        .wait_timeout(timeouts.wait)
        .create_timeout(timeouts.create)
        .recycle_timeout(timeouts.recycle)
        .runtime(Runtime::Tokio1)
        .build()
        .map_err(|error| DriverError::Protocol(error.to_string()))
}

pub(crate) fn workspace_timeouts(liveness: &LivenessPolicy) -> Timeouts {
    Timeouts {
        wait: Some(liveness.pool_wait),
        create: Some(liveness.connect_timeout + liveness.login_timeout),
        recycle: Some(liveness.probe_timeout),
    }
}

pub(crate) fn probe_timeouts(liveness: &LivenessPolicy) -> Timeouts {
    Timeouts {
        wait: Some(Duration::ZERO),
        ..workspace_timeouts(liveness)
    }
}
