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
    NotTaken, OpenTexts, SentBatch,
};
use tablepro_sync_testing::FakeDeviceStore;
use uuid::Uuid;

use super::*;
use crate::runtime;

const SAVED: &str = "select id from orders";

// One query with nobody else in it: a new log that takes everything.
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
        Ok(HeldVaultKey {
            record: VersionRecord {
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
            },
            key: self.0.clone(),
        })
    }
}

impl ApprovalFlows for Keys {}
impl DeviceFlows for Keys {}
impl ResetFlows for Keys {}
impl RestoreFlows for Keys {}
impl StopFlows for Keys {}

struct Silent;

impl LiveQueryListener for Silent {
    fn live_query_changed(&self) {}
}

// The object the apps hold, with the real session behind it.
struct Opened {
    query: VaultLiveQuery,
    _editing: LiveEditing,
    _keys: Arc<dyn KeyFlows>,
    _folder: tempfile::TempDir,
}

async fn opened() -> Opened {
    let folder = tempfile::tempdir().unwrap();
    let keys: Arc<dyn KeyFlows> = Arc::new(Keys(ScopeKey::generate().unwrap()));
    let weak: Weak<dyn KeyFlows> = Arc::downgrade(&keys);
    let origin = Origin::parse("https://sync.example.com").unwrap();
    let account = AccountId(Uuid::from_u128(1));
    let editing = LiveEditing::new(LiveParts {
        origin: origin.clone(),
        account,
        transport: Arc::new(Alone),
        keys: weak.clone(),
        drafts: LiveDrafts::at(folder.path(), origin, account, Arc::new(FakeDeviceStore::new())),
        feed: LiveFeed::new(weak),
        journal: Journal::new(Wake::new()),
        clock: Arc::new(SystemClock),
    });
    let place = QueryPlace {
        vault: TeamId(Uuid::from_u128(3)),
        record_id: "a query".to_owned(),
    };
    let texts = OpenTexts {
        saved: SAVED,
        change_tag: "first",
        waiting: None,
        tab: SAVED,
    };
    let listener = Arc::new(Listener(Box::new(Silent)));
    let live = editing.open(place.clone(), texts, listener).await.unwrap();
    let query = tablepro_sync_host::live::VaultLiveQuery::without_engine(live, place);
    Opened {
        query: VaultLiveQuery {
            tasks: runtime::tasks().unwrap(),
            query: Arc::new(query),
        },
        _editing: editing,
        _keys: keys,
        _folder: folder,
    }
}

fn edit(at: u32, delete: u32, insert: &str) -> LiveEditInfo {
    LiveEditInfo {
        at,
        delete,
        insert: insert.encode_utf16().collect(),
    }
}

// With a length read as an end, the step took what stands behind the word with it.
#[tokio::test]
async fn undo_after_an_input_method_s_word_takes_out_that_word_only() {
    let opened = opened().await;
    let query = &opened.query;
    assert_eq!(query.attach(), SAVED);
    query.edited(vec![edit(7, 0, "me")], LiveUndoStepTag::Unrecorded);
    query.edited(vec![edit(7, 2, "mã ")], LiveUndoStepTag::Unrecorded);

    query.accepted(vec![LiveRangeInfo { start: 7, end: 10 }], false);

    assert_eq!(query.undo(), Some(vec![edit(7, 3, "")]));
    assert_eq!(query.attach(), SAVED);
}

#[test]
fn what_someone_typed_is_in_no_debug_text() {
    let typed = "select password";
    let unsent = UnsentLiveTextInfo {
        vault: "v".to_owned(),
        query_id: "q".to_owned(),
        text: Some(typed.to_owned()),
        blocked: None,
    };
    let step = LiveStepInfo {
        edits: vec![edit(0, 0, typed)],
    };
    let units = format!("{:?}", typed.encode_utf16().collect::<Vec<_>>());
    for shown in [format!("{unsent:?}"), format!("{step:?}")] {
        assert!(!shown.contains(typed) && !shown.contains(&units), "{shown}");
    }
}
