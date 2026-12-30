// The real `/v2/sync` transport with a link the test can cut: before a call leaves, after the server took it, or with
// the app killed in between.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId, Version};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{DeviceRowId, ScopeName};
use tablepro_sync::api::scopes::ScopesAnswer;
use tablepro_sync::api::transport::{
    ChangeOp, ClearedKeyDevice, DpopKey, LibraryReadiness, LibrarySeal, Proof, PullRequest, PulledPage, PushAnswer,
    PushBatch, RowKeyDevice, ServiceTransport, Transport, TransportError,
};
use tablepro_sync::http::HttpTransport;
use tokio::sync::Notify;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    // `POST /v2/sync/scopes/{team}/library/seal`.
    Start,
    // A push that seals the team's old items.
    Conversion,
    // A push that carries a new version of the team's key.
    Rotation,
    // A push of what someone changed in the team's library.
    Edit,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    // It never leaves.
    Cut,
    // The server takes it and the answer never comes.
    AnswerLost,
    // The server takes it and the app is gone: the call never returns, and `Wire::reached` does.
    Dies,
    // It waits before it leaves, from `Wire::reached` to `Wire::release`.
    Held,
}

impl Fault {
    fn detail(self) -> &'static str {
        match self {
            Self::Cut => "the rehearsal cut the link",
            Self::AnswerLost => "the rehearsal lost the answer",
            Self::Dies | Self::Held => "no error",
        }
    }

    // Whether this fault is what the call failed of, and not something else that went wrong at that moment.
    pub fn caused(self, error: &SyncError) -> bool {
        matches!(error, SyncError::Transport(TransportError::Network { detail }) if detail == self.detail())
    }
}

pub struct Wire {
    http: HttpTransport,
    offline: AtomicBool,
    armed: Mutex<Option<(Call, Fault)>>,
    reached: Notify,
    released: Notify,
}

fn cut(detail: &str) -> TransportError {
    TransportError::Network {
        detail: detail.to_owned(),
    }
}

impl Wire {
    pub fn new(http: HttpTransport) -> Self {
        Self {
            http,
            offline: AtomicBool::new(false),
            armed: Mutex::new(None),
            reached: Notify::new(),
            released: Notify::new(),
        }
    }

    pub fn set_offline(&self, offline: bool) {
        self.offline.store(offline, Ordering::SeqCst);
    }

    // Once, at the next such call the server does not refuse.
    pub fn arm(&self, call: Call, fault: Fault) {
        *self.armed() = Some((call, fault));
    }

    // A fault that never met its call would leave a step of the rehearsal untested.
    pub fn is_armed(&self) -> bool {
        self.armed().is_some()
    }

    // The armed fault met its call and holds it.
    pub async fn reached(&self) {
        tokio::time::timeout(Duration::from_secs(60), self.reached.notified())
            .await
            .expect("the armed call was never made");
    }

    pub fn release(&self) {
        self.released.notify_one();
    }

    fn armed(&self) -> MutexGuard<'_, Option<(Call, Fault)>> {
        self.armed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn meets(&self, call: Call, fault: Fault) -> bool {
        let mut armed = self.armed();
        let met = *armed == Some((call, fault));
        if met {
            *armed = None;
        }
        met
    }

    async fn leaves(&self, call: Call) -> Result<(), TransportError> {
        if self.offline.load(Ordering::SeqCst) {
            return Err(cut("the computer is offline"));
        }
        if self.meets(call, Fault::Cut) {
            return Err(cut(Fault::Cut.detail()));
        }
        if self.meets(call, Fault::Held) {
            self.reached.notify_one();
            self.released.notified().await;
        }
        Ok(())
    }

    async fn arrives<T>(&self, call: Call, answer: Result<T, TransportError>) -> Result<T, TransportError> {
        if answer.is_ok() && self.meets(call, Fault::AnswerLost) {
            return Err(cut(Fault::AnswerLost.detail()));
        }
        if answer.is_ok() && self.meets(call, Fault::Dies) {
            self.reached.notify_one();
            std::future::pending::<()>().await;
        }
        answer
    }
}

// The server takes 120 calls a minute of a sign-in, which a rehearsal passes and a person's computer does not.
macro_rules! send {
    ($wire:expr, $call:expr, $request:expr) => {{
        $wire.leaves($call).await?;
        let answer = loop {
            match $request.await {
                Err(TransportError::RateLimited { retry_after_ms }) => {
                    tokio::time::sleep(Duration::from_millis(retry_after_ms.unwrap_or(5_000))).await;
                }
                answered => break answered,
            }
        };
        $wire.arrives($call, answer).await
    }};
}

fn kind_of(batch: &PushBatch) -> Call {
    if batch
        .changes
        .iter()
        .any(|change| matches!(change.op, ChangeOp::Convert { .. }))
    {
        Call::Conversion
    } else if matches!(batch.scope, ScopeName::Team(_))
        && batch.changes.iter().any(|change| change.kind.as_str() == "key.version")
    {
        Call::Rotation
    } else if batch
        .changes
        .iter()
        .any(|change| change.kind.as_str().starts_with("library_"))
    {
        Call::Edit
    } else {
        Call::Other
    }
}

#[async_trait]
impl Transport for Wire {
    async fn pull(&self, request: PullRequest) -> Result<PulledPage, TransportError> {
        send!(self, Call::Other, self.http.pull(request.clone()))
    }

    async fn push(&self, batch: PushBatch) -> Result<PushAnswer, TransportError> {
        let call = kind_of(&batch);
        send!(self, call, self.http.push(batch.clone()))
    }
}

#[async_trait]
impl ServiceTransport for Wire {
    async fn scopes(&self, if_none_match: Option<String>, proof: Proof) -> Result<ScopesAnswer, TransportError> {
        send!(
            self,
            Call::Other,
            self.http.scopes(if_none_match.clone(), proof.clone())
        )
    }

    async fn revoke_key_device(&self, proof: DpopKey) -> Result<(), TransportError> {
        send!(self, Call::Other, self.http.revoke_key_device(proof.clone()))
    }

    async fn report_stopped(&self, team: TeamId, version: Version, proof: DpopKey) -> Result<(), TransportError> {
        send!(
            self,
            Call::Other,
            self.http.report_stopped(team, version, proof.clone())
        )
    }

    async fn withdraw_stopped(&self, team: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        send!(self, Call::Other, self.http.withdraw_stopped(team, proof.clone()))
    }

    async fn remove_device_row(
        &self,
        device: DeviceRowId,
        expected: Option<KeyDeviceId>,
        proof: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError> {
        send!(
            self,
            Call::Other,
            self.http.remove_device_row(device.clone(), expected, proof.clone())
        )
    }

    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError> {
        send!(self, Call::Other, self.http.rows_with_key_devices())
    }

    async fn library(&self, team: TeamId, proof: DpopKey) -> Result<LibraryReadiness, TransportError> {
        send!(self, Call::Other, self.http.library(team, proof.clone()))
    }

    async fn seal_library(
        &self,
        team: TeamId,
        marker: Value,
        acknowledged: Vec<AccountId>,
        proof: DpopKey,
    ) -> Result<LibrarySeal, TransportError> {
        send!(
            self,
            Call::Start,
            self.http
                .seal_library(team, marker.clone(), acknowledged.clone(), proof.clone())
        )
    }
}
