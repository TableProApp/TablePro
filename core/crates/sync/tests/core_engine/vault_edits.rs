// Edits of a vault that never went up, once this account isn't in it any more (0167).

use std::sync::Arc;

use tablepro_keys::encoding::{TeamId, random_uuid};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{AccountFlows, TeamFlows};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{TeamLibraryControl, UnsentState};
use tablepro_sync_testing::FakeServer;

use super::device::Device;
use super::harness::new_account;
use super::team_library_sealed::{FIRST, SECOND, id, joined, publish, query, sql, v};
use super::vaults::mina;

struct Shared {
    server: Arc<FakeServer>,
    vault: TeamId,
    owner: Device,
    maker: Device,
    editor: Device,
    _dir: tempfile::TempDir,
}

async fn compare(device: &Device, with: &Device) {
    let shown = device.keys.fingerprint(with.account).await.unwrap();
    device
        .keys
        .words_compared(with.account, shown.ik, mina())
        .await
        .unwrap();
}

// Everyone has the vault's key and its first query.
async fn shared() -> Shared {
    let server = FakeServer::new();
    server.set_sealed_library(true);
    let (owner, maker, editor) = (new_account(), new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    server.add_team(
        team,
        &[(owner, Role::Owner), (maker, Role::Member), (editor, Role::Member)],
    );
    let dir = tempfile::tempdir().unwrap();
    let owner = joined(&server, owner, "dev_owner", dir.path()).await;
    let maker = joined(&server, maker, "dev_maker", dir.path()).await;
    let editor = joined(&server, editor, "dev_editor", dir.path()).await;
    maker.pass().await;
    compare(&maker, &owner).await;
    compare(&maker, &editor).await;
    let vault = maker
        .sync
        .make_vault(team, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    maker.pass().await;
    maker
        .sync
        .put_vault_person(vault, editor.account, Role::Editor, mina())
        .await
        .unwrap();
    maker.pass().await;
    let published = publish(&maker, vault, vec![query(FIRST, "Users", "select 1")]).await;
    assert_eq!((published.unsent, published.problem), (0, None));
    for device in [&owner, &editor] {
        // The first pass takes the key once it knows who made the vault, and asks for the one that opens the items.
        device.wake.take();
        device.pass().await;
        assert!(device.wake.take().is_some());
        device.pass().await;
        assert_eq!(sql(device, vault, FIRST).as_deref(), Some("select 1"));
    }
    Shared {
        server,
        vault,
        owner,
        maker,
        editor,
        _dir: dir,
    }
}

async fn save_offline(device: &Device, vault: TeamId) {
    device.wire.set_offline(true);
    publish(device, vault, vec![query(SECOND, "Orders", "select 20")]).await;
    device.wire.set_offline(false);
}

async fn unsent(device: &Device) -> Vec<(String, UnsentState)> {
    let edits = device.sync.unsent_team_edits().await.unwrap();
    edits.into_iter().map(|edit| (edit.item.id, edit.state)).collect()
}

async fn assert_kept(device: &Device, vault: TeamId, when: &str) {
    let refused = UnsentState::Refused {
        code: "sync.team_library.unknown_team".to_owned(),
    };
    assert_eq!(unsent(device).await, [(id(SECOND), refused)], "{when}");
    let store = device.store.as_ref().unwrap();
    let team = ScopeName::Team(vault).wire();
    let left = store.local_blocking(&team).unwrap().imports;
    assert_eq!(left.len(), 1, "{when}");
    assert_eq!(left[0].fields.as_ref().unwrap()["query"], "select 20", "{when}");
    assert_eq!(store.team_blocking(&team).unwrap(), None, "{when}");
}

#[tokio::test]
async fn an_unsent_edit_stays_after_the_vault_is_deleted_or_left_and_after_a_restart() {
    for deleted in [true, false] {
        let shared = shared().await;
        let vault = shared.vault;
        let mut device = if deleted { shared.owner } else { shared.editor };
        save_offline(&device, vault).await;

        if deleted {
            shared.server.set_step_up(&device.row, true);
            device.sync.delete_vault(vault).await.unwrap();
        } else {
            let leaves = device.account;
            device.sync.remove_vault_person(vault, leaves, false).await.unwrap();
        }
        device.pass().await;
        assert_kept(&device, vault, &format!("deleted {deleted}, after a pass")).await;

        device.wire.set_offline(true);
        device = device.restarted().await;
        assert_kept(&device, vault, &format!("deleted {deleted}, after an offline start")).await;
        device.wire.set_offline(false);
        device.pass().await;
        assert_kept(&device, vault, &format!("deleted {deleted}, after a restart")).await;

        device.sync.discard_team_edits(Some(vault)).await.unwrap();
        device.pass().await;
        assert!(unsent(&device).await.is_empty(), "deleted {deleted}");
        let store = device.store.as_ref().unwrap();
        let team = ScopeName::Team(vault).wire();
        let held = store.locals_blocking().unwrap();
        assert!(
            held.iter().all(|local| local.team_id != team),
            "deleted {deleted}, {held:?}"
        );
    }
}

// Taken out by the owner, whose app changes the key at once, or gone by themselves. Then the maker's app changed it
// meanwhile, or didn't.
#[tokio::test]
async fn an_unsent_edit_goes_up_once_its_author_is_back_in_the_vault() {
    for (left, newer) in [(false, true), (true, false), (true, true)] {
        let case = format!("left {left}, newer key {newer}");
        let shared = shared().await;
        let (vault, editor) = (shared.vault, &shared.editor);
        save_offline(editor, vault).await;
        let by = if left { editor } else { &shared.owner };
        by.sync.remove_vault_person(vault, editor.account, false).await.unwrap();
        editor.pass().await;
        assert_kept(editor, vault, &case).await;

        if newer {
            shared.maker.pass().await;
        } else {
            shared.server.set_rotation_due(vault, false);
        }
        shared
            .maker
            .sync
            .put_vault_person(vault, editor.account, Role::Editor, mina())
            .await
            .unwrap();
        for device in [&shared.maker, editor, &shared.maker, editor, &shared.owner] {
            device.pass().await;
        }

        let keys = editor.keys.team_keys(vault).await.unwrap();
        let version = v(if newer { 2 } else { 1 });
        assert_eq!((keys.version, keys.holder), (Some(version), true), "{case}");
        assert!(unsent(editor).await.is_empty(), "{case}");
        assert_eq!(
            sql(&shared.owner, vault, SECOND).as_deref(),
            Some("select 20"),
            "{case}"
        );
    }
}
