// What a session asks of the server (0164): `/v2/sync/scopes/{vault}/records/library_query/{id}/live`, and the events of
// the queries a stream follows.

use async_trait::async_trait;
use tablepro_keys::encoding::{LiveLogId, LiveSessionId};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::{Sender, SnapshotHead};

use super::draft::SentBatch;
use super::session::{LogName, Numbered, Refused};
use super::store::QueryPlace;
use crate::api::ids::EpochId;
use crate::api::transport::{DpopKey, TransportError};

// A server lists it to a sign-in that may edit together, and a vault that takes it says so in its scope.
pub const LIVE_EDITING: &str = "live_editing";

// The most queries one stream follows.
pub const MOST_FOLLOWED: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinLive {
    pub session: LiveSessionId,
    // The newest this build knows.
    pub format: u32,
    // The session of ours that this one goes on from. The server ends it first.
    pub replaces: Option<LiveSessionId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogState {
    // This session sends the snapshot at 0 now.
    New,
    // Another one does, within 30 seconds. Join again after a moment.
    Starting,
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Joined {
    pub name: LogName,
    pub state: LogState,
    // A batch of the replaced session has a number up to this one, or never gets one.
    pub number: u64,
    pub mark: u64,
    // For `LiveSession::take_over`. None from a server that doesn't say.
    pub had_ended: Option<bool>,
}

// Someone's cursor in the log, or without a log only that they have the query open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub log: Option<LiveLogId>,
    pub from: Sender,
    pub sealed: Sealed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogPage {
    pub epoch: EpochId,
    pub number: u64,
    pub mark: u64,
    // The newest one, when the read didn't start after a number.
    pub snapshot: Option<(SnapshotHead, Sealed)>,
    pub batches: Vec<Numbered>,
    // There is more: read again after the last of `batches`. `number` is the log's end only without it.
    pub more: bool,
    pub shown: Vec<Shown>,
}

// Why a call did nothing. `why` is what the session goes by, `error` what the app shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotTaken {
    pub why: Refused,
    pub error: TransportError,
    // With `live_format`: the newest one the server takes.
    pub format: Option<u32>,
}

impl NotTaken {
    // Somebody else's log has no snapshot yet.
    pub(crate) fn is_starting(&self) -> bool {
        matches!(&self.error, TransportError::Server { code, .. } if code == "live_starting")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveEvent {
    pub query: QueryPlace,
    pub epoch: Option<EpochId>,
    pub log: Option<LiveLogId>,
    pub news: LiveNews,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveNews {
    Batch(Numbered),
    Shown(Shown),
    // The log began or has a new snapshot, or an event was left out. Without a number, or with one this device doesn't
    // have yet, read the log.
    Moved { number: Option<u64> },
    Ended,
    // The stream opened without the query. The server gives one reason for all, and the log's own answer has the real one.
    Refused,
}

#[derive(Clone)]
pub struct Follow {
    pub queries: Vec<QueryPlace>,
    pub proof: DpopKey,
}

#[async_trait]
pub trait LiveTransport: Send + Sync {
    async fn join_live(&self, query: &QueryPlace, join: JoinLive, proof: &DpopKey) -> Result<Joined, NotTaken>;

    // After the number of the last batch the device has, or from the newest snapshot.
    async fn read_live(
        &self,
        query: &QueryPlace,
        log: LiveLogId,
        after: Option<u64>,
        proof: &DpopKey,
    ) -> Result<LogPage, NotTaken>;

    // The batch's number, and the epoch its log is in.
    async fn send_live(
        &self,
        query: &QueryPlace,
        log: LiveLogId,
        session: LiveSessionId,
        batch: &SentBatch,
        proof: &DpopKey,
    ) -> Result<(EpochId, u64), NotTaken>;

    async fn put_live_snapshot(
        &self,
        query: &QueryPlace,
        log: LiveLogId,
        head: &SnapshotHead,
        sealed: &Sealed,
        proof: &DpopKey,
    ) -> Result<(), NotTaken>;

    // Without a log it says only that the query is open here.
    async fn show_live(
        &self,
        query: &QueryPlace,
        log: Option<LiveLogId>,
        session: LiveSessionId,
        sealed: &Sealed,
        proof: &DpopKey,
    ) -> Result<(), NotTaken>;

    // For the vault's Owner and Admins: everyone's log is over, and the next one starts afresh.
    async fn end_live(&self, query: &QueryPlace, log: LiveLogId, proof: &DpopKey) -> Result<(), NotTaken>;
}
