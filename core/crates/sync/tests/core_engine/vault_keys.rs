// A vault's first key through the engine's passes (0163): asked for before a pass read the vault, sent once the Owner's
// words are compared, and taken by someone new once the server said who made the vault.

use tablepro_keys::encoding::{AccountId, TeamId, random_uuid};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{AccountFlows, ShownAs, TeamFlows, VaultKey, VaultKeyWait};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::RowKey;
use tablepro_sync::api::team_library::TeamLibraryControl;
use tablepro_sync::api::transport::RejectedCode;
use tablepro_sync_testing::FakeServer;

use super::device::{Call, Device};
use super::harness::new_account;
use super::team_library_sealed::{FIRST, joined, query};

async fn said(device: &Device, vault: TeamId) -> VaultKey {
    device.keys.vault_key(vault).await.unwrap().unwrap()
}

async fn signed_in(server: &std::sync::Arc<FakeServer>, account: AccountId, row: &str) -> Device {
    let device = Device::new(server, account, row).await;
    device.genesis().await;
    device.pass().await;
    device
}

fn lists_read(device: &Device, team: TeamId) -> usize {
    device
        .wire
        .calls()
        .into_iter()
        .filter(|call| *call == Call::VaultMakers(team))
        .count()
}

#[tokio::test]
async fn a_new_vault_gets_its_key_from_its_creator_and_the_people_in_it_take_that_one() {
    let server = FakeServer::new();
    let (owner_id, creator_id, editor_id) = (new_account(), new_account(), new_account());
    let (team, vault) = (TeamId(random_uuid().unwrap()), TeamId(random_uuid().unwrap()));
    server.add_team(
        team,
        &[
            (owner_id, Role::Owner),
            (creator_id, Role::Editor),
            (editor_id, Role::Editor),
        ],
    );
    let owner = signed_in(&server, owner_id, "dev_owner").await;
    let creator = signed_in(&server, creator_id, "dev_creator").await;
    let editor = signed_in(&server, editor_id, "dev_editor").await;
    server.add_team(
        vault,
        &[
            (owner_id, Role::Owner),
            (creator_id, Role::Admin),
            (editor_id, Role::Editor),
        ],
    );
    server.set_vault(vault, team, Some(creator_id));

    let asked = creator
        .keys
        .request_vault_key(vault, Some(ShownAs::default()))
        .await
        .unwrap();
    assert_eq!(asked, VaultKey::Reading);
    for device in [&owner, &editor, &creator] {
        device.pass().await;
    }
    assert_eq!(
        said(&creator, vault).await,
        VaultKey::Starting {
            wait: VaultKeyWait::CompareOwner { owner: owner_id }
        }
    );

    let creator = creator.restarted().await;
    let shown = creator.keys.fingerprint(owner_id).await.unwrap();
    creator
        .keys
        .words_compared(owner_id, shown.ik, ShownAs::default())
        .await
        .unwrap();
    creator.pass().await;
    creator
        .keys
        .confirm_member(vault, editor_id, ShownAs::default())
        .await
        .unwrap();
    // The pass that brings the key asks who made the vault, and an earlier answer doesn't stand in for it.
    editor.wire.fail_vault_lists(true);
    editor.pass().await;
    editor.wire.fail_vault_lists(false);
    assert_eq!(said(&editor, vault).await, VaultKey::Reading);
    editor.pass().await;
    assert_eq!(said(&editor, vault).await, VaultKey::Held { newcomers_wait: None });
    let editor = editor.restarted().await;
    editor.wire.fail_vault_lists(true);
    editor.pass().await;
    editor.wire.fail_vault_lists(false);
    assert!(editor.keys.team_keys(vault).await.unwrap().holder);
    editor.pass().await;
    owner.pass().await;

    for device in [&owner, &creator, &editor] {
        assert_eq!(said(device, vault).await, VaultKey::Held { newcomers_wait: None });
        let keys = device.keys.team_keys(vault).await.unwrap();
        assert!(keys.holder);
        let before = lists_read(device, team);
        device.pass().await;
        assert_eq!(lists_read(device, team), before);
    }
}

// The device doesn't know yet who made the vault, so it takes no key, and says so without calling it wrong.
#[tokio::test]
async fn a_key_waits_while_the_list_of_vaults_does_not_load() {
    let server = FakeServer::new();
    let (owner_id, editor_id) = (new_account(), new_account());
    let (team, vault) = (TeamId(random_uuid().unwrap()), TeamId(random_uuid().unwrap()));
    server.add_team(team, &[(owner_id, Role::Owner), (editor_id, Role::Editor)]);
    let owner = signed_in(&server, owner_id, "dev_owner").await;
    server.add_team(vault, &[(owner_id, Role::Owner)]);
    server.set_vault(vault, team, Some(owner_id));
    owner.wire.fail_vault_lists(true);
    owner
        .keys
        .request_vault_key(vault, Some(ShownAs::default()))
        .await
        .unwrap();
    owner.pass().await;
    owner.wire.fail_vault_lists(false);
    assert_eq!(said(&owner, vault).await, VaultKey::Reading);
    owner.pass().await;
    let editor = signed_in(&server, editor_id, "dev_editor").await;
    server.set_role(vault, editor_id, Some(Role::Editor));
    editor.wire.fail_vault_lists(true);
    editor.pass().await;
    editor.wire.fail_vault_lists(false);
    owner.pass().await;
    owner
        .keys
        .confirm_member(vault, editor_id, ShownAs::default())
        .await
        .unwrap();
    let editor = editor.restarted().await;

    editor.wire.fail_vault_lists(true);
    editor.pass().await;
    editor.wire.fail_vault_lists(false);
    assert_eq!(said(&editor, vault).await, VaultKey::Reading);

    editor.pass().await;
    assert_eq!(said(&editor, vault).await, VaultKey::Held { newcomers_wait: None });
}

// A pass that pulls the vault twice reads the list after each pull. The failed read decides nothing, and the key is taken
// on the list that loaded after it.
#[tokio::test]
async fn a_key_is_taken_on_the_list_that_loads_after_a_failed_one_in_the_same_pass() {
    let server = FakeServer::new();
    let (owner_id, editor_id) = (new_account(), new_account());
    let (team, vault) = (TeamId(random_uuid().unwrap()), TeamId(random_uuid().unwrap()));
    server.add_team(vault, &[(owner_id, Role::Owner), (editor_id, Role::Editor)]);
    server.set_vault(vault, team, Some(owner_id));
    let owner = signed_in(&server, owner_id, "dev_owner").await;
    let dir = tempfile::tempdir().unwrap();
    let editor = joined(&server, editor_id, "dev_editor", dir.path()).await;
    owner
        .keys
        .request_vault_key(vault, Some(ShownAs::default()))
        .await
        .unwrap();
    owner.pass().await;
    owner
        .keys
        .confirm_member(vault, editor_id, ShownAs::default())
        .await
        .unwrap();

    // The server refuses the query as if the vault were encrypted, so the pass asks for the scopes and pulls again.
    editor.wire.set_offline(true);
    let users = vec![query(FIRST, "Users", "select 1")];
    editor
        .sync
        .publish_team_saved_queries(vault, Vec::new(), users)
        .await
        .unwrap();
    editor.wire.set_offline(false);
    editor.wire.refuse_items(Some(RejectedCode::SealedRequired));
    editor.wire.fail_next_vault_list();
    let lists = lists_read(&editor, team);
    editor.pass().await;

    assert_eq!(lists_read(&editor, team), lists + 2);
    assert_eq!(said(&editor, vault).await, VaultKey::Held { newcomers_wait: None });
}

#[tokio::test]
async fn a_request_ends_with_the_vault_and_not_before_the_server_lists_it() {
    let server = FakeServer::new();
    let (owner_id, creator_id) = (new_account(), new_account());
    let (team, vault) = (TeamId(random_uuid().unwrap()), TeamId(random_uuid().unwrap()));
    server.add_team(team, &[(owner_id, Role::Owner), (creator_id, Role::Editor)]);
    let owner = signed_in(&server, owner_id, "dev_owner").await;
    let creator = signed_in(&server, creator_id, "dev_creator").await;

    creator
        .keys
        .request_vault_key(vault, Some(ShownAs::default()))
        .await
        .unwrap();
    creator.pass().await;
    assert_eq!(said(&creator, vault).await, VaultKey::Reading);

    server.add_team(vault, &[(owner_id, Role::Owner), (creator_id, Role::Admin)]);
    server.set_vault(vault, team, Some(creator_id));
    owner.pass().await;
    creator.pass().await;
    let waits = VaultKey::Starting {
        wait: VaultKeyWait::CompareOwner { owner: owner_id },
    };
    assert_eq!(said(&creator, vault).await, waits);

    server.set_listed(vault, false);
    creator.pass().await;
    assert_eq!(creator.keys.vault_key(vault).await.unwrap(), None);
}

pub(super) struct Joining {
    server: std::sync::Arc<FakeServer>,
    pub(super) scope: TeamId,
    pub(super) owner_id: AccountId,
    pub(super) editor: Device,
}

// The owner has the key and confirmed the editor, whose device brought the key in while the owner's changed keys had to
// be accepted first. `vault` makes the scope one the server names no creator of.
pub(super) async fn waiting_on_the_owner(vault: Option<TeamId>) -> Joining {
    let server = FakeServer::new();
    let (owner_id, editor_id) = (new_account(), new_account());
    let scope = TeamId(random_uuid().unwrap());
    server.add_team(scope, &[(owner_id, Role::Owner), (editor_id, Role::Editor)]);
    if let Some(team) = vault {
        server.set_vault(scope, team, Some(owner_id));
    }
    let owner = signed_in(&server, owner_id, "dev_owner").await;
    let editor = signed_in(&server, editor_id, "dev_editor").await;
    let shown = editor.keys.fingerprint(owner_id).await.unwrap();
    editor.keys.account_words_differ(owner_id, shown.ik).await.unwrap();
    if vault.is_some() {
        owner
            .keys
            .request_vault_key(scope, Some(ShownAs::default()))
            .await
            .unwrap();
    } else {
        owner.keys.create_team_keys(scope).await.unwrap();
    }
    owner.pass().await;
    owner
        .keys
        .confirm_member(scope, editor_id, ShownAs::default())
        .await
        .unwrap();
    editor.pass().await;
    assert!(!editor.keys.team_keys(scope).await.unwrap().holder);
    Joining {
        server,
        scope,
        owner_id,
        editor,
    }
}

pub(super) async fn match_words(device: &Device, account: AccountId) {
    let shown = device.keys.fingerprint(account).await.unwrap();
    device
        .keys
        .words_compared(account, shown.ik, ShownAs::default())
        .await
        .unwrap();
}

async fn forget_scope(device: &Device, scope: TeamId) {
    let mut txn = device.state.begin().await.unwrap();
    txn.delete(&RowKey::TeamScope(ScopeName::Team(scope))).await.unwrap();
    txn.commit().await.unwrap();
}

// The first start after an older app wrote the file: nothing says what the scope is, so the join waits. The pass that
// says it is a first vault brings no key object, and takes the key all the same.
#[tokio::test]
async fn a_first_vault_is_joined_by_the_pass_that_reads_what_it_is() {
    let j = waiting_on_the_owner(None).await;
    forget_scope(&j.editor, j.scope).await;
    let editor = j.editor.restarted().await;

    match_words(&editor, j.owner_id).await;
    assert!(!editor.keys.team_keys(j.scope).await.unwrap().holder);
    assert_eq!(said(&editor, j.scope).await, VaultKey::Reading);

    editor.pass().await;
    assert!(editor.keys.team_keys(j.scope).await.unwrap().holder);
    assert_eq!(editor.keys.vault_key(j.scope).await.unwrap(), None);
}

// A scope no longer listed keeps its key objects here. Whatever ends the alert then may not judge a vault as a first
// one, also when the server lists it again with no team.
#[tokio::test]
async fn a_vault_stays_one_while_it_is_not_listed_and_when_it_comes_back_without_its_team() {
    for (relisted, restart) in [(false, false), (false, true), (true, false), (true, true)] {
        let j = waiting_on_the_owner(Some(TeamId(random_uuid().unwrap()))).await;
        if relisted {
            j.server.set_scope_owner(j.scope, None, None);
        } else {
            j.server.set_listed(j.scope, false);
        }
        j.editor.pass().await;
        let editor = if restart { j.editor.restarted().await } else { j.editor };

        match_words(&editor, j.owner_id).await;

        let keys = editor.keys.team_keys(j.scope).await.unwrap();
        assert!(!keys.holder, "relisted {relisted}, restart {restart}");
        if relisted {
            assert_eq!(said(&editor, j.scope).await, VaultKey::Reading);
        }
    }
}

// A vault can move to another team, and its creator is asked there.
#[tokio::test]
async fn a_vault_listed_under_another_team_belongs_to_that_one() {
    let j = waiting_on_the_owner(Some(TeamId(random_uuid().unwrap()))).await;
    let moved = TeamId(random_uuid().unwrap());
    j.server.set_vault(j.scope, moved, Some(j.owner_id));
    let lists = lists_read(&j.editor, moved);
    j.editor.pass().await;
    assert_eq!(lists_read(&j.editor, moved), lists + 1);

    j.server.set_scope_owner(j.scope, Some(j.scope), None);
    j.editor.pass().await;
    assert_eq!(lists_read(&j.editor, moved), lists + 2);
}

#[tokio::test]
async fn an_unlisted_first_team_is_joined_only_once_it_is_listed_again() {
    let j = waiting_on_the_owner(None).await;
    j.server.set_listed(j.scope, false);
    j.editor.pass().await;
    let editor = j.editor.restarted().await;

    match_words(&editor, j.owner_id).await;
    assert!(!editor.keys.team_keys(j.scope).await.unwrap().holder);

    j.server.set_listed(j.scope, true);
    editor.pass().await;
    assert!(editor.keys.team_keys(j.scope).await.unwrap().holder);
}
