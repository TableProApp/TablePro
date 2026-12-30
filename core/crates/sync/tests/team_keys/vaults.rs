// A vault's first key (0163): the device that was asked starts it once its person compared the Owner's words, remembers
// the request across a restart, and lets go of it when someone else may start the key. And what the row says meanwhile.

use std::sync::Arc;

use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_keys::trust::PinHow;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{EpochId, ScopeName};
use tablepro_sync::api::key_flows::{AccountFlows, Roster, TeamFlows, VaultKey, VaultKeyEnd, VaultKeyWait, VaultMaker};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{Row, RowKey, ScopeRow, TeamScopeRow, VaultRequestRow};
use tablepro_sync::api::transport::{Proof, RejectedCode, ScopesAnswer, ServiceTransport};
use tablepro_sync_testing::service::FakeServer;

use super::flows::{new_team, pull_team, v, wrapped_to};
use super::harness::{Device, new_account};

struct Vault {
    server: Arc<FakeServer>,
    team: TeamId,
    vault: TeamId,
    creator: Device,
    owner: Device,
}

// The engine's part of a pass for one vault: the scopes body says it is one, its pages are pulled, then the roster is
// read with who made it.
async fn pass(device: &Device, vault: TeamId) -> Result<(), SyncError> {
    let scope = ScopeName::Team(vault);
    let proof = Proof::Dpop(device.proof().await);
    let ScopesAnswer::Body { body, .. } = device.transport.scopes(None, proof).await.unwrap() else {
        return Ok(());
    };
    let info = body.scopes.iter().find(|info| info.scope == scope).unwrap();
    device
        .put(vec![Row::TeamScope(TeamScopeRow {
            scope,
            team: info.team,
            name: None,
        })])
        .await;
    let (_, caught_up) = pull_team(device, vault).await;
    let mut row = match device.get(RowKey::Scope(scope)).await {
        Some(Row::Scope(row)) => row,
        _ => ScopeRow::new(scope),
    };
    row.role = info.role;
    row.horizon = Some(info.horizon);
    device.put(vec![Row::Scope(row)]).await;
    let maker = match info.team {
        Some(team) => device
            .transport
            .vault_makers(team)
            .await
            .unwrap()
            .into_iter()
            .find(|(id, _)| *id == vault)
            .and_then(|(_, creator)| creator)
            .map_or(VaultMaker::Gone, VaultMaker::Account),
        None => VaultMaker::Unread,
    };
    device
        .service
        .roster_read(vault, Roster::of(info, caught_up).made_by(maker))
        .await
}

async fn member(server: &Arc<FakeServer>, account: AccountId, row: &str) -> Device {
    let device = Device::new(server, account, row).await;
    device.genesis().await;
    let personal = match device.get(RowKey::Scope(ScopeName::Personal)).await {
        Some(Row::Scope(row)) => row,
        _ => ScopeRow::new(ScopeName::Personal),
    };
    device
        .put(vec![Row::Scope(ScopeRow {
            epoch: Some(server.epoch()),
            ..personal
        })])
        .await;
    device
}

// A vault an Admin made in the owner's team, with the others in it, and both their certificates.
async fn made(others: &[(AccountId, Role)]) -> Vault {
    let server = FakeServer::new();
    let (creator_id, owner_id) = (new_account(), new_account());
    let (team, vault) = (new_team(), new_team());
    let mut people = vec![(owner_id, Role::Owner), (creator_id, Role::Admin)];
    people.extend_from_slice(others);
    server.add_team(vault, &people);
    server.set_vault(vault, team, Some(creator_id));
    let owner = member(&server, owner_id, "owner-row").await;
    let creator = member(&server, creator_id, "creator-row").await;
    pass(&owner, vault).await.unwrap();
    pass(&creator, vault).await.unwrap();
    Vault {
        server,
        team,
        vault,
        creator,
        owner,
    }
}

async fn compare(device: &Device, account: AccountId) {
    let shown = device.service.fingerprint(account).await.unwrap();
    device.service.words_compared(account, shown.ik).await.unwrap();
}

async fn said(device: &Device, vault: TeamId) -> VaultKey {
    device.service.vault_key(vault).await.unwrap().unwrap()
}

async fn requested(device: &Device, vault: TeamId) -> bool {
    device.get(RowKey::VaultRequest(vault)).await.is_some()
}

#[tokio::test]
async fn the_creator_s_device_starts_the_key_once_the_owner_s_words_are_compared() {
    let editor_id = new_account();
    let t = made(&[(editor_id, Role::Editor)]).await;
    let (creator, owner) = (t.creator.account, t.owner.account);
    let editor = member(&t.server, editor_id, "editor-row").await;
    pass(&editor, t.vault).await.unwrap();
    for device in [&t.creator, &t.owner, &editor] {
        assert_eq!(said(device, t.vault).await, VaultKey::NoKey { by: creator });
    }

    let asked = t.creator.service.request_vault_key(t.vault).await.unwrap();
    assert_eq!(
        asked,
        VaultKey::Starting {
            wait: VaultKeyWait::CompareOwner { owner }
        }
    );
    assert!(!wrapped_to(&t.server, t.vault, 1, owner));

    // The app was closed in between.
    let restarted = t.creator.restarted();
    compare(&restarted, owner).await;
    pass(&restarted, t.vault).await.unwrap();

    assert_eq!(said(&restarted, t.vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(!requested(&restarted, t.vault).await);
    assert!(wrapped_to(&t.server, t.vault, 1, owner) && wrapped_to(&t.server, t.vault, 1, creator));
    pass(&t.owner, t.vault).await.unwrap();
    let keys = t.owner.service.team_keys(t.vault).await.unwrap();
    assert_eq!((keys.version, keys.holder), (Some(v(1)), true));

    pass(&editor, t.vault).await.unwrap();
    assert_eq!(said(&editor, t.vault).await, VaultKey::Unconfirmed);
    pass(&restarted, t.vault).await.unwrap();
    restarted.service.confirm_member(t.vault, editor_id).await.unwrap();
    pass(&editor, t.vault).await.unwrap();
    assert_eq!(said(&editor, t.vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(editor.service.team_keys(t.vault).await.unwrap().holder);
}

#[tokio::test]
async fn an_owner_who_made_the_vault_starts_its_key_at_once() {
    let t = made(&[]).await;
    t.server.set_vault(t.vault, t.team, Some(t.owner.account));
    pass(&t.owner, t.vault).await.unwrap();

    let asked = t.owner.service.request_vault_key(t.vault).await.unwrap();

    assert_eq!(asked, VaultKey::Held { newcomers_wait: None });
    assert!(!requested(&t.owner, t.vault).await);
}

// Someone else's to start: the core asks nothing of the server, and nothing is remembered.
#[tokio::test]
async fn only_whoever_may_start_the_key_can_be_asked_to() {
    let t = made(&[]).await;

    let refused = t.owner.service.request_vault_key(t.vault).await;

    assert_eq!(
        refused,
        Err(SyncError::Rejected {
            code: RejectedCode::Role
        })
    );
    assert!(!requested(&t.owner, t.vault).await);
    // Once the creator's account is gone, it is the Owner's.
    t.server.set_vault(t.vault, t.team, None);
    pass(&t.owner, t.vault).await.unwrap();
    assert_eq!(said(&t.owner, t.vault).await, VaultKey::NoKey { by: t.owner.account });
    let asked = t.owner.service.request_vault_key(t.vault).await.unwrap();
    assert_eq!(asked, VaultKey::Held { newcomers_wait: None });
}

#[tokio::test]
async fn a_request_waits_out_a_missing_certificate_and_ends_when_someone_else_started_the_key() {
    for (code, stays) in [
        (RejectedCode::KeyDependency, true),
        (RejectedCode::Role, false),
        (RejectedCode::CreateOnly, false),
    ] {
        let t = made(&[]).await;
        compare(&t.creator, t.owner.account).await;
        t.creator.transport.refuse_next_push(code.clone());

        t.creator.service.request_vault_key(t.vault).await.unwrap();

        assert_eq!(requested(&t.creator, t.vault).await, stays, "{code:?}");
        pass(&t.creator, t.vault).await.unwrap();
        let after = said(&t.creator, t.vault).await;
        let expected = if stays {
            VaultKey::Held { newcomers_wait: None }
        } else {
            VaultKey::NoKey { by: t.creator.account }
        };
        assert_eq!(after, expected, "{code:?}");
    }
}

// The answer to the set was lost: the vault has the key, the device reads it back and starts no second one.
#[tokio::test]
async fn a_lost_answer_starts_no_second_key() {
    let t = made(&[]).await;
    compare(&t.creator, t.owner.account).await;
    t.creator.transport.lose_next_answer();

    assert!(t.creator.service.request_vault_key(t.vault).await.is_err());
    assert!(requested(&t.creator, t.vault).await);
    pass(&t.creator, t.vault).await.unwrap();

    assert_eq!(said(&t.creator, t.vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(!requested(&t.creator, t.vault).await);
}

// A restore may have taken a key of the vault that another device holds, so a request from before it starts nothing.
#[tokio::test]
async fn a_request_from_before_a_restore_starts_nothing() {
    let t = made(&[]).await;
    compare(&t.creator, t.owner.account).await;
    t.creator
        .put(vec![Row::VaultRequest(VaultRequestRow {
            vault: t.vault,
            epoch: EpochId(uuid::Uuid::from_u128(1)),
        })])
        .await;

    pass(&t.creator, t.vault).await.unwrap();

    assert!(!requested(&t.creator, t.vault).await);
    assert_eq!(
        said(&t.creator, t.vault).await,
        VaultKey::NoKey { by: t.creator.account }
    );
}

#[tokio::test]
async fn the_owner_s_changed_key_waits_for_the_person_and_gets_no_wrap() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare(&t.creator, owner).await;
    let mut pin = t.creator.pin(owner).await.unwrap();
    assert_eq!(pin.how, PinHow::Compared);
    pin.alert = true;
    t.creator.put(vec![Row::KeyPin(pin)]).await;

    let asked = t.creator.service.request_vault_key(t.vault).await.unwrap();

    assert_eq!(
        asked,
        VaultKey::Starting {
            wait: VaultKeyWait::OwnerKeysChanged { owner }
        }
    );
    assert!(!wrapped_to(&t.server, t.vault, 1, owner));
}

async fn version(device: &Device, vault: TeamId) -> u32 {
    let keys = device.service.team_keys(vault).await.unwrap();
    assert!(keys.holder);
    keys.version.unwrap().get()
}

fn ends_with(account: AccountId) -> VaultKeyEnd {
    VaultKeyEnd {
        opens: vec![account],
        compare: None,
    }
}

// Once the creator counts no more, someone new can't tell the key from one the server made up. The Owner's app changes
// it in its next pass, once, and the person is in.
#[tokio::test]
async fn the_owner_s_app_changes_a_key_whose_creator_counts_no_more() {
    for still_there in [false, true] {
        let (editor_id, other_id) = (new_account(), new_account());
        let t = made(&[(editor_id, Role::Editor), (other_id, Role::Editor)]).await;
        let owner = t.owner.account;
        compare(&t.creator, owner).await;
        t.creator.service.request_vault_key(t.vault).await.unwrap();
        pass(&t.owner, t.vault).await.unwrap();
        let editor = member(&t.server, editor_id, "editor-row").await;
        let other = member(&t.server, other_id, "other-row").await;
        pass(&editor, t.vault).await.unwrap();
        pass(&other, t.vault).await.unwrap();
        pass(&t.creator, t.vault).await.unwrap();
        for account in [editor_id, other_id] {
            t.creator.service.confirm_member(t.vault, account).await.unwrap();
        }
        if still_there {
            t.server.set_role(t.vault, t.creator.account, Some(Role::Editor));
        } else {
            t.server.set_vault(t.vault, t.team, None);
        }

        pass(&editor, t.vault).await.unwrap();
        pass(&t.creator, t.vault).await.unwrap();
        assert_eq!(
            said(&editor, t.vault).await,
            VaultKey::Refused { ends: ends_with(owner) }
        );
        assert!(!editor.service.team_keys(t.vault).await.unwrap().holder);
        assert_eq!(
            said(&t.creator, t.vault).await,
            VaultKey::Held {
                newcomers_wait: Some(ends_with(owner))
            }
        );

        for _ in 0..3 {
            for device in [&t.owner, &editor, &other, &t.creator] {
                pass(device, t.vault).await.unwrap();
            }
        }
        for device in [&t.owner, &editor, &other, &t.creator] {
            assert_eq!(said(device, t.vault).await, VaultKey::Held { newcomers_wait: None });
            assert_eq!(version(device, t.vault).await, 2, "still there {still_there}");
        }
    }
}

// The creator left before the Owner's app ever read the key, so no app can change it on its own. The Owner compares
// the words of someone who has it, takes theirs, and changes it for everyone else.
#[tokio::test]
async fn an_owner_who_never_took_the_key_takes_it_from_someone_they_compared() {
    let editor_id = new_account();
    let t = made(&[(editor_id, Role::Editor)]).await;
    compare(&t.creator, t.owner.account).await;
    t.creator.service.request_vault_key(t.vault).await.unwrap();
    let editor = member(&t.server, editor_id, "editor-row").await;
    pass(&editor, t.vault).await.unwrap();
    pass(&t.creator, t.vault).await.unwrap();
    t.creator.service.confirm_member(t.vault, editor_id).await.unwrap();
    pass(&editor, t.vault).await.unwrap();
    t.server.set_vault(t.vault, t.team, None);
    t.server.set_role(t.vault, t.creator.account, None);
    pass(&editor, t.vault).await.unwrap();
    assert_eq!(version(&editor, t.vault).await, 2);

    pass(&t.owner, t.vault).await.unwrap();
    assert_eq!(
        said(&t.owner, t.vault).await,
        VaultKey::Refused {
            ends: VaultKeyEnd {
                opens: Vec::new(),
                compare: Some(editor_id),
            }
        }
    );

    compare(&t.owner, editor_id).await;
    for _ in 0..3 {
        pass(&t.owner, t.vault).await.unwrap();
        pass(&editor, t.vault).await.unwrap();
    }
    for device in [&t.owner, &editor] {
        assert_eq!(said(device, t.vault).await, VaultKey::Held { newcomers_wait: None });
        assert_eq!(version(device, t.vault).await, 3);
    }
}

#[tokio::test]
async fn a_team_s_first_vault_has_no_such_row() {
    let t = made(&[]).await;
    let first = new_team();
    t.server.add_team(first, &[(t.owner.account, Role::Owner)]);
    pass(&t.owner, first).await.unwrap();

    assert_eq!(t.owner.service.vault_key(first).await.unwrap(), None);
    assert!(t.owner.service.request_vault_key(first).await.is_err());
    assert!(!requested(&t.owner, first).await);
}
