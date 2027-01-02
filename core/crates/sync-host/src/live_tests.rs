// What is left of a live session on this device, through the host the apps open (0164).

use tablepro_keys::encoding::{LiveLogId, LiveSessionId};
use tablepro_sync::api::ids::EpochId;
use tablepro_sync::live::{Draft, LiveDrafts, QueryPlace};

use super::*;
use crate::live::LiveTextBlock;

fn place(vault: TeamId, id: &str) -> QueryPlace {
    QueryPlace {
        vault,
        record_id: id.to_owned(),
    }
}

fn drafts(rig: &Rig) -> LiveDrafts {
    let device_store = Arc::clone(&rig.device_store) as Arc<dyn HostDeviceStore>;
    LiveDrafts::new(&rig.paths, Origin::parse(ORIGIN).unwrap(), who(), device_store)
}

// As when the app closed before the typing went out.
async fn leave_drafts(rig: &Rig, places: &[(QueryPlace, bool)]) {
    let drafts = drafts(rig);
    drafts.hold().await.unwrap();
    for (place, unsent) in places {
        let draft = Draft {
            epoch: EpochId(Uuid::from_u128(1)),
            log: LiveLogId(Uuid::from_u128(2)),
            format: 1,
            session: LiveSessionId(Uuid::from_u128(3)),
            state: vec![1],
            chain: vec![1],
            saving: Vec::new(),
            save: None,
            sending: None,
            unsent: *unsent,
        };
        drafts.save(place, &draft).await.unwrap();
    }
    drafts.close().await;
}

type Blocked = (QueryPlace, Option<LiveTextBlock>);

fn sorted(mut texts: Vec<Blocked>) -> Vec<Blocked> {
    texts.sort_by_key(|(place, _)| (place.vault, place.record_id.clone()));
    texts
}

async fn blocked(host: &SyncHost) -> Vec<Blocked> {
    let texts = host.engine().await.unwrap().unsent_live_texts().await.unwrap();
    sorted(texts.into_iter().map(|text| (text.place, text.blocked)).collect())
}

async fn together(host: &SyncHost, together: bool) {
    until("the vault says whether people may edit together", async || {
        host.wake(PassReason::Person);
        let engine = host.engine().await.unwrap();
        let pulled = engine
            .sync
            .saved_vault_query(team(), &query().id)
            .await
            .unwrap()
            .is_some();
        pulled && engine.can_edit_together(team()) == together
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_never_went_out_says_why_it_can_t_and_goes_when_discarded_or_at_sign_out() {
    let rig = Rig::new().await;
    rig.server.set_live_editing(team(), true);
    let lost = TeamId(Uuid::from_u128(0xFF));
    let (mine, deleted, gone) = (
        place(team(), &query().id),
        place(team(), &Uuid::from_u128(4).to_string()),
        place(lost, &query().id),
    );
    let sent = place(lost, &Uuid::from_u128(5).to_string());
    let left = [
        (mine.clone(), true),
        (deleted.clone(), true),
        (gone.clone(), true),
        (sent, false),
    ];
    leave_drafts(&rig, &left).await;
    let host = rig.open(SyncProvider::Off, None).await;
    together(&host, true).await;
    let engine = host.engine().await.unwrap();

    let expected = [
        (mine.clone(), None),
        (deleted.clone(), Some(LiveTextBlock::QueryDeleted)),
        (gone.clone(), Some(LiveTextBlock::VaultLost)),
    ];
    assert_eq!(blocked(&host).await, sorted(expected.to_vec()));

    for place in [&deleted, &gone] {
        engine.discard_live_text(place).await.unwrap();
    }
    rig.server.set_role(team(), who(), Some(Role::Member));
    together(&host, false).await;
    assert_eq!(blocked(&host).await, [(mine, Some(LiveTextBlock::ReadOnly))]);

    let file = drafts(&rig).path().to_owned();
    assert!(file.exists());
    engine.sign_out_keys().await.unwrap();
    assert!(!file.exists());
    drop(engine);
    rig.close(host).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_who_manages_the_vault_s_keys_may_start_a_query_over() {
    let rig = Rig::new().await;
    rig.server.set_live_editing(team(), true);
    let host = rig.open(SyncProvider::Off, None).await;
    together(&host, true).await;
    let engine = host.engine().await.unwrap();

    let refused = engine.start_live_over(team(), &query().id).await.unwrap_err();

    assert_eq!(refused.code(), "sync.not_allowed");
    drop(engine);
    rig.close(host).await;
}
