// Edits of a vault that never went up, once this account isn't in it any more (0167).

use std::sync::Arc;

use tablepro_keys::encoding::{TeamId, random_uuid};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{AccountFlows, ShownAs, TeamFlows, VaultKey, VaultKeyWait};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::team_library::{TeamLibraryControl, UnsentState};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use super::device::Device;
use super::envelope_life::setting;
use super::harness::new_account;
use super::team_library_sealed::{
    CONNECTION, FIRST, SECOND, connection, id, joined, publish, publish_connection, query, sql, v,
};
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

fn assert_no_password(device: &Device, vault: TeamId, when: &str) {
    let store = device.store.as_ref().unwrap();
    let team = ScopeName::Team(vault).wire();
    let local = store.local_blocking(&team).unwrap();
    assert!(local.left_passwords.is_empty(), "{when}");
    let held = store.team_blocking(&team).unwrap();
    assert!(held.is_none_or(|held| held.envelopes.is_empty()), "{when}");
}

async fn waits_for(device: &Device, vault: TeamId) -> Option<VaultKeyWait> {
    match device.keys.vault_key(vault).await.unwrap() {
        Some(VaultKey::Starting { wait }) => Some(wait),
        _ => None,
    }
}

// A vault that waits for its Owner has no key, so nothing was ever sealed there.
#[tokio::test]
async fn an_edit_left_in_a_vault_that_waits_for_its_owner_goes_up_once_it_opens() {
    for nameless in [false, true] {
        let case = format!("nameless {nameless}");
        let server = FakeServer::new();
        server.set_sealed_library(true);
        let (owner_id, maker_id) = (new_account(), new_account());
        let (team, vault) = (TeamId(random_uuid().unwrap()), TeamId(random_uuid().unwrap()));
        server.add_team(team, &[(owner_id, Role::Owner), (maker_id, Role::Member)]);
        let dir = tempfile::tempdir().unwrap();
        let owner = joined(&server, owner_id, "dev_owner", dir.path()).await;
        let maker = joined(&server, maker_id, "dev_maker", dir.path()).await;
        maker.pass().await;
        compare(&maker, &owner).await;
        server.add_team(vault, &[(owner_id, Role::Owner), (maker_id, Role::Admin)]);
        server.set_library(vault, Some(LibraryState::Sealed));
        server.set_vault(vault, team, Some(maker_id));
        let (shown, wait) = if nameless {
            owner.pass().await;
            (ShownAs::default(), VaultKeyWait::OwnerUnknown)
        } else {
            (mina(), VaultKeyWait::OwnerKeys { owner: owner_id })
        };
        maker.pass().await;
        maker.keys.request_vault_key(vault, Some(shown.clone())).await.unwrap();
        maker.pass().await;
        assert_eq!(waits_for(&maker, vault).await.as_ref(), Some(&wait), "{case}");

        publish(&maker, vault, vec![query(SECOND, "Orders", "select 20")]).await;
        publish_connection(&maker, vault, connection("Shop", 5432, setting("typed"))).await;
        server.set_role(vault, maker_id, None);
        maker.pass().await;
        let listed = async || {
            let mut edits = unsent(&maker).await;
            edits.sort_by(|a, b| a.0.cmp(&b.0));
            edits
        };
        let both = |state: &UnsentState| {
            let mut edits = [(id(SECOND), state.clone()), (id(CONNECTION), state.clone())];
            edits.sort_by(|a, b| a.0.cmp(&b.0));
            edits
        };
        let gone = UnsentState::Refused {
            code: "sync.team_library.unknown_team".to_owned(),
        };
        assert_eq!(listed().await, both(&gone), "{case}");
        assert_no_password(&maker, vault, &case);

        server.set_role(vault, maker_id, Some(Role::Admin));
        maker.pass().await;
        maker.keys.request_vault_key(vault, Some(shown)).await.unwrap();
        maker.pass().await;
        assert_eq!(waits_for(&maker, vault).await, Some(wait), "{case}");
        assert_eq!(listed().await, both(&UnsentState::Waiting), "{case}");
        assert_no_password(&maker, vault, &case);

        owner.pass().await;
        maker.keys.request_vault_key(vault, Some(mina())).await.unwrap();
        for device in [&maker, &maker, &maker, &owner, &owner] {
            device.pass().await;
        }
        assert!(listed().await.is_empty(), "{case}");
        assert_eq!(sql(&owner, vault, SECOND).as_deref(), Some("select 20"), "{case}");
        assert_no_password(&maker, vault, &case);
        let records = server.records(ScopeOwner::Team(vault));
        assert!(
            records.iter().all(|record| record.kind.as_str() != "secret_envelope"),
            "{case}"
        );
    }
}
