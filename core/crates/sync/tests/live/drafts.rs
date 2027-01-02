// The draft file (0164, The draft on the device): nothing exists before the first draft, a key that is lost reads as no
// draft, and one that is only out of reach doesn't.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sqlx::ConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use tablepro_keys::encoding::{AccountId, LiveLogId, LiveSessionId, Origin, TeamId, Version};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::{Adoption, Sender};
use tablepro_sync::api::device_store::{DeviceItem, DeviceStoreError, HostDeviceStore};
use tablepro_sync::api::error::StateError;
use tablepro_sync::api::ids::EpochId;
use tablepro_sync::live::{Draft, HeldDraft, LiveDrafts, QueryPlace, SentBatch, Stored};
use tablepro_sync_testing::device_store::FakeDeviceStore;
use uuid::Uuid;
use zeroize::Zeroizing;

const TYPED: &str = "SELECT nobody_else_reads_this";

struct Device {
    dir: tempfile::TempDir,
    store: Arc<FakeDeviceStore>,
}

fn origin() -> Origin {
    Origin::parse("https://api.tablepro.app").unwrap()
}

fn account() -> AccountId {
    AccountId(Uuid::from_u128(1))
}

fn item() -> DeviceItem {
    DeviceItem::LiveDraftKey {
        origin: origin(),
        account: account(),
    }
}

impl Device {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            store: Arc::new(FakeDeviceStore::new()),
        }
    }

    // As each start of the app opens them.
    fn drafts(&self) -> LiveDrafts {
        self.drafts_of(account())
    }

    fn drafts_of(&self, account: AccountId) -> LiveDrafts {
        let store = Arc::clone(&self.store) as Arc<dyn HostDeviceStore>;
        LiveDrafts::at(self.dir.path(), origin(), account, store)
    }

    async fn with(places: &[(&QueryPlace, bool)]) -> Self {
        let device = Self::new();
        let drafts = device.drafts();
        for (place, unsent) in places {
            drafts.save(place, &draft(*unsent)).await.unwrap();
        }
        drafts.close().await;
        device
    }

    async fn sql(&self, statement: &'static str) {
        let options = SqliteConnectOptions::new().filename(self.drafts().path());
        let mut connection = options.connect().await.unwrap();
        sqlx::query(statement).execute(&mut connection).await.unwrap();
        sqlx::Connection::close(connection).await.unwrap();
    }
}

fn query(vault: u128, name: &str) -> QueryPlace {
    QueryPlace {
        vault: TeamId(Uuid::from_u128(vault)),
        record_id: name.to_owned(),
    }
}

fn draft(unsent: bool) -> Draft {
    Draft {
        epoch: EpochId(Uuid::from_u128(7)),
        log: LiveLogId(Uuid::from_u128(8)),
        format: 1,
        session: LiveSessionId(Uuid::from_u128(9)),
        state: TYPED.as_bytes().to_vec(),
        chain: vec![1, 2, 3],
        saving: vec![[4; 32], [5; 32]],
        save: Some([6; 32]),
        sending: Some(SentBatch {
            count: (1 << 53) - 1,
            after: 6,
            mark: true,
            adopts: Some(("a tag".to_owned(), 3)),
            sealed: Sealed {
                kv: Version::new(2).unwrap(),
                nonce: [6; 12],
                ct: vec![7; 80],
            },
        }),
        unsent,
    }
}

fn stored(draft: Draft) -> Stored {
    Stored::Draft(Box::new(draft))
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

fn holds(device: &Device, text: &str) -> bool {
    files(device.dir.path()).iter().any(|path| {
        let bytes = std::fs::read(path).unwrap();
        bytes.windows(text.len()).any(|window| window == text.as_bytes())
    })
}

#[tokio::test]
async fn an_app_that_never_edits_together_gets_no_file_and_no_key() {
    let device = Device::new();
    device.store.fail_next(DeviceStoreError::Locked);
    let drafts = device.drafts();

    assert_eq!(drafts.load(&query(1, "a")).await.unwrap(), Stored::Nothing);
    assert_eq!(drafts.held().await.unwrap(), Vec::new());
    drafts.discard(&query(1, "a")).await.unwrap();
    drafts.discard_vault(TeamId(Uuid::from_u128(1))).await.unwrap();

    assert!(files(device.dir.path()).is_empty());
    assert!(device.store.is_empty());
    // The failure still waits: nothing asked the store.
    assert_eq!(drafts.erase().await.unwrap_err().code(), "sync.device_store.locked");
    drafts.erase().await.unwrap();
    assert!(files(device.dir.path()).is_empty());
}

#[tokio::test]
async fn of_two_processes_that_start_the_first_draft_only_one_makes_the_key() {
    let place = query(1, "a");
    let device = Device::new();
    let (first, second) = (device.drafts(), device.drafts());
    let write = device
        .store
        .hold_write(|item| matches!(item, DeviceItem::LiveDraftKey { .. }), 1);
    let theirs = draft(false);

    let both = async {
        write.landed.await.unwrap();
        let saved = second.save(&place, &theirs).await;
        let erased = second.erase().await;
        write.release.send(()).unwrap();
        (saved, erased)
    };
    let mine = draft(true);
    let (saved, (refused, erased)) = tokio::join!(first.save(&place, &mine), both);

    saved.unwrap();
    assert_eq!(refused.unwrap_err().code(), StateError::Busy.code());
    assert_eq!(erased.unwrap_err().code(), StateError::Busy.code());
    assert_eq!(second.load(&place).await.unwrap_err().code(), StateError::Busy.code());
    first.close().await;
    assert_eq!(second.load(&place).await.unwrap(), stored(draft(true)));
}

#[tokio::test]
async fn a_session_keeps_the_drafts_to_itself_before_anything_is_written() {
    let place = query(1, "a");
    let device = Device::new();
    let (first, second) = (device.drafts(), device.drafts());
    first.hold().await.unwrap();

    assert_eq!(second.hold().await.unwrap_err().code(), StateError::Busy.code());
    assert_eq!(
        second.save(&place, &draft(true)).await.unwrap_err().code(),
        StateError::Busy.code()
    );
    assert!(!first.path().exists());
    assert!(!device.store.holds(&item()));

    // There is nothing to erase yet, and the next app gets in all the same.
    first.erase().await.unwrap();
    second.hold().await.unwrap();
}

#[tokio::test]
async fn a_row_no_build_writes_takes_no_other_draft_with_it() {
    for change in [
        "UPDATE drafts SET vault = x'01' WHERE query = 'b'",
        "UPDATE drafts SET ct = 'x' WHERE query = 'b'",
    ] {
        let place = query(1, "a");
        let device = Device::with(&[(&place, true), (&query(1, "b"), true)]).await;
        device.sql(change).await;
        let drafts = device.drafts();
        let held = HeldDraft {
            place: place.clone(),
            unsent: true,
        };

        assert_eq!(drafts.held().await.unwrap(), vec![held], "{change}");
        assert_eq!(drafts.load(&query(1, "b")).await.unwrap(), Stored::Nothing, "{change}");
        assert_eq!(drafts.load(&place).await.unwrap(), stored(draft(true)), "{change}");
    }
}

#[tokio::test]
async fn a_draft_comes_back_whole_after_a_restart_and_only_sealed_in_the_file() {
    let place = query(1, "a");
    let device = Device::with(&[(&place, true)]).await;

    assert!(!holds(&device, TYPED));
    assert!(!holds(&device, "a tag"));
    assert!(device.store.holds(&item()));
    assert_eq!(device.drafts().load(&place).await.unwrap(), stored(draft(true)));
}

#[tokio::test]
async fn the_newest_draft_of_a_query_replaces_the_last() {
    let (place, other) = (query(1, "a"), query(1, "b"));
    let device = Device::with(&[(&place, true), (&other, true)]).await;
    let drafts = device.drafts();
    let newer = Draft {
        sending: None,
        saving: Vec::new(),
        ..draft(false)
    };

    drafts.save(&place, &newer).await.unwrap();

    assert_eq!(drafts.load(&place).await.unwrap(), stored(newer));
    assert_eq!(drafts.load(&other).await.unwrap(), stored(draft(true)));
}

#[test]
fn the_batch_that_goes_out_again_has_the_head_it_was_sealed_with() {
    let sent = draft(true).sending.unwrap();
    let session = LiveSessionId(Uuid::from_u128(9));

    let head = sent.head(account(), session);

    let from = Sender {
        account: account(),
        session,
    };
    assert_eq!(
        (head.from, head.count, head.after, head.mark),
        (from, (1 << 53) - 1, 6, true)
    );
    assert_eq!(head.adopts, Some(Adoption::new("a tag", 3)));
}

#[test]
fn a_draft_prints_no_text() {
    let printed = format!("{:?}", draft(true));

    assert!(!printed.contains("nobody"), "{printed}");
    assert!(!printed.contains(&format!("{:?}", TYPED.as_bytes())), "{printed}");
}

#[tokio::test]
async fn a_lost_key_reads_as_no_draft_and_the_next_one_starts_afresh() {
    for lost in [None, Some(vec![1_u8; 31]), Some(vec![1_u8; 32])] {
        let (place, other) = (query(1, "a"), query(1, "b"));
        let device = Device::with(&[(&place, true), (&other, true)]).await;
        match lost.clone() {
            None => device.store.delete(item()).await.unwrap(),
            Some(bytes) => device.store.store(item(), Zeroizing::new(bytes)).await.unwrap(),
        }
        let drafts = device.drafts();

        assert_eq!(drafts.load(&place).await.unwrap(), Stored::Nothing, "{lost:?}");
        assert_eq!(drafts.held().await.unwrap(), Vec::new(), "{lost:?}");

        drafts.save(&place, &draft(false)).await.unwrap();
        drafts.close().await;

        assert_eq!(
            device.drafts().load(&place).await.unwrap(),
            stored(draft(false)),
            "{lost:?}"
        );
        assert_eq!(device.drafts().load(&other).await.unwrap(), Stored::Nothing, "{lost:?}");
    }
}

#[tokio::test]
async fn a_key_that_is_only_out_of_reach_takes_no_draft_away() {
    for error in [
        DeviceStoreError::Locked,
        DeviceStoreError::Unavailable {
            detail: "no answer".to_owned(),
        },
    ] {
        let place = query(1, "a");
        let device = Device::with(&[(&place, true)]).await;
        let drafts = device.drafts();

        device.store.fail_next(error.clone());
        assert_eq!(drafts.load(&place).await.unwrap_err().code(), error.code());
        device.store.fail_next(error.clone());
        assert_eq!(drafts.held().await.unwrap_err().code(), error.code());
        device.store.fail_next(error.clone());
        assert_eq!(
            drafts.save(&place, &draft(false)).await.unwrap_err().code(),
            error.code()
        );

        assert_eq!(drafts.load(&place).await.unwrap(), stored(draft(true)));
    }
}

#[tokio::test]
async fn a_file_that_is_no_database_reads_as_no_draft() {
    let place = query(1, "a");
    let device = Device::with(&[(&place, true)]).await;
    let garbage = || std::fs::write(device.drafts().path(), vec![0x5a; 8192]).unwrap();

    garbage();
    assert_eq!(device.drafts().load(&place).await.unwrap(), Stored::Nothing);
    garbage();
    assert_eq!(device.drafts().held().await.unwrap(), Vec::new());
    garbage();
    device.drafts().discard(&place).await.unwrap();
    garbage();
    let drafts = device.drafts();
    drafts.save(&place, &draft(true)).await.unwrap();
    assert_eq!(drafts.load(&place).await.unwrap(), stored(draft(true)));
}

#[tokio::test]
async fn a_row_moved_to_another_query_or_changed_does_not_open() {
    for change in [
        "UPDATE drafts SET query = 'b'",
        "UPDATE drafts SET vault = x'00000000000000000000000000000002'",
        "UPDATE drafts SET ct = zeroblob(length(ct))",
        "UPDATE drafts SET nonce = x'00'",
    ] {
        let device = Device::with(&[(&query(1, "a"), true)]).await;
        device.sql(change).await;
        let drafts = device.drafts();

        for place in [query(1, "a"), query(1, "b"), query(2, "a")] {
            assert_eq!(drafts.load(&place).await.unwrap(), Stored::Nothing, "{change}");
        }
        assert_eq!(drafts.held().await.unwrap(), Vec::new(), "{change}");
    }
}

#[tokio::test]
async fn a_later_build_s_draft_is_kept_and_counts_as_unsent() {
    let place = query(1, "a");
    let device = Device::with(&[(&place, false)]).await;
    device.sql("UPDATE drafts SET format = 2").await;
    let drafts = device.drafts();

    assert_eq!(drafts.load(&place).await.unwrap(), Stored::Newer);
    let refused = drafts.save(&place, &draft(true)).await.unwrap_err();
    assert_eq!(refused.code(), "sync.state.newer_format");

    assert_eq!(drafts.load(&place).await.unwrap(), Stored::Newer);
    let held = HeldDraft { place, unsent: true };
    assert_eq!(drafts.held().await.unwrap(), vec![held]);
}

#[tokio::test]
async fn drafts_go_one_by_one_and_by_vault() {
    let places = [query(1, "a"), query(1, "b"), query(2, "a"), query(2, "b")];
    let device = Device::with(&[
        (&places[0], true),
        (&places[1], false),
        (&places[2], true),
        (&places[3], false),
    ])
    .await;
    let drafts = device.drafts();
    let held = |of: &[(usize, bool)]| -> Vec<HeldDraft> {
        of.iter()
            .map(|(index, unsent)| HeldDraft {
                place: places[*index].clone(),
                unsent: *unsent,
            })
            .collect()
    };
    assert_eq!(
        drafts.held().await.unwrap(),
        held(&[(0, true), (1, false), (2, true), (3, false)])
    );

    drafts.discard(&places[0]).await.unwrap();
    assert_eq!(drafts.held().await.unwrap(), held(&[(1, false), (2, true), (3, false)]));

    drafts.discard_vault(places[2].vault).await.unwrap();
    assert_eq!(drafts.held().await.unwrap(), held(&[(1, false)]));
}

#[tokio::test]
async fn erasing_takes_the_file_and_the_key_of_this_account_only() {
    let place = query(1, "a");
    let device = Device::with(&[(&place, true)]).await;
    let other = AccountId(Uuid::from_u128(2));
    let theirs = device.drafts_of(other);
    theirs.save(&place, &draft(true)).await.unwrap();
    let drafts = device.drafts();
    drafts.load(&place).await.unwrap();

    drafts.erase().await.unwrap();

    assert!(!device.store.holds(&item()));
    assert!(!drafts.path().exists());
    assert_eq!(drafts.load(&place).await.unwrap(), Stored::Nothing);
    assert_eq!(theirs.load(&place).await.unwrap(), stored(draft(true)));
    drafts.erase().await.unwrap();
}

// A session that stops late would make a new key and a new file after Sign Out.
#[tokio::test]
async fn closed_drafts_take_nothing_until_they_open_again() {
    let place = query(1, "a");
    let device = Device::with(&[(&place, true)]).await;
    let drafts = device.drafts();
    drafts.hold().await.unwrap();
    drafts.close().await;
    drafts.erase().await.unwrap();

    drafts.hold().await.unwrap_err();
    drafts.save(&place, &draft(true)).await.unwrap_err();
    assert!(!drafts.path().exists() && !device.store.holds(&item()));

    drafts.open_again().await;
    drafts.hold().await.unwrap();
    drafts.save(&place, &draft(true)).await.unwrap();
}

// Sign Out takes the key with the account's others, while the app may have the drafts open.
#[tokio::test]
async fn a_draft_from_after_the_next_sign_in_opens_again() {
    let place = query(1, "a");
    let device = Device::with(&[(&place, true)]).await;
    let drafts = device.drafts();
    drafts.load(&place).await.unwrap();

    device.store.delete(item()).await.unwrap();
    drafts.erase().await.unwrap();
    drafts.save(&place, &draft(false)).await.unwrap();
    drafts.close().await;

    assert_eq!(device.drafts().load(&place).await.unwrap(), stored(draft(false)));
}

#[tokio::test]
async fn the_file_goes_also_when_the_key_can_t() {
    let place = query(1, "a");
    let device = Device::with(&[(&place, true)]).await;
    let drafts = device.drafts();
    device.store.fail_next(DeviceStoreError::Locked);

    assert_eq!(drafts.erase().await.unwrap_err().code(), "sync.device_store.locked");

    assert!(!drafts.path().exists());
    drafts.erase().await.unwrap();
    assert!(!device.store.holds(&item()));
}

#[tokio::test]
async fn the_store_lists_the_draft_key_with_the_account_s_others() {
    let device = Device::with(&[(&query(1, "a"), true)]).await;

    assert_eq!(
        device.store.account_items(&origin(), account()).await.unwrap(),
        vec![item()]
    );
}
