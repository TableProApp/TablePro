// Live editing with nobody else in a query, for what is built around a session.
#![expect(clippy::unwrap_used, reason = "constants a test can't go on without")]

use std::path::Path;
use std::sync::{Arc, Weak};

use async_trait::async_trait;
use tablepro_keys::encoding::{AccountId, KeyPurpose, LiveLogId, LiveSessionId, Origin, TeamId, Version};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::keys::{Ed25519Seed, ScopeKey, Signature};
use tablepro_keys::live::SnapshotHead;
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};
use tablepro_sync::SyncError;
use tablepro_sync::api::ids::EpochId;
use tablepro_sync::api::key_flows::{
    AccountFlows, ApprovalFlows, DeviceFlows, HeldVaultKey, KeyFlows, ResetFlows, RestoreFlows, StopFlows, TeamFlows,
};
use tablepro_sync::api::transport::{DpopKey, TransportError};
use tablepro_sync::engine::{Journal, SystemClock, Wake};
use tablepro_sync::live::{
    JoinLive, Joined, LiveDrafts, LiveEditing, LiveFeed, LiveParts, LiveTransport, LogName, LogPage, LogState,
    NotTaken, QueryPlace, SentBatch,
};
use uuid::Uuid;

use crate::FakeDeviceStore;

pub struct AloneOnAQuery {
    pub editing: LiveEditing,
    _keys: Arc<dyn KeyFlows>,
}

impl AloneOnAQuery {
    pub fn at(folder: &Path) -> Self {
        let keys: Arc<dyn KeyFlows> = Arc::new(Keys(ScopeKey::generate().unwrap()));
        let weak: Weak<dyn KeyFlows> = Arc::downgrade(&keys);
        let origin = Origin::parse("https://sync.example.com").unwrap();
        let account = AccountId(Uuid::from_u128(1));
        let editing = LiveEditing::new(LiveParts {
            origin: origin.clone(),
            account,
            transport: Arc::new(Alone),
            keys: weak.clone(),
            drafts: LiveDrafts::at(folder, origin, account, Arc::new(FakeDeviceStore::new())),
            feed: LiveFeed::new(weak),
            journal: Journal::new(Wake::new()),
            clock: Arc::new(SystemClock),
        });
        Self { editing, _keys: keys }
    }
}

// A new log that takes everything.
struct Alone;

#[async_trait]
impl LiveTransport for Alone {
    async fn join_live(&self, _: &QueryPlace, _: JoinLive, _: &DpopKey) -> Result<Joined, NotTaken> {
        Ok(Joined {
            name: LogName {
                epoch: EpochId(Uuid::from_u128(1)),
                log: LiveLogId(Uuid::from_u128(2)),
                format: 1,
            },
            state: LogState::New,
            number: 0,
            mark: 0,
            had_ended: None,
        })
    }

    async fn read_live(&self, _: &QueryPlace, _: LiveLogId, _: Option<u64>, _: &DpopKey) -> Result<LogPage, NotTaken> {
        Err(TransportError::NotFound.into())
    }

    async fn send_live(
        &self,
        _: &QueryPlace,
        _: LiveLogId,
        _: LiveSessionId,
        batch: &SentBatch,
        _: &DpopKey,
    ) -> Result<(EpochId, u64), NotTaken> {
        Ok((EpochId(Uuid::from_u128(1)), batch.count))
    }

    async fn put_live_snapshot(
        &self,
        _: &QueryPlace,
        _: LiveLogId,
        _: &SnapshotHead,
        _: &Sealed,
        _: &DpopKey,
    ) -> Result<(), NotTaken> {
        Ok(())
    }

    async fn show_live(
        &self,
        _: &QueryPlace,
        _: Option<LiveLogId>,
        _: LiveSessionId,
        _: &Sealed,
        _: &DpopKey,
    ) -> Result<(), NotTaken> {
        Ok(())
    }

    async fn end_live(&self, _: &QueryPlace, _: LiveLogId, _: &DpopKey) -> Result<(), NotTaken> {
        Ok(())
    }
}

struct Keys(ScopeKey);

#[async_trait]
impl AccountFlows for Keys {
    async fn dpop_key(&self) -> Result<Option<DpopKey>, SyncError> {
        Ok(Some(DpopKey(Arc::new(Ed25519Seed::from_bytes([7; 32])))))
    }
}

#[async_trait]
impl TeamFlows for Keys {
    async fn vault_sealing_key(&self, vault: TeamId) -> Result<HeldVaultKey, SyncError> {
        let version = Version::new(1).unwrap();
        let record = VersionRecord {
            key: KeyRef {
                owner: vault.0,
                purpose: KeyPurpose::Team,
                version,
            },
            start: Start::Next,
            kid: self.0.kid().unwrap(),
            signer: AccountId(Uuid::from_u128(1)),
            signer_av: version,
            sig: Signature([0; 64]),
        };
        Ok(HeldVaultKey::unverified(record, self.0.clone()))
    }
}

impl ApprovalFlows for Keys {}
impl DeviceFlows for Keys {}
impl ResetFlows for Keys {}
impl RestoreFlows for Keys {}
impl StopFlows for Keys {}
