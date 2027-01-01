// A person makes a vault, puts people in it, leaves it and deletes it (0160), with the key's part done by the passes.

use std::sync::Arc;

use tablepro_keys::encoding::{AccountId, TeamId, random_uuid, uuid_to_wire};
use tablepro_sync::api::key_flows::{Acceptance, AccountFlows, ShownAs, TeamFlows, VaultKey};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::TeamLibraryControl;
use tablepro_sync::api::transport::TransportError;
use tablepro_sync::api::vaults::{VaultAdded, VaultRemovalRisk};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use super::device::Device;
use super::harness::new_account;
use super::team_encryption::{changes_its_key, versions_wrapped_to};
use super::team_library_sealed::joined;

struct Team {
    server: Arc<FakeServer>,
    id: TeamId,
    owner: Device,
    maker: Device,
    other: Device,
}

async fn signed_in(server: &Arc<FakeServer>, account: AccountId, row: &str) -> Device {
    let device = Device::new(server, account, row).await;
    device.genesis().await;
    device.pass().await;
    device
}

async fn team() -> Team {
    let team = team_before_the_owner_has_keys().await;
    team.owner.genesis().await;
    team.owner.pass().await;
    team.maker.pass().await;
    team
}

async fn team_before_the_owner_has_keys() -> Team {
    let server = FakeServer::new();
    server.set_sealed_library(true);
    let (owner, maker, other) = (new_account(), new_account(), new_account());
    let id = TeamId(random_uuid().unwrap());
    server.add_team(
        id,
        &[(owner, Role::Owner), (maker, Role::Member), (other, Role::Member)],
    );
    let team = Team {
        owner: Device::new(&server, owner, "dev_owner").await,
        maker: signed_in(&server, maker, "dev_maker").await,
        other: signed_in(&server, other, "dev_other").await,
        server,
        id,
    };
    team.maker.pass().await;
    team
}

// How the app shows everyone here.
pub(super) fn mina() -> ShownAs {
    shown("Mina", "mina@example.com")
}

async fn compare(device: &Device, account: AccountId) {
    let shown = device.keys.fingerprint(account).await.unwrap();
    device.keys.words_compared(account, shown.ik, mina()).await.unwrap();
}

async fn accept(device: &Device, account: AccountId) {
    let change = device.keys.key_change(account).await.unwrap().unwrap();
    device
        .keys
        .accept_key_change(account, change.offered_ik, Acceptance::Compared, ShownAs::default())
        .await
        .unwrap();
}

async fn holds(device: &Device, vault: TeamId) -> bool {
    device.keys.team_keys(vault).await.unwrap().holder
}

async fn vaults(device: &Device, team: TeamId) -> Vec<(TeamId, String)> {
    let listed = device.sync.team_vaults(team).await.unwrap();
    listed.vaults.into_iter().map(|vault| (vault.id, vault.name)).collect()
}

#[tokio::test]
async fn a_vault_made_here_gets_its_key_and_whoever_was_compared_gets_it_with_their_place() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.maker, t.other.account).await;

    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    assert_eq!(
        t.maker.keys.vault_key(vault).await.unwrap(),
        Some(VaultKey::Held { newcomers_wait: None })
    );
    let marker = t.server.stored(ScopeOwner::Team(vault), "library_state", "state");
    assert!(marker.is_some(), "the creator's device marks the vault as encrypted");
    let added = t
        .maker
        .sync
        .put_vault_person(vault, t.other.account, Role::Editor, mina())
        .await
        .unwrap();
    assert_eq!(added, VaultAdded::KeyFollows);
    t.maker.pass().await;

    for device in [&t.other, &t.owner] {
        device.pass().await;
        assert!(holds(device, vault).await);
    }
    assert!(vaults(&t.other, t.id).await.contains(&(vault, "Payments".to_owned())));
}

// The maker changed their key, changed the vault's and left. The device named in no list any more is still asked about.
#[tokio::test]
async fn a_vault_s_version_behind_the_new_key_of_someone_who_left_is_taken_once_compared() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.maker, t.other.account).await;
    let vault = t.maker.sync.make_vault(t.id, "Payments".to_owned()).await.unwrap().id;
    t.maker.pass().await;
    let put = t
        .maker
        .sync
        .put_vault_person(vault, t.other.account, Role::Editor, ShownAs::default());
    assert_eq!(put.await.unwrap(), VaultAdded::KeyFollows);
    for device in [&t.maker, &t.other, &t.owner] {
        device.pass().await;
    }
    assert!(holds(&t.other, vault).await);
    let left = t.maker.account;
    changes_its_key(&t.server, &t.maker).await;
    for device in [&t.maker, &t.maker, &t.owner] {
        device.pass().await;
    }
    accept(&t.owner, left).await;
    t.owner
        .keys
        .confirm_member(vault, left, ShownAs::default())
        .await
        .unwrap();
    t.maker.pass().await;
    t.maker.keys.rotate_team(vault, Vec::new()).await.unwrap();
    t.maker.sync.remove_vault_person(vault, left, false).await.unwrap();
    t.other.pass().await;
    assert_eq!(
        t.other.keys.vault_key(vault).await.unwrap(),
        Some(VaultKey::KeysChanged { account: left })
    );
    let keys = t.other.keys.team_keys(vault).await.unwrap();
    assert!(keys.members.iter().all(|member| member.account != left));
    assert_eq!(keys.next_waits_for.map(|waits| waits.account), Some(left));
    let had = versions_wrapped_to(&t.server, vault, left);

    accept(&t.other, left).await;
    for _ in 0..2 {
        for device in [&t.other, &t.owner] {
            device.pass().await;
        }
    }
    let taken = t.other.keys.team_keys(vault).await.unwrap();
    assert!(taken.holder && taken.version > keys.version);
    assert_eq!(taken.next_waits_for, None);
    assert_eq!(versions_wrapped_to(&t.server, vault, left), had);
}

fn shown(name: &str, email: &str) -> ShownAs {
    ShownAs {
        name: Some(name.to_owned()),
        email: Some(email.to_owned()),
    }
}

// The server says whom an account belongs to, so it could show one this person compared under someone else's name.
#[tokio::test]
async fn someone_compared_under_another_name_is_compared_again_before_they_get_the_key() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    let who = t.other.account;
    let ik = t.maker.keys.fingerprint(who).await.unwrap().ik;
    let (cafe, bob) = (
        shown("Ana Caf\u{e9}", "ana@example.com"),
        shown("Bob", "bob@example.com"),
    );
    t.maker.keys.words_compared(who, ik, cafe.clone()).await.unwrap();
    let put = |name| t.maker.sync.put_vault_person(vault, who, Role::Editor, name);

    for other in [
        bob.clone(),
        shown("Ana Caf\u{e9}", "bob@example.com"),
        shown("Bob", "ana@example.com"),
        ShownAs::default(),
    ] {
        assert_eq!(put(other.clone()).await.unwrap(), VaultAdded::Confirm, "{other:?}");
        t.maker.pass().await;
        let refused = t.maker.keys.confirm_member(vault, who, other).await;
        assert_eq!(refused.unwrap_err().code(), "sync.name_changed");
        t.other.pass().await;
        assert!(!holds(&t.other, vault).await);
    }
    let words = t.maker.keys.fingerprint(who).await.unwrap();
    assert_eq!(words.compared_as, Some(cafe));

    t.maker.keys.words_compared(who, ik, bob.clone()).await.unwrap();
    t.maker.keys.confirm_member(vault, who, bob.clone()).await.unwrap();
    t.other.pass().await;
    assert!(holds(&t.other, vault).await);
    assert_eq!(t.maker.keys.fingerprint(who).await.unwrap().compared_as, Some(bob));
}

// The key hasn't gone yet, so the later answer counts.
#[tokio::test]
async fn someone_put_in_again_under_another_name_waits_for_the_words() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    let who = t.other.account;
    let ik = t.maker.keys.fingerprint(who).await.unwrap().ik;
    let (ana, bob) = (shown("Ana", "ana@example.com"), shown("Bob", "bob@example.com"));
    t.maker.keys.words_compared(who, ik, ana.clone()).await.unwrap();
    let put = |name| t.maker.sync.put_vault_person(vault, who, Role::Editor, name);

    assert_eq!(put(ana).await.unwrap(), VaultAdded::KeyFollows);
    assert_eq!(put(bob).await.unwrap(), VaultAdded::Confirm);
    t.maker.pass().await;
    t.other.pass().await;

    assert!(!holds(&t.other, vault).await);
}

#[tokio::test]
async fn the_same_name_typed_another_way_asks_nothing() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    let who = t.other.account;
    let ik = t.maker.keys.fingerprint(who).await.unwrap().ik;
    let compared = shown("Ana Caf\u{e9}", "ana@example.com");
    t.maker.keys.words_compared(who, ik, compared).await.unwrap();

    let now = shown(" Ana Cafe\u{301} ", " Ana@Example.com");
    let added = t.maker.sync.put_vault_person(vault, who, Role::Editor, now).await;

    assert_eq!(added.unwrap(), VaultAdded::KeyFollows);
}

// Whoever nobody compared waits for the person, and so does one whose words stopped matching before the pass.
#[tokio::test]
async fn someone_not_compared_waits_to_be_confirmed() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    let put = || {
        t.maker
            .sync
            .put_vault_person(vault, t.other.account, Role::Editor, mina())
    };

    assert_eq!(put().await.unwrap(), VaultAdded::Confirm);
    t.maker.pass().await;
    t.other.pass().await;
    assert!(!holds(&t.other, vault).await);

    compare(&t.maker, t.other.account).await;
    assert_eq!(put().await.unwrap(), VaultAdded::KeyFollows);
    let shown = t.maker.keys.fingerprint(t.other.account).await.unwrap();
    t.maker
        .keys
        .account_words_differ(t.other.account, shown.ik)
        .await
        .unwrap();
    t.maker.pass().await;
    t.other.pass().await;
    assert!(!holds(&t.other, vault).await);
}

// They are put in while the vault has no key yet, and get it with the first one. Another role asks for nothing more.
#[tokio::test]
async fn someone_put_in_before_the_key_starts_gets_it_too() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.maker, t.other.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    let put = |role| t.maker.sync.put_vault_person(vault, t.other.account, role, mina());

    assert_eq!(put(Role::Editor).await.unwrap(), VaultAdded::KeyFollows);
    let risk = t.maker.sync.vault_removal_risk(vault, t.other.account).await.unwrap();
    assert_eq!(risk, None);
    t.maker.pass().await;
    t.maker.pass().await;
    t.other.pass().await;
    assert!(holds(&t.other, vault).await);

    let version = t.maker.keys.team_keys(vault).await.unwrap().version;
    assert_eq!(put(Role::Admin).await.unwrap(), VaultAdded::KeyFollows);
    t.maker.pass().await;
    assert_eq!(t.maker.keys.team_keys(vault).await.unwrap().version, version);
}

// Taken out before a pass read them there, they get no key when someone else puts them back.
#[tokio::test]
async fn someone_taken_out_again_gets_no_key_by_itself() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.maker, t.other.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    t.owner.pass().await;
    let (maker, owner) = (&t.maker.sync, &t.owner.sync);

    maker
        .put_vault_person(vault, t.other.account, Role::Editor, mina())
        .await
        .unwrap();
    maker.remove_vault_person(vault, t.other.account, false).await.unwrap();
    owner
        .put_vault_person(vault, t.other.account, Role::Editor, mina())
        .await
        .unwrap();
    for device in [&t.maker, &t.maker, &t.other] {
        device.pass().await;
    }
    assert!(!holds(&t.other, vault).await);
}

// As above, but the owner takes them out, and the maker's next pass reads the vault without them.
#[tokio::test]
async fn someone_another_admin_took_out_gets_no_key_by_itself_once_back() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.maker, t.other.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    t.owner.pass().await;
    let put = async |device: &Device| {
        let put = device
            .sync
            .put_vault_person(vault, t.other.account, Role::Editor, mina());
        put.await.unwrap()
    };

    assert_eq!(put(&t.maker).await, VaultAdded::KeyFollows);
    t.owner
        .sync
        .remove_vault_person(vault, t.other.account, false)
        .await
        .unwrap();
    t.maker.pass().await;
    assert_eq!(put(&t.owner).await, VaultAdded::Confirm);
    for device in [&t.maker, &t.maker, &t.other] {
        device.pass().await;
    }
    assert!(!holds(&t.other, vault).await);
}

// The server took them out, and the maker's app never heard so.
#[tokio::test]
async fn someone_taken_out_with_the_answer_lost_gets_no_key_by_itself() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.maker, t.other.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    t.owner.pass().await;
    let maker = &t.maker.sync;

    maker
        .put_vault_person(vault, t.other.account, Role::Editor, mina())
        .await
        .unwrap();
    t.maker.wire.lose_next_removal();
    assert!(maker.remove_vault_person(vault, t.other.account, false).await.is_err());
    t.owner
        .sync
        .put_vault_person(vault, t.other.account, Role::Editor, mina())
        .await
        .unwrap();
    for device in [&t.maker, &t.maker, &t.other] {
        device.pass().await;
    }
    assert!(!holds(&t.other, vault).await);
}

// The owner took them out and changed the key, and the maker's device still counts them among those who have it.
#[tokio::test]
async fn someone_put_back_after_the_key_changed_is_not_said_to_have_it() {
    for compared in [false, true] {
        let t = team().await;
        compare(&t.maker, t.owner.account).await;
        compare(&t.owner, t.other.account).await;
        let vault = t
            .maker
            .sync
            .make_vault(t.id, "Payments".to_owned(), Some(mina()))
            .await
            .unwrap()
            .id;
        t.maker.pass().await;
        t.owner.pass().await;
        t.owner
            .sync
            .put_vault_person(vault, t.other.account, Role::Editor, mina())
            .await
            .unwrap();
        for device in [&t.owner, &t.other, &t.maker] {
            device.pass().await;
        }
        assert!(holds(&t.other, vault).await);
        let put = |role| t.maker.sync.put_vault_person(vault, t.other.account, role, mina());
        assert_eq!(put(Role::Member).await.unwrap(), VaultAdded::KeyFollows, "a new role");

        t.owner
            .sync
            .remove_vault_person(vault, t.other.account, false)
            .await
            .unwrap();
        t.owner.pass().await;
        if compared {
            compare(&t.maker, t.other.account).await;
        }
        let said = put(Role::Editor).await.unwrap();
        for device in [&t.maker, &t.maker, &t.other] {
            device.pass().await;
        }

        let expected = if compared {
            VaultAdded::KeyFollows
        } else {
            VaultAdded::Confirm
        };
        assert_eq!(said, expected);
        assert_eq!(holds(&t.other, vault).await, compared);
    }
}

// The key hangs on the maker, whose words didn't match for the owner. Nobody new would take it from the owner.
#[tokio::test]
async fn no_key_is_said_to_follow_while_an_alert_is_open_on_whoever_started_it() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.owner, t.other.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    t.owner.pass().await;
    let shown = t.owner.keys.fingerprint(t.maker.account).await.unwrap();
    t.owner
        .keys
        .account_words_differ(t.maker.account, shown.ik)
        .await
        .unwrap();

    let added = t
        .owner
        .sync
        .put_vault_person(vault, t.other.account, Role::Editor, mina())
        .await
        .unwrap();
    assert_eq!(added, VaultAdded::Confirm);
}

// The owner had no keys when the vault was made, so they wait for its key and can't tell who would be the last with it.
#[tokio::test]
async fn whoever_waits_for_the_key_is_told_that_taking_someone_out_may_lose_it() {
    let t = team_before_the_owner_has_keys().await;
    compare(&t.maker, t.other.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    t.owner.genesis().await;
    t.owner.pass().await;
    let (maker, other) = (t.maker.account, t.other.account);
    let risk = |account| t.owner.sync.vault_removal_risk(vault, account);
    let from = |confirmers| Some(VaultRemovalRisk { confirmers });

    assert_eq!(risk(maker).await.unwrap(), from(vec![maker]));
    let refused = t.owner.sync.remove_vault_person(vault, maker, false).await.unwrap_err();
    assert_eq!(refused.code(), "sync.vault_key_at_risk");

    t.maker
        .sync
        .put_vault_person(vault, other, Role::Admin, mina())
        .await
        .unwrap();
    for device in [&t.maker, &t.other, &t.owner] {
        device.pass().await;
    }
    let mut both = risk(maker).await.unwrap().unwrap().confirmers;
    both.sort();
    let mut expected = vec![maker, other];
    expected.sort();
    assert_eq!(both, expected);
    assert_eq!(t.maker.sync.vault_removal_risk(vault, other).await.unwrap(), None);

    t.owner.sync.remove_vault_person(vault, maker, true).await.unwrap();
    assert!(!vaults(&t.maker, t.id).await.iter().any(|(id, _)| *id == vault));
}

#[tokio::test]
async fn a_first_vault_with_no_key_loses_nothing_with_a_person() {
    let t = team().await;
    let risk = t.owner.sync.vault_removal_risk(t.id, t.other.account).await.unwrap();
    assert_eq!(risk, None);
}

// The owner's app shows the vault from the team's list before any pass read it.
#[tokio::test]
async fn a_vault_not_read_yet_may_lose_its_key_when_the_list_says_it_has_one() {
    let t = team().await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    vaults(&t.owner, t.id).await;
    let risk = || t.owner.sync.vault_removal_risk(vault, t.maker.account);
    assert_eq!(risk().await.unwrap(), None);

    compare(&t.maker, t.owner.account).await;
    t.maker.pass().await;
    vaults(&t.owner, t.id).await;
    assert_eq!(risk().await.unwrap(), Some(VaultRemovalRisk { confirmers: Vec::new() }));
}

// The maker's device still has them on the list, and no pass said that the key is due to change.
#[tokio::test]
async fn the_key_changes_right_after_someone_is_taken_out() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.maker, t.other.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    let put = || {
        t.maker
            .sync
            .put_vault_person(vault, t.other.account, Role::Editor, mina())
    };
    let version = || async { t.maker.keys.team_keys(vault).await.unwrap().version.unwrap().get() };
    put().await.unwrap();
    for device in [&t.maker, &t.maker, &t.other] {
        device.pass().await;
    }
    assert!(holds(&t.other, vault).await);
    let before = version().await;

    t.maker
        .sync
        .remove_vault_person(vault, t.other.account, false)
        .await
        .unwrap();

    assert_eq!(version().await, before + 1);
    put().await.unwrap();
    t.other.pass().await;
    assert!(!holds(&t.other, vault).await);
}

// Another Admin took someone out a moment before, so the server refuses this device's change of the key: it still wraps it
// to them. The next pass changes it without either.
#[tokio::test]
async fn two_people_taken_out_at_once_both_lose_the_key() {
    let t = team().await;
    t.server.check_recipients();
    let fourth = new_account();
    t.server.set_role(t.id, fourth, Some(Role::Member));
    let fourth = signed_in(&t.server, fourth, "dev_fourth").await;
    t.maker.pass().await;
    for one in [&t.owner, &t.other, &fourth] {
        compare(&t.maker, one.account).await;
    }
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    for one in [&t.other, &fourth] {
        let put = t.maker.sync.put_vault_person(vault, one.account, Role::Editor, mina());
        put.await.unwrap();
    }
    for device in [&t.maker, &t.maker, &t.other, &fourth] {
        device.pass().await;
    }
    assert!(holds(&t.other, vault).await && holds(&fourth, vault).await);
    let version = || async { t.maker.keys.team_keys(vault).await.unwrap().version.unwrap().get() };
    let before = version().await;

    t.server.set_role(vault, fourth.account, None);
    t.maker
        .sync
        .remove_vault_person(vault, t.other.account, false)
        .await
        .unwrap();
    assert_eq!(version().await, before);

    t.maker.pass().await;
    assert_eq!(version().await, before + 1);
    let keys = t.maker.keys.team_keys(vault).await.unwrap();
    for gone in [t.other.account, fourth.account] {
        assert!(!keys.members.iter().any(|member| member.account == gone));
        let to = format!(
            "{}/team/{}/account/{}/1",
            uuid_to_wire(vault.0),
            before + 1,
            gone.to_wire()
        );
        assert!(t.server.stored(ScopeOwner::Team(vault), "key.wrap", &to).is_none());
    }
}

// Nobody else has the key yet, and leaving says so too.
#[tokio::test]
async fn the_only_one_with_the_key_leaves_only_knowing_it() {
    let t = team_before_the_owner_has_keys().await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    let leave = |knowing| t.maker.sync.remove_vault_person(vault, t.maker.account, knowing);

    assert_eq!(leave(false).await.unwrap_err().code(), "sync.vault_key_at_risk");
    leave(true).await.unwrap();
}

// The answer to the first call is lost, and the same name asks for the same vault.
#[tokio::test]
async fn a_lost_answer_makes_no_second_vault() {
    let t = team().await;
    t.maker.wire.lose_next_vault_made();
    let make = |name: &str| t.maker.sync.make_vault(t.id, name.to_owned(), Some(mina()));

    assert!(make("Payments").await.is_err());
    let again = make("Payments").await.unwrap();
    let listed = vaults(&t.maker, t.id).await;
    assert_eq!(listed.iter().filter(|(_, name)| name == "Payments").count(), 1);
    assert!(listed.contains(&(again.id, "Payments".to_owned())));

    let another = make("Payments").await.unwrap();
    assert_ne!(another.id, again.id);
}

// What refuses the calls between says nothing of the first one, whose vault is there.
#[tokio::test]
async fn a_lost_answer_makes_no_second_vault_after_the_next_calls_are_refused() {
    let t = team().await;
    let make = || t.maker.sync.make_vault(t.id, "Payments".to_owned(), Some(mina()));
    let count = || async {
        let listed = vaults(&t.maker, t.id).await;
        listed.iter().filter(|(_, name)| name == "Payments").count()
    };
    t.maker.wire.lose_next_vault_made();
    assert!(make().await.is_err());
    for refused in [
        TransportError::RateLimited { retry_after_ms: None },
        TransportError::InteractiveSignInRequired,
    ] {
        t.maker.wire.refuse_next_vault(refused);
        assert!(make().await.is_err());
    }
    make().await.unwrap();
    assert_eq!(count().await, 1);

    // A team that takes no vault has none of this name waiting.
    t.maker.wire.lose_next_vault_made();
    assert!(make().await.is_err());
    t.maker.wire.refuse_next_vault(TransportError::NotFound);
    assert!(make().await.is_err());
    make().await.unwrap();
    assert_eq!(count().await, 3);
}

#[tokio::test]
async fn an_admin_renames_and_takes_people_out_and_the_owner_stays() {
    let t = team().await;
    compare(&t.maker, t.owner.account).await;
    compare(&t.maker, t.other.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    t.maker
        .sync
        .put_vault_person(vault, t.other.account, Role::Editor, mina())
        .await
        .unwrap();
    t.maker.pass().await;
    t.other.pass().await;

    let renamed = t.maker.sync.rename_vault(vault, "Billing".to_owned()).await.unwrap();
    assert_eq!(renamed.name, "Billing");
    let refused = t.other.sync.rename_vault(vault, "Mine".to_owned()).await.unwrap_err();
    assert_eq!(refused.code(), "sync.vault_role_required");
    let fixed = t.maker.sync.remove_vault_person(vault, t.owner.account, false).await;
    assert_eq!(fixed.unwrap_err().code(), "sync.vault_owner_fixed");

    t.other
        .sync
        .remove_vault_person(vault, t.other.account, false)
        .await
        .unwrap();
    t.other.pass().await;
    assert_eq!(t.other.keys.vault_key(vault).await.unwrap(), None);
    t.maker.pass().await;
    assert_eq!(
        t.maker
            .keys
            .team_keys(vault)
            .await
            .unwrap()
            .version
            .map(|version| version.get()),
        Some(2)
    );
}

// One that never got a key is its creator's to delete. After that only the Owner deletes it, once it is them.
#[tokio::test]
async fn a_vault_with_a_key_is_the_owner_s_to_delete_after_a_step_up() {
    let t = team().await;
    let unused = t
        .maker
        .sync
        .make_vault(t.id, "Mistake".to_owned(), Some(mina()))
        .await
        .unwrap();
    assert!(unused.unused);
    t.maker.sync.delete_vault(unused.id).await.unwrap();

    compare(&t.maker, t.owner.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.maker.pass().await;
    t.owner.pass().await;
    let refused = t.maker.sync.delete_vault(vault).await.unwrap_err();
    assert_eq!(refused.code(), "sync.vault_role_required");
    let refused = t.owner.sync.delete_vault(vault).await.unwrap_err();
    assert_eq!(refused.code(), "sync.step_up_required");
    t.server.set_step_up(&t.owner.row, true);
    t.owner.sync.delete_vault(vault).await.unwrap();
    assert_eq!(vaults(&t.owner, t.id).await.len(), 1);
}

// A renamed first vault shows its new name, and an offline start still knows which team a vault is in.
#[tokio::test]
async fn an_offline_start_knows_each_vaults_name_and_its_team() {
    let mut t = team_before_the_owner_has_keys().await;
    t.owner.genesis().await;
    t.owner.pass().await;
    let dir = tempfile::tempdir().unwrap();
    let account = new_account();
    t.server.set_role(t.id, account, Some(Role::Member));
    t.maker = joined(&t.server, account, "dev_library", dir.path()).await;
    t.maker.pass().await;
    compare(&t.maker, t.owner.account).await;
    let vault = t
        .maker
        .sync
        .make_vault(t.id, "Payments".to_owned(), Some(mina()))
        .await
        .unwrap()
        .id;
    t.owner.sync.rename_vault(t.id, "Everyone".to_owned()).await.unwrap();
    t.maker.pass().await;

    t.maker.wire.set_offline(true);
    let maker = t.maker.restarted().await;
    let mut scopes: Vec<_> = maker
        .sync
        .team_library()
        .await
        .unwrap()
        .into_iter()
        .map(|scope| (scope.vault_name, scope.team, scope.vault_of))
        .collect();
    scopes.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        scopes,
        [
            (Some("Everyone".to_owned()), t.id, None),
            (Some("Payments".to_owned()), vault, Some(t.id)),
        ]
    );
}
