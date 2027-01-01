// A server that has live editing and no log: what an app does around its sessions needs no more.

use async_trait::async_trait;
use tablepro_keys::encoding::{LiveLogId, LiveSessionId};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::SnapshotHead;
use tablepro_sync::api::ids::EpochId;
use tablepro_sync::api::transport::{DpopKey, TransportError};
use tablepro_sync::live::{JoinLive, Joined, LiveTransport, LogPage, NotTaken, QueryPlace, SentBatch};

use super::FakeClient;

fn no_log<T>() -> Result<T, NotTaken> {
    Err(TransportError::NotFound.into())
}

#[async_trait]
impl LiveTransport for FakeClient {
    async fn join_live(&self, _: &QueryPlace, _: JoinLive, _: &DpopKey) -> Result<Joined, NotTaken> {
        no_log()
    }

    async fn read_live(&self, _: &QueryPlace, _: LiveLogId, _: Option<u64>, _: &DpopKey) -> Result<LogPage, NotTaken> {
        no_log()
    }

    async fn send_live(
        &self,
        _: &QueryPlace,
        _: LiveLogId,
        _: LiveSessionId,
        _: &SentBatch,
        _: &DpopKey,
    ) -> Result<(EpochId, u64), NotTaken> {
        no_log()
    }

    async fn put_live_snapshot(
        &self,
        _: &QueryPlace,
        _: LiveLogId,
        _: &SnapshotHead,
        _: &Sealed,
        _: &DpopKey,
    ) -> Result<(), NotTaken> {
        no_log()
    }

    async fn show_live(
        &self,
        _: &QueryPlace,
        _: Option<LiveLogId>,
        _: LiveSessionId,
        _: &Sealed,
        _: &DpopKey,
    ) -> Result<(), NotTaken> {
        no_log()
    }

    async fn end_live(&self, _: &QueryPlace, _: LiveLogId, _: &DpopKey) -> Result<(), NotTaken> {
        no_log()
    }
}
