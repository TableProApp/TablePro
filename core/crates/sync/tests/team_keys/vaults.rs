// A vault's first key (0163): the device that was asked starts it once its person compared the Owner's words, remembers
// the request across a restart, and lets go of it when someone else may start the key. And what the row says meanwhile.

use std::sync::Arc;

use secrecy::SecretString;
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, uuid_to_wire};
use tablepro_keys::keys::{Ed25519Seed, ScopeKey};
use tablepro_keys::trust::PinHow;
use tablepro_records::Kind;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{EpochId, ScopeName};
use tablepro_sync::api::key_flows::{
    Acceptance, AccountFlows, DeviceFlows, Roster, ShownAs, TeamFlows, VaultKey, VaultKeyElse, VaultKeyEnd,
    VaultKeyWait, VaultMaker,
};
use tablepro_sync::api::scopes::{Role, ScopesAnswer};
use tablepro_sync::api::state::{KeyPinRow, Row, RowKey, RowRange, ScopeRow, Table, TeamScopeRow, VaultRequestRow};
use tablepro_sync::api::transport::{Proof, RejectedCode, ServiceTransport};
use tablepro_sync_testing::key_flows::HookCall;
use tablepro_sync_testing::service::{FakeServer, ScopeOwner};

use super::flows::{new_team, pull_team, v, wrapped_to};
use super::harness::{Device, new_account};
use super::hostile::{certificate, impostor, served, signer, version_object};

struct Vault {
    server: Arc<FakeServer>,
    team: TeamId,
    vault: TeamId,
    creator: Device,
    owner: Device,
}

// The engine's part of a pass for one vault: the scopes body says it is one, its pages are pulled, then the roster is
// read with who made it.
pub(super) async fn pass(device: &Device, vault: TeamId) -> Result<(), SyncError> {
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
            .map_or(VaultMaker::Unread, |(_, maker)| maker),
        None => VaultMaker::Unread,
    };
    device
        .service
        .roster_read(vault, Roster::of(info, caught_up).made_by(maker))
        .await
}

pub(super) async fn member(server: &Arc<FakeServer>, account: AccountId, row: &str) -> Device {
    member_with_recovery(server, account, row).await.0
}

pub(super) async fn member_with_recovery(
    server: &Arc<FakeServer>,
    account: AccountId,
    row: &str,
) -> (Device, SecretString) {
    let device = Device::new(server, account, row).await;
    let recovery = device.genesis().await;
    read_epoch(&device).await;
    (device, recovery)
}

// The personal scope's row as the engine's first pass leaves it.
pub(super) async fn read_epoch(device: &Device) {
    let personal = match device.get(RowKey::Scope(ScopeName::Personal)).await {
        Some(Row::Scope(row)) => row,
        _ => ScopeRow::new(ScopeName::Personal),
    };
    device
        .put(vec![Row::Scope(ScopeRow {
            epoch: Some(device.server.epoch()),
            ..personal
        })])
        .await;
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

pub(super) async fn compare(device: &Device, account: AccountId) {
    let shown = device.service.fingerprint(account).await.unwrap();
    device.service.words_compared(account, shown.ik, mina()).await.unwrap();
}

// How the app shows everyone here.
pub(super) fn mina() -> ShownAs {
    named("Mina")
}

fn named(name: &str) -> ShownAs {
    ShownAs {
        name: Some(name.to_owned()),
        email: None,
    }
}

async fn compare_as(device: &Device, account: AccountId, name: &str) {
    let shown = device.service.fingerprint(account).await.unwrap();
    device
        .service
        .words_compared(account, shown.ik, named(name))
        .await
        .unwrap();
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

    let asked = t
        .creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    assert_eq!(
        asked,
        VaultKey::Starting {
            wait: VaultKeyWait::CompareOwner { owner }
        }
    );
    assert!(!wrapped_to(&t.server, t.vault, 1, owner));

    // The app was closed in between.
    let restarted = t.creator.restarted();
    pass(&restarted, t.vault).await.unwrap();
    compare(&restarted, owner).await;
    let asked = restarted
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();

    assert_eq!(asked, VaultKey::Held { newcomers_wait: None });
    assert!(!requested(&restarted, t.vault).await);
    assert!(wrapped_to(&t.server, t.vault, 1, owner) && wrapped_to(&t.server, t.vault, 1, creator));
    pass(&t.owner, t.vault).await.unwrap();
    let keys = t.owner.service.team_keys(t.vault).await.unwrap();
    assert_eq!((keys.version, keys.holder), (Some(v(1)), true));

    pass(&editor, t.vault).await.unwrap();
    assert_eq!(
        said(&editor, t.vault).await,
        unconfirmed(VaultKeyEnd::Confirm {
            account: editor_id,
            by: vec![creator, owner]
        })
    );
    pass(&restarted, t.vault).await.unwrap();
    restarted
        .service
        .confirm_member(t.vault, editor_id, mina())
        .await
        .unwrap();
    pass(&editor, t.vault).await.unwrap();
    assert_eq!(said(&editor, t.vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(editor.service.team_keys(t.vault).await.unwrap().holder);
}

// The server says who the Owner is. Someone this person compared under another name, or whose name the app couldn't say,
// gets the key only once the words are compared under the name shown now.
#[tokio::test]
async fn an_owner_compared_under_another_name_is_compared_again_before_they_get_the_key() {
    for shown in [Some(named("Mina")), None] {
        let t = made(&[]).await;
        let owner = t.owner.account;
        compare_as(&t.creator, owner, "Bo").await;

        let asked = t
            .creator
            .service
            .request_vault_key(t.vault, shown.clone())
            .await
            .unwrap();

        let waits = VaultKey::Starting {
            wait: VaultKeyWait::CompareOwner { owner },
        };
        assert_eq!(asked, waits, "{shown:?}");
        pass(&t.creator, t.vault).await.unwrap();
        assert_eq!(said(&t.creator, t.vault).await, waits, "{shown:?}");
        assert!(!wrapped_to(&t.server, t.vault, 1, owner), "{shown:?}");

        compare_as(&t.creator, owner, "Mina").await;
        let service = &t.creator.service;
        service.request_vault_key(t.vault, Some(named("Mina"))).await.unwrap();
        assert_eq!(said(&t.creator, t.vault).await, VaultKey::Held { newcomers_wait: None });
        assert!(wrapped_to(&t.server, t.vault, 1, owner), "{shown:?}");
    }
}

#[tokio::test]
async fn an_owner_compared_under_the_name_shown_gets_the_key_at_once() {
    let t = made(&[]).await;
    compare_as(&t.creator, t.owner.account, "Mina").await;

    let asked = t
        .creator
        .service
        .request_vault_key(t.vault, Some(named("Mina")))
        .await
        .unwrap();

    assert_eq!(asked, VaultKey::Held { newcomers_wait: None });
    assert!(wrapped_to(&t.server, t.vault, 1, t.owner.account));
}

// The server can name someone this person compares anyway, for another vault say. Nothing there says they own this one.
#[tokio::test]
async fn a_comparison_made_elsewhere_does_not_answer_who_the_owner_is() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare_as(&t.creator, owner, "Bo").await;
    let service = &t.creator.service;
    service.request_vault_key(t.vault, Some(named("Ana"))).await.unwrap();
    let waits = VaultKey::Starting {
        wait: VaultKeyWait::CompareOwner { owner },
    };

    compare_as(&t.creator, owner, "Bo").await;
    pass(&t.creator, t.vault).await.unwrap();

    assert_eq!(said(&t.creator, t.vault).await, waits);
    assert!(!wrapped_to(&t.server, t.vault, 1, owner));

    service.request_vault_key(t.vault, Some(named("Bo"))).await.unwrap();
    assert_eq!(said(&t.creator, t.vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(wrapped_to(&t.server, t.vault, 1, owner));
}

#[tokio::test]
async fn new_keys_accepted_elsewhere_do_not_answer_who_the_owner_is() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare_as(&t.creator, owner, "Bo").await;
    let service = &t.creator.service;
    let other_key = Ed25519Seed::generate().unwrap();
    served(
        &t.creator,
        t.vault,
        &[certificate(&signer(&t.owner).await, 2, &other_key)],
    )
    .await;
    service.request_vault_key(t.vault, Some(named("Ana"))).await.unwrap();
    assert_eq!(
        said(&t.creator, t.vault).await,
        VaultKey::Starting {
            wait: VaultKeyWait::OwnerKeysChanged { owner }
        }
    );

    let change = service.key_change(owner).await.unwrap().unwrap();
    service
        .accept_key_change(owner, change.offered_ik, Acceptance::Compared, named("Bo"))
        .await
        .unwrap();

    assert_eq!(
        said(&t.creator, t.vault).await,
        VaultKey::Starting {
            wait: VaultKeyWait::CompareOwner { owner }
        }
    );
    assert!(!wrapped_to(&t.server, t.vault, 1, owner));
}

// A comparison of someone nobody could name says nothing of who they are.
#[tokio::test]
async fn an_owner_the_app_cannot_name_waits_until_it_can() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    let nameless = ShownAs {
        name: Some(" ".to_owned()),
        email: None,
    };
    let words = t.creator.service.fingerprint(owner).await.unwrap();
    for shown in [ShownAs::default(), nameless] {
        t.creator
            .service
            .words_compared(owner, words.ik, shown.clone())
            .await
            .unwrap();
        let asked = t.creator.service.request_vault_key(t.vault, Some(shown)).await.unwrap();
        pass(&t.creator, t.vault).await.unwrap();

        let waits = VaultKey::Starting {
            wait: VaultKeyWait::OwnerUnknown,
        };
        assert_eq!(asked, waits);
        assert_eq!(said(&t.creator, t.vault).await, waits);
        assert!(!wrapped_to(&t.server, t.vault, 1, owner));
    }

    let asked = t
        .creator
        .service
        .request_vault_key(t.vault, Some(named("Mina")))
        .await
        .unwrap();
    assert_eq!(
        asked,
        VaultKey::Starting {
            wait: VaultKeyWait::CompareOwner { owner }
        }
    );
    compare_as(&t.creator, owner, "Mina").await;
    pass(&t.creator, t.vault).await.unwrap();
    assert_eq!(said(&t.creator, t.vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(wrapped_to(&t.server, t.vault, 1, owner));
}

// Another vault of the same team, whose server holds no certificate of anyone yet.
async fn another(t: &Vault, people: &[(AccountId, Role)]) -> TeamId {
    let vault = new_team();
    t.server.add_team(vault, people);
    t.server.set_vault(vault, t.team, Some(t.creator.account));
    vault
}

// The server's copy of the Owner's certificates, as the other vault has them.
fn brings_certificates(t: &Vault, vault: TeamId) {
    let prefix = format!("{}/", t.owner.account.to_wire());
    for record in t.server.records(ScopeOwner::Team(t.vault)) {
        if record.kind.as_str() == "key.member" && record.record_id.starts_with(&prefix) {
            t.server.plant(
                ScopeOwner::Team(vault),
                Kind::KeyMember,
                &record.record_id,
                record.fields.unwrap(),
            );
        }
    }
}

// This device knows the Owner has keys, so a server that leaves them out gets no vault only the maker opens.
#[tokio::test]
async fn an_owner_this_device_knows_is_waited_for_when_the_server_sends_no_certificate() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare(&t.creator, owner).await;
    let vault = another(&t, &[(owner, Role::Owner), (t.creator.account, Role::Admin)]).await;
    pass(&t.creator, vault).await.unwrap();

    let asked = t.creator.service.request_vault_key(vault, Some(mina())).await.unwrap();
    pass(&t.creator, vault).await.unwrap();

    let waits = VaultKey::Starting {
        wait: VaultKeyWait::OwnerKeys { owner },
    };
    assert_eq!(asked, waits);
    assert_eq!(said(&t.creator, vault).await, waits);
    assert!(!wrapped_to(&t.server, vault, 1, t.creator.account));

    brings_certificates(&t, vault);
    pass(&t.creator, vault).await.unwrap();
    assert_eq!(said(&t.creator, vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(wrapped_to(&t.server, vault, 1, owner));
}

#[tokio::test]
async fn a_vault_without_an_owner_on_its_list_waits_for_one() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare(&t.creator, owner).await;
    let vault = another(&t, &[(t.creator.account, Role::Admin)]).await;
    pass(&t.creator, vault).await.unwrap();

    let asked = t.creator.service.request_vault_key(vault, Some(mina())).await.unwrap();
    pass(&t.creator, vault).await.unwrap();

    let waits = VaultKey::Starting {
        wait: VaultKeyWait::OwnerUnknown,
    };
    assert_eq!(asked, waits);
    assert_eq!(said(&t.creator, vault).await, waits);
    assert!(!wrapped_to(&t.server, vault, 1, t.creator.account));

    t.server.set_role(vault, owner, Some(Role::Owner));
    brings_certificates(&t, vault);
    pass(&t.creator, vault).await.unwrap();
    assert_eq!(said(&t.creator, vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(wrapped_to(&t.server, vault, 1, owner));
}

// Which name the app showed isn't kept, so a request still open after a restart asks for the words again.
#[tokio::test]
async fn a_request_cut_off_by_a_restart_asks_about_the_owner_again() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare_as(&t.creator, owner, "Mina").await;
    t.creator.transport.refuse_next_push(RejectedCode::KeyDependency);
    t.creator
        .service
        .request_vault_key(t.vault, Some(named("Mina")))
        .await
        .unwrap();
    assert!(requested(&t.creator, t.vault).await);

    let restarted = t.creator.restarted();
    pass(&restarted, t.vault).await.unwrap();

    assert_eq!(
        said(&restarted, t.vault).await,
        VaultKey::Starting {
            wait: VaultKeyWait::CompareOwner { owner }
        }
    );
    compare_as(&restarted, owner, "Mina").await;
    restarted
        .service
        .request_vault_key(t.vault, Some(named("Mina")))
        .await
        .unwrap();
    assert_eq!(said(&restarted, t.vault).await, VaultKey::Held { newcomers_wait: None });
}

#[tokio::test]
async fn a_key_asked_for_before_the_plan_ended_starts_once_it_is_back() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();

    t.server.set_lapsed(true);
    pass(&t.creator, t.vault).await.unwrap();
    compare(&t.creator, owner).await;
    pass(&t.creator, t.vault).await.unwrap();

    assert!(requested(&t.creator, t.vault).await);
    assert!(!wrapped_to(&t.server, t.vault, 1, t.creator.account) && !wrapped_to(&t.server, t.vault, 1, owner));

    t.server.set_lapsed(false);
    pass(&t.creator, t.vault).await.unwrap();

    assert_eq!(said(&t.creator, t.vault).await, VaultKey::Held { newcomers_wait: None });
    assert!(!requested(&t.creator, t.vault).await);
    assert!(wrapped_to(&t.server, t.vault, 1, owner));
}

#[tokio::test]
async fn an_owner_who_made_the_vault_starts_its_key_at_once() {
    let t = made(&[]).await;
    t.server.set_vault(t.vault, t.team, Some(t.owner.account));
    pass(&t.owner, t.vault).await.unwrap();

    let asked = t.owner.service.request_vault_key(t.vault, Some(mina())).await.unwrap();

    assert_eq!(asked, VaultKey::Held { newcomers_wait: None });
    assert!(!requested(&t.owner, t.vault).await);
}

// Someone else's to start: the core asks nothing of the server, and nothing is remembered.
#[tokio::test]
async fn only_whoever_may_start_the_key_can_be_asked_to() {
    let t = made(&[]).await;

    let refused = t.owner.service.request_vault_key(t.vault, Some(mina())).await;

    assert_eq!(
        refused,
        Err(SyncError::Rejected {
            code: RejectedCode::Role
        })
    );
    assert!(!requested(&t.owner, t.vault).await);
    assert_eq!(t.owner.hooks.calls().last(), Some(&HookCall::PassSoon));
    // Once the creator's account is gone, it is the Owner's.
    t.server.set_vault(t.vault, t.team, None);
    pass(&t.owner, t.vault).await.unwrap();
    assert_eq!(said(&t.owner, t.vault).await, VaultKey::NoKey { by: t.owner.account });
    let asked = t.owner.service.request_vault_key(t.vault, Some(mina())).await.unwrap();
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

        t.creator
            .service
            .request_vault_key(t.vault, Some(mina()))
            .await
            .unwrap();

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

    assert!(
        t.creator
            .service
            .request_vault_key(t.vault, Some(mina()))
            .await
            .is_err()
    );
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
async fn the_owner_s_key_gets_no_wrap_while_their_words_differ_or_it_changed() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare(&t.creator, owner).await;
    assert_eq!(t.creator.pin(owner).await.unwrap().how, PinHow::Compared);
    let service = &t.creator.service;
    let shown = service.fingerprint(owner).await.unwrap();

    service.account_words_differ(owner, shown.ik).await.unwrap();
    let differed = service.request_vault_key(t.vault, Some(mina())).await.unwrap();
    let other_key = Ed25519Seed::generate().unwrap();
    served(
        &t.creator,
        t.vault,
        &[certificate(&signer(&t.owner).await, 2, &other_key)],
    )
    .await;
    let changed = said(&t.creator, t.vault).await;

    assert_eq!(
        differed,
        VaultKey::Starting {
            wait: VaultKeyWait::OwnerWordsDiffer { owner }
        }
    );
    assert_eq!(
        changed,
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
    VaultKeyEnd::Opens { people: vec![account] }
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
        t.creator
            .service
            .request_vault_key(t.vault, Some(mina()))
            .await
            .unwrap();
        pass(&t.owner, t.vault).await.unwrap();
        let editor = member(&t.server, editor_id, "editor-row").await;
        let other = member(&t.server, other_id, "other-row").await;
        pass(&editor, t.vault).await.unwrap();
        pass(&other, t.vault).await.unwrap();
        pass(&t.creator, t.vault).await.unwrap();
        for account in [editor_id, other_id] {
            t.creator
                .service
                .confirm_member(t.vault, account, mina())
                .await
                .unwrap();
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

// The first start after an older app wrote the state file: which team a scope belongs to isn't known until a pass reads
// it, and ending an alert before that judges every key again.
#[tokio::test]
async fn a_refused_key_stays_refused_until_the_scopes_are_read_again() {
    let editor_id = new_account();
    let t = made(&[(editor_id, Role::Editor)]).await;
    let owner = t.owner.account;
    compare(&t.creator, owner).await;
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    let editor = member(&t.server, editor_id, "editor-row").await;
    pass(&editor, t.vault).await.unwrap();
    pass(&t.creator, t.vault).await.unwrap();
    t.creator
        .service
        .confirm_member(t.vault, editor_id, mina())
        .await
        .unwrap();
    pass(&t.owner, t.vault).await.unwrap();
    t.server.set_vault(t.vault, t.team, None);
    pass(&editor, t.vault).await.unwrap();
    assert_eq!(said(&editor, t.vault).await, refused(ends_with(owner)));

    let mut txn = editor.txn().await;
    txn.delete(&RowKey::TeamScope(ScopeName::Team(t.vault))).await.unwrap();
    txn.commit().await.unwrap();
    let pin = editor.pin(owner).await.unwrap();
    editor.put(vec![Row::KeyPin(KeyPinRow { alert: true, ..pin })]).await;
    let editor = editor.restarted();
    compare(&editor, owner).await;

    assert!(!editor.pin(owner).await.unwrap().alert);
    assert!(!editor.service.team_keys(t.vault).await.unwrap().holder);
    pass(&editor, t.vault).await.unwrap();
    assert_eq!(said(&editor, t.vault).await, refused(ends_with(owner)));
    settled(&[&t.owner, &editor, &t.creator], t.vault, 2).await;
}

// The account part of a removal goes through, and the vault's rotation waits for the next sync.
pub(super) async fn removes_a_device(device: &Device, recovery: SecretString, vault: TeamId) {
    let scope = RowKey::Scope(ScopeName::Team(vault));
    let Some(Row::Scope(row)) = device.get(scope).await else {
        unreachable!("no scope row");
    };
    let refills = Row::Scope(ScopeRow {
        refill: true,
        ..row.clone()
    });
    device.put(vec![refills]).await;
    let review = device.service.begin_removal(recovery, Vec::new()).await.unwrap();
    device
        .service
        .finish_removal(review.review, Vec::new(), Vec::new())
        .await
        .unwrap();
    device.put(vec![Row::Scope(row)]).await;
    device.pull().await;
    pass(device, vault).await.unwrap();
}

async fn owes_a_rotation(device: &Device) -> bool {
    let rows = device.txn().await.scan(&RowRange::Table(Table::KeyPending)).await;
    !rows.unwrap().is_empty()
}

// The creator is no Admin any more, so the Owner's app changes the key, also while a member who just removed a device
// still owes a rotation. It leaves out whom that member confirmed before (0163). An Admin's app then changes the key once
// more, since only its own version meets the rotation it owes.
#[tokio::test]
async fn the_owner_s_change_waits_for_no_member_who_removed_a_device() {
    for confirms in [false, true] {
        let (member_id, other_id) = (new_account(), new_account());
        let role = if confirms { Role::Admin } else { Role::Editor };
        let t = made(&[(member_id, role), (other_id, Role::Editor)]).await;
        compare(&t.creator, t.owner.account).await;
        t.creator
            .service
            .request_vault_key(t.vault, Some(mina()))
            .await
            .unwrap();
        let (device, recovery) = member_with_recovery(&t.server, member_id, "member-row").await;
        let other = member(&t.server, other_id, "other-row").await;
        for one in [&t.owner, &device, &other, &t.creator] {
            pass(one, t.vault).await.unwrap();
        }
        t.creator
            .service
            .confirm_member(t.vault, member_id, mina())
            .await
            .unwrap();
        pass(&device, t.vault).await.unwrap();
        if confirms {
            device.service.confirm_member(t.vault, other_id, mina()).await.unwrap();
        }
        removes_a_device(&device, recovery, t.vault).await;
        t.server.set_role(t.vault, t.creator.account, Some(Role::Editor));

        pass(&t.owner, t.vault).await.unwrap();

        let given = |version: u32| {
            let vault = uuid_to_wire(t.vault.0);
            let to = format!("{vault}/team/{version}/account/{}/1", other_id.to_wire());
            t.server.stored(ScopeOwner::Team(t.vault), "key.wrap", &to).is_some()
        };
        assert_eq!(given(1), confirms);
        assert_eq!(version(&t.owner, t.vault).await, 2);
        assert!(!given(2), "confirms {confirms}");
        assert!(owes_a_rotation(&device).await);
        pass(&device, t.vault).await.unwrap();
        device.service.resume_rotation(v(2)).await.unwrap();
        assert!(!owes_a_rotation(&device).await, "confirms {confirms}");
        settled(&[&t.owner, &device], t.vault, if confirms { 3 } else { 2 }).await;
        assert!(!given(3), "confirms {confirms}");
    }
}

// A server hid the editor's old wrap from the creator, who confirmed them again, and says nothing is due. The lost device
// still opens the version, so the editor's app keeps asking for a new one.
#[tokio::test]
async fn a_version_the_removed_device_still_opens_does_not_end_the_rotation_owed_for_it() {
    let editor_id = new_account();
    let t = made(&[(editor_id, Role::Editor)]).await;
    compare(&t.creator, t.owner.account).await;
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    let (editor, recovery) = member_with_recovery(&t.server, editor_id, "editor-row").await;
    for one in [&t.owner, &editor, &t.creator] {
        pass(one, t.vault).await.unwrap();
    }
    t.creator
        .service
        .confirm_member(t.vault, editor_id, mina())
        .await
        .unwrap();
    pass(&editor, t.vault).await.unwrap();
    removes_a_device(&editor, recovery, t.vault).await;
    t.server.set_rotation_due(t.vault, false);
    pass(&t.creator, t.vault).await.unwrap();
    let key = RowKey::KeyVersion(ScopeName::Team(t.vault), KeyPurpose::Team);
    let Some(Row::KeyVersion(mut row)) = t.creator.get(key).await else {
        panic!("no version");
    };
    row.holders.retain(|holder| holder.account != editor_id);
    t.creator.put(vec![Row::KeyVersion(row)]).await;
    t.creator
        .service
        .confirm_member(t.vault, editor_id, mina())
        .await
        .unwrap();
    pass(&editor, t.vault).await.unwrap();

    editor.service.resume_rotation(v(2)).await.unwrap();

    let to = format!("{}/team/1/account/{}", uuid_to_wire(t.vault.0), editor_id.to_wire());
    for av in [1, 2] {
        let wrap = t
            .server
            .stored(ScopeOwner::Team(t.vault), "key.wrap", &format!("{to}/{av}"));
        assert!(wrap.is_some(), "no wrap at {av}");
    }
    assert!(owes_a_rotation(&editor).await);
    t.server.set_rotation_due(t.vault, true);
    pass(&editor, t.vault).await.unwrap();
    editor.service.resume_rotation(v(2)).await.unwrap();
    assert_eq!(version(&editor, t.vault).await, 2);
    assert!(!owes_a_rotation(&editor).await);
}

async fn settled(devices: &[&Device], vault: TeamId, at: u32) {
    for _ in 0..3 {
        for device in devices {
            pass(device, vault).await.unwrap();
        }
    }
    for device in devices {
        assert_eq!(said(device, vault).await, VaultKey::Held { newcomers_wait: None });
        assert_eq!(version(device, vault).await, at);
    }
}

fn refused(ends: VaultKeyEnd) -> VaultKey {
    VaultKey::Refused { ends }
}

fn unconfirmed(ends: VaultKeyEnd) -> VaultKey {
    VaultKey::Unconfirmed { ends }
}

// Words answered wrong once must not cost the creator the vault: the Owner's app changes no key for it, and the row
// says what this person has to settle.
#[tokio::test]
async fn words_that_do_not_match_change_no_key_and_end_with_words_that_do() {
    let admin_id = new_account();
    let t = made(&[(admin_id, Role::Admin)]).await;
    let creator = t.creator.account;
    compare(&t.creator, t.owner.account).await;
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    let admin = member(&t.server, admin_id, "admin-row").await;
    pass(&admin, t.vault).await.unwrap();
    pass(&t.creator, t.vault).await.unwrap();
    t.creator
        .service
        .confirm_member(t.vault, admin_id, mina())
        .await
        .unwrap();
    settled(&[&t.owner, &admin, &t.creator], t.vault, 1).await;

    let doubters = [&t.owner, &admin];
    for device in doubters {
        let shown = device.service.fingerprint(creator).await.unwrap();
        device.service.account_words_differ(creator, shown.ik).await.unwrap();
    }
    for _ in 0..3 {
        for device in [&t.owner, &admin, &t.creator] {
            pass(device, t.vault).await.unwrap();
        }
    }
    for device in doubters {
        assert_eq!(version(device, t.vault).await, 1);
        assert_eq!(
            said(device, t.vault).await,
            VaultKey::Held {
                newcomers_wait: Some(VaultKeyEnd::SettleAlert { account: creator })
            }
        );
    }
    assert_eq!(said(&t.creator, t.vault).await, VaultKey::Held { newcomers_wait: None });

    for device in doubters {
        compare(device, creator).await;
    }
    settled(&[&t.owner, &admin, &t.creator], t.vault, 1).await;
}

// Their app stays on the version it has until then, and the server takes nothing under that one.
#[tokio::test]
async fn a_holder_who_doubts_whoever_changed_the_key_is_told_to_settle_that() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare(&t.creator, owner).await;
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    settled(&[&t.creator, &t.owner], t.vault, 1).await;
    let shown = t.creator.service.fingerprint(owner).await.unwrap();
    t.creator.service.account_words_differ(owner, shown.ik).await.unwrap();
    assert_eq!(said(&t.creator, t.vault).await, VaultKey::Held { newcomers_wait: None });

    t.server.set_rotation_due(t.vault, true);
    pass(&t.owner, t.vault).await.unwrap();
    pass(&t.creator, t.vault).await.unwrap();

    assert_eq!(version(&t.creator, t.vault).await, 1);
    assert_eq!(
        said(&t.creator, t.vault).await,
        VaultKey::WordsDiffer { account: owner }
    );
    compare(&t.creator, owner).await;
    settled(&[&t.owner, &t.creator], t.vault, 2).await;
}

// X confirmed Y, and Y signed the next key. The alert is on X alone.
#[tokio::test]
async fn a_holder_who_doubts_whoever_confirmed_the_next_signer_is_told_to_settle_that() {
    let (between_id, signer_id) = (new_account(), new_account());
    let t = made(&[(between_id, Role::Admin)]).await;
    compare(&t.creator, t.owner.account).await;
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    let between = member(&t.server, between_id, "between-row").await;
    pass(&between, t.vault).await.unwrap();
    settled(&[&t.creator, &t.owner], t.vault, 1).await;
    t.creator
        .service
        .confirm_member(t.vault, between_id, mina())
        .await
        .unwrap();
    settled(&[&t.creator, &between], t.vault, 1).await;
    let shown = t.creator.service.fingerprint(between_id).await.unwrap();
    t.creator
        .service
        .account_words_differ(between_id, shown.ik)
        .await
        .unwrap();

    t.server.set_role(t.vault, signer_id, Some(Role::Admin));
    let next = member(&t.server, signer_id, "next-row").await;
    pass(&next, t.vault).await.unwrap();
    pass(&between, t.vault).await.unwrap();
    between
        .service
        .confirm_member(t.vault, signer_id, mina())
        .await
        .unwrap();
    pass(&between, t.vault).await.unwrap();
    pass(&next, t.vault).await.unwrap();
    t.server.set_rotation_due(t.vault, true);
    pass(&next, t.vault).await.unwrap();
    pass(&t.creator, t.vault).await.unwrap();

    assert_eq!(version(&next, t.vault).await, 2);
    assert_eq!(version(&t.creator, t.vault).await, 1);
    assert_eq!(
        said(&t.creator, t.vault).await,
        VaultKey::WordsDiffer { account: between_id }
    );
    compare(&t.creator, between_id).await;
    settled(&[&next, &t.creator], t.vault, 2).await;
}

// Settling the alert for a made-up version would only stop the device.
#[tokio::test]
async fn a_next_version_its_signer_did_not_sign_asks_the_person_nothing() {
    let t = made(&[]).await;
    let owner = t.owner.account;
    compare(&t.creator, owner).await;
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    settled(&[&t.creator, &t.owner], t.vault, 1).await;
    let shown = t.creator.service.fingerprint(owner).await.unwrap();
    t.creator.service.account_words_differ(owner, shown.ik).await.unwrap();

    let by = impostor(&t.owner).await;
    let made_up = version_object(t.vault, 2, &ScopeKey::generate().unwrap(), &by);
    served(&t.creator, t.vault, &[made_up]).await;

    assert_eq!(said(&t.creator, t.vault).await, VaultKey::Held { newcomers_wait: None });
}

// The pull was cut off after the key came and before the roster was read, so nothing says yet who made the vault now.
// Settling an alert then takes no key on the answer of an earlier pass.
#[tokio::test]
async fn an_alert_settled_after_a_pull_was_cut_off_takes_no_key_on_an_older_list() {
    let editor_id = new_account();
    let t = made(&[(editor_id, Role::Editor)]).await;
    let creator = t.creator.account;
    compare(&t.creator, t.owner.account).await;
    let editor = member(&t.server, editor_id, "editor-row").await;
    pass(&editor, t.vault).await.unwrap();
    let shown = editor.service.fingerprint(creator).await.unwrap();
    editor.service.account_words_differ(creator, shown.ik).await.unwrap();
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    pass(&t.creator, t.vault).await.unwrap();
    t.creator
        .service
        .confirm_member(t.vault, editor_id, mina())
        .await
        .unwrap();

    pull_team(&editor, t.vault).await;
    compare(&editor, creator).await;
    assert!(!editor.service.team_keys(t.vault).await.unwrap().holder);
    assert_eq!(said(&editor, t.vault).await, VaultKey::Reading);

    pass(&editor, t.vault).await.unwrap();
    assert!(editor.service.team_keys(t.vault).await.unwrap().holder);
}

// The Owner never read the key and only someone who may not confirm has it. Made an Admin, their app signs the next one.
#[tokio::test]
async fn a_key_only_an_editor_has_goes_on_once_they_are_an_admin() {
    let editor_id = new_account();
    let t = made(&[(editor_id, Role::Editor)]).await;
    compare(&t.creator, t.owner.account).await;
    t.creator
        .service
        .request_vault_key(t.vault, Some(mina()))
        .await
        .unwrap();
    let editor = member(&t.server, editor_id, "editor-row").await;
    pass(&editor, t.vault).await.unwrap();
    pass(&t.creator, t.vault).await.unwrap();
    t.creator
        .service
        .confirm_member(t.vault, editor_id, mina())
        .await
        .unwrap();
    pass(&editor, t.vault).await.unwrap();
    t.server.set_vault(t.vault, t.team, None);
    t.server.set_role(t.vault, t.creator.account, None);
    t.server.set_rotation_due(t.vault, false);

    pass(&t.owner, t.vault).await.unwrap();
    assert_eq!(
        said(&t.owner, t.vault).await,
        refused(VaultKeyEnd::MakeAdmin {
            people: vec![editor_id],
            otherwise: VaultKeyElse::AddBack {
                account: t.creator.account
            }
        })
    );

    t.server.set_role(t.vault, editor_id, Some(Role::Admin));
    for _ in 0..2 {
        pass(&editor, t.vault).await.unwrap();
    }
    pass(&t.owner, t.vault).await.unwrap();
    assert_eq!(
        said(&t.owner, t.vault).await,
        refused(VaultKeyEnd::Compare { with: editor_id })
    );
    compare(&t.owner, editor_id).await;
    settled(&[&t.owner, &editor], t.vault, 3).await;
}

// The creator left before the Owner's app ever read the key, and the one other person who has it only received it. Their
// app signs the next version, so the Owner has someone to compare, takes that key, and changes it for everyone else.
#[tokio::test]
async fn an_owner_who_never_took_the_key_takes_it_from_an_admin_they_compared() {
    for marked in [false, true] {
        let (admin_id, editor_id) = (new_account(), new_account());
        let t = made(&[(admin_id, Role::Admin), (editor_id, Role::Editor)]).await;
        compare(&t.creator, t.owner.account).await;
        t.creator
            .service
            .request_vault_key(t.vault, Some(mina()))
            .await
            .unwrap();
        let admin = member(&t.server, admin_id, "admin-row").await;
        let editor = member(&t.server, editor_id, "editor-row").await;
        pass(&admin, t.vault).await.unwrap();
        pass(&editor, t.vault).await.unwrap();
        pass(&t.creator, t.vault).await.unwrap();
        t.creator
            .service
            .confirm_member(t.vault, admin_id, mina())
            .await
            .unwrap();
        pass(&admin, t.vault).await.unwrap();
        t.server.set_vault(t.vault, t.team, None);
        t.server.set_role(t.vault, t.creator.account, None);
        if !marked {
            t.server.set_rotation_due(t.vault, false);
        }

        pass(&t.owner, t.vault).await.unwrap();
        assert_eq!(
            said(&t.owner, t.vault).await,
            refused(VaultKeyEnd::HolderSigns {
                people: vec![admin_id],
                otherwise: VaultKeyElse::AddBack {
                    account: t.creator.account
                }
            })
        );

        pass(&admin, t.vault).await.unwrap();
        pass(&admin, t.vault).await.unwrap();
        assert_eq!(version(&admin, t.vault).await, 2);
        admin.service.confirm_member(t.vault, editor_id, mina()).await.unwrap();
        pass(&editor, t.vault).await.unwrap();
        pass(&t.owner, t.vault).await.unwrap();
        assert_eq!(
            said(&t.owner, t.vault).await,
            refused(VaultKeyEnd::Compare { with: admin_id })
        );
        compare(&editor, admin_id).await;
        pass(&editor, t.vault).await.unwrap();
        assert_eq!(said(&editor, t.vault).await, refused(ends_with(t.owner.account)));

        compare(&t.owner, admin_id).await;
        settled(&[&t.owner, &admin, &editor], t.vault, 3).await;
    }
}

#[tokio::test]
async fn an_owner_with_no_keys_sets_them_up_and_is_confirmed_first() {
    let server = FakeServer::new();
    let (creator_id, owner_id, admin_id, editor_id) = (new_account(), new_account(), new_account(), new_account());
    let (team, vault) = (new_team(), new_team());
    server.add_team(
        vault,
        &[
            (owner_id, Role::Owner),
            (creator_id, Role::Admin),
            (admin_id, Role::Admin),
            (editor_id, Role::Editor),
        ],
    );
    server.set_vault(vault, team, Some(creator_id));
    let creator = member(&server, creator_id, "creator-row").await;
    let admin = member(&server, admin_id, "admin-row").await;
    let editor = member(&server, editor_id, "editor-row").await;
    for device in [&creator, &admin, &editor] {
        pass(device, vault).await.unwrap();
    }
    creator.service.request_vault_key(vault, Some(mina())).await.unwrap();
    pass(&creator, vault).await.unwrap();
    assert_eq!(said(&creator, vault).await, VaultKey::Held { newcomers_wait: None });
    creator.service.confirm_member(vault, admin_id, mina()).await.unwrap();
    pass(&admin, vault).await.unwrap();
    server.set_vault(vault, team, None);
    server.set_role(vault, creator_id, None);
    pass(&admin, vault).await.unwrap();
    admin.service.confirm_member(vault, editor_id, mina()).await.unwrap();
    pass(&editor, vault).await.unwrap();
    assert_eq!(
        said(&editor, vault).await,
        refused(VaultKeyEnd::OwnerSetsUpKeys {
            owner: owner_id,
            by: vec![admin_id]
        })
    );

    let owner = member(&server, owner_id, "owner-row").await;
    pass(&owner, vault).await.unwrap();
    pass(&editor, vault).await.unwrap();
    let confirms = VaultKeyEnd::Confirm {
        account: owner_id,
        by: vec![admin_id],
    };
    assert_eq!(said(&owner, vault).await, unconfirmed(confirms.clone()));
    assert_eq!(said(&editor, vault).await, refused(confirms));

    pass(&admin, vault).await.unwrap();
    admin.service.confirm_member(vault, owner_id, mina()).await.unwrap();
    pass(&owner, vault).await.unwrap();
    assert_eq!(
        said(&owner, vault).await,
        refused(VaultKeyEnd::Compare { with: admin_id })
    );
    compare(&owner, admin_id).await;
    settled(&[&owner, &admin, &editor], vault, 3).await;
}

// Nobody but the creator had the key. Once they are back in the vault, there is someone to compare. An Admin whom the
// server still names as the creator needs no comparison.
#[tokio::test]
async fn a_key_only_the_creator_who_left_had_waits_for_them_or_for_the_vault_s_end() {
    for (role, named) in [
        (Role::Admin, false),
        (Role::Editor, false),
        (Role::Editor, true),
        (Role::Admin, true),
    ] {
        let t = made(&[]).await;
        let (creator, owner) = (t.creator.account, t.owner.account);
        compare(&t.creator, owner).await;
        t.creator
            .service
            .request_vault_key(t.vault, Some(mina()))
            .await
            .unwrap();
        t.server.set_role(t.vault, creator, None);

        pass(&t.owner, t.vault).await.unwrap();
        assert_eq!(
            said(&t.owner, t.vault).await,
            refused(VaultKeyEnd::AddBack { account: creator })
        );

        t.server.set_role(t.vault, creator, Some(role));
        if !named {
            t.server.set_vault(t.vault, t.team, None);
        }
        pass(&t.owner, t.vault).await.unwrap();
        if named && role == Role::Admin {
            assert!(t.owner.service.team_keys(t.vault).await.unwrap().holder);
        } else {
            assert_eq!(
                said(&t.owner, t.vault).await,
                refused(VaultKeyEnd::Compare { with: creator }),
                "{role:?}, named {named}"
            );
            compare(&t.owner, creator).await;
        }
        for _ in 0..2 {
            pass(&t.owner, t.vault).await.unwrap();
        }
        assert_eq!(said(&t.owner, t.vault).await, VaultKey::Held { newcomers_wait: None });
        assert_eq!(version(&t.owner, t.vault).await, 2);
    }
}

#[tokio::test]
async fn a_team_s_first_vault_has_no_such_row() {
    let t = made(&[]).await;
    let first = new_team();
    t.server.add_team(first, &[(t.owner.account, Role::Owner)]);
    pass(&t.owner, first).await.unwrap();

    assert_eq!(t.owner.service.vault_key(first).await.unwrap(), None);
    assert!(t.owner.service.request_vault_key(first, Some(mina())).await.is_err());
    assert!(!requested(&t.owner, first).await);
}
