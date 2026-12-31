use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use tablepro_core::{CallResource, DriverError, EngineStop, StopDelivery};

use crate::endpoint::MemcachedEndpoint;
use crate::link::Link;

/// A small set of idle links the workspace reuses. Memcached speaks one
/// request at a time, so these are not shared the way a multiplexed
/// client's link is: a call takes one, holds it alone, and returns it
/// only if it is still in step.
pub(crate) struct LinkPool {
    endpoint: Arc<MemcachedEndpoint>,
    idle: Mutex<Vec<Link>>,
}

impl LinkPool {
    pub(crate) fn new(endpoint: Arc<MemcachedEndpoint>, first: Link) -> Arc<Self> {
        Arc::new(Self {
            endpoint,
            idle: Mutex::new(vec![first]),
        })
    }

    async fn acquire(&self) -> Result<Link, DriverError> {
        loop {
            let link = self.idle.lock().unwrap_or_else(PoisonError::into_inner).pop();
            match link {
                Some(link) if link.is_reusable() => return Ok(link),
                Some(_) => continue,
                None => return self.endpoint.open().await,
            }
        }
    }

    fn release(&self, link: Link) {
        if link.is_reusable() {
            self.idle.lock().unwrap_or_else(PoisonError::into_inner).push(link);
        }
    }

    pub(crate) fn close(&self) {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

/// One call's hold on a pooled link, filled by the work so the wait for
/// one runs under the call's deadline. A link that is poisoned, or a call
/// abandoned past the grace, is dropped instead of returned.
pub(crate) struct PooledCall {
    pool: Arc<LinkPool>,
    link: Option<Link>,
    abandon: Arc<AtomicBool>,
}

impl PooledCall {
    pub(crate) fn new(pool: Arc<LinkPool>) -> Self {
        Self {
            pool,
            link: None,
            abandon: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) async fn link(&mut self) -> Result<&mut Link, DriverError> {
        let link = match self.link.take() {
            Some(link) => link,
            None => self.pool.acquire().await?,
        };
        Ok(self.link.insert(link))
    }

    fn settle(&mut self, discard: bool) {
        if let Some(link) = self.link.take()
            && !discard
            && !self.abandon.load(Ordering::SeqCst)
        {
            self.pool.release(link);
        }
    }
}

impl Drop for PooledCall {
    fn drop(&mut self) {
        self.settle(false);
    }
}

impl CallResource for PooledCall {
    fn abandon_flag(&self) -> Arc<AtomicBool> {
        self.abandon.clone()
    }

    fn discard(mut self) {
        self.settle(true);
    }
}

/// A call on a link of its own, opened for it and closed with it. Used
/// where a call can run long, as a key listing or an export does, so it
/// never holds a pooled link.
pub(crate) struct OwnLink {
    endpoint: Arc<MemcachedEndpoint>,
    link: Option<Link>,
    abandon: Arc<AtomicBool>,
}

impl OwnLink {
    pub(crate) fn new(endpoint: Arc<MemcachedEndpoint>) -> Self {
        Self {
            endpoint,
            link: None,
            abandon: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) async fn link(&mut self) -> Result<&mut Link, DriverError> {
        let link = match self.link.take() {
            Some(link) => link,
            None => self.endpoint.open().await?,
        };
        Ok(self.link.insert(link))
    }
}

impl CallResource for OwnLink {
    fn abandon_flag(&self) -> Arc<AtomicBool> {
        self.abandon.clone()
    }

    fn discard(self) {}
}

/// Memcached has no out-of-band stop: a stopped call drops its request
/// and the work poisons the link, so nothing is sent to the server and
/// nothing can arrive late.
pub(crate) struct DroppedRequest;

#[async_trait]
impl EngineStop for DroppedRequest {
    fn delivery(&self) -> StopDelivery {
        StopDelivery::InBand
    }

    async fn stop(&self) -> Result<(), DriverError> {
        Ok(())
    }

    fn acknowledged(&self, _error: &DriverError) -> bool {
        false
    }
}
