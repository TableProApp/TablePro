// The team rules the vectors leave to the flows, each refusal with its exact code: holder chains, alerts, held objects,
// forks, restarts, joining, stops, reading keys, and the checks the service makes before it seals, confirms, rotates
// or decides on a roster: the 5,000-holder limit, envelope versions, `rotation_due`, member standing and recipients.

use std::collections::BTreeSet;

use tablepro_keys::KeysError;
use tablepro_keys::body::{KeyBody, KeyObject, VersionBody};
use tablepro_keys::encoding::KeyPurpose;
use tablepro_keys::keys::{Ed25519Seed, ScopeKey};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};
use uuid::Uuid;

use super::{Account, TestFacts, TestKeyring, book, insert_all, origin, row, team, v, version, wrap};
use crate::api::ids::DeviceRowId;
use crate::api::key_flows::{MemberKeyStatus, Roster};
use crate::api::scopes::{Role, StopReport, TeamMember};
use crate::api::state::{Holder, KeyVersionRow, KeyVersionState, StoppedCause};
use crate::api::transport::RejectedCode;
use crate::keys::team::book::{Progress, TeamEvent};
use crate::keys::team::envelopes::{check_not_due, check_open_kv, check_role_seals};
use crate::keys::team::facts::Certificate;
use crate::keys::team::{roster, secrets};

fn refusal(progress: &Progress, objects: &[KeyObject], kind: &str) -> Option<&'static str> {
    let id = objects
        .iter()
        .find(|object| object.id.kind().name() == kind)?
        .id
        .to_wire();
    progress
        .refused
        .iter()
        .find(|refused| refused.record_id == id)
        .map(|refused| refused.error.code())
}

pub(super) fn key() -> ScopeKey {
    ScopeKey::generate().unwrap()
}

pub(super) fn members(entries: &[(&Account, Role)]) -> Roster {
    let members = entries
        .iter()
        .map(|(account, role)| TeamMember {
            account: account.id,
            role: *role,
        })
        .collect();
    crate::keys::test_roster(
        super::team(),
        members,
        None,
        false,
        true,
        crate::api::ids::EpochId(uuid::Uuid::nil()),
    )
}

struct Team {
    a: Account,
    m: Account,
    me: Account,
    facts: TestFacts,
}

// A holds version 5 with this device's account; both at `av` 1, M at `av` 1 too.
fn five() -> Team {
    let (a, m, me) = (
        Account::generated(1, 1),
        Account::generated(2, 1),
        Account::generated(3, 1),
    );
    let mut facts = TestFacts::default();
    facts.know(&a, 1);
    facts.know(&m, 1);
    facts.know(&me, 1);
    Team { a, m, me, facts }
}

#[tokio::test]
async fn a_holder_that_replaced_its_ik_with_an_endorsement_is_the_same_holder() {
    let mut t = five();
    t.a.change_ik(2, true);
    t.facts.know(&t.a, 2);
    let mut team = book(
        &t.me,
        Some(row(5, &[t.a.holder(1), t.me.holder(1)], KeyVersionState::Ok)),
    );
    let (five, six) = (key(), key());
    insert_all(
        &mut team,
        &version(6, Start::Next, &six, Some(&five), (&t.a, 2), &[(&t.me, 1)]),
    );

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(progress.events, [TeamEvent::Advanced { version: v(6) }]);
}

#[tokio::test]
async fn a_holder_after_an_unendorsed_ik_change_is_another_account_holder_and_stops_the_device() {
    let mut t = five();
    t.a.change_ik(2, false);
    t.facts.know(&t.a, 2);
    let mut team = book(
        &t.me,
        Some(row(5, &[t.a.holder(1), t.me.holder(1)], KeyVersionState::Ok)),
    );
    let objects = version(6, Start::Next, &key(), Some(&key()), (&t.a, 2), &[(&t.me, 1)]);
    insert_all(&mut team, &objects);

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(refusal(&progress, &objects, "key.version"), Some("keys.not_holder"));
    assert_eq!(team.row().unwrap().state, KeyVersionState::Stopped);
}

#[tokio::test]
async fn a_replace_the_team_shows_with_an_av_missing_before_it_matches_no_holder() {
    let mut t = five();
    t.a.keys
        .insert(2, tablepro_keys::keys::AccountKeys::generate().unwrap());
    t.a.sign_rotation(2);
    t.a.change_ik(3, true);
    t.facts.know(&t.a, 3);
    t.facts.certificates.remove(&(t.a.id, v(2)));
    let mut team = book(
        &t.me,
        Some(row(5, &[t.a.holder(1), t.me.holder(1)], KeyVersionState::Ok)),
    );
    let objects = version(6, Start::Next, &key(), Some(&key()), (&t.a, 3), &[]);
    insert_all(&mut team, &objects);

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(refusal(&progress, &objects, "key.version"), Some("keys.not_holder"));
}

#[tokio::test]
async fn a_signer_under_an_open_alert_is_held_with_no_effect_until_the_person_re_confirms() {
    let mut t = five();
    t.facts.alert(&t.a, 1);
    let mut team = book(
        &t.me,
        Some(row(5, &[t.a.holder(1), t.me.holder(1)], KeyVersionState::Ok)),
    );
    let objects = version(6, Start::Next, &key(), Some(&key()), (&t.a, 1), &[(&t.me, 1)]);
    insert_all(&mut team, &objects);

    let waiting = team.advance(&mut t.facts).await.unwrap();

    assert!(waiting.refused.is_empty());
    assert!(waiting.held.contains(&objects[0].id.to_wire()));
    assert_eq!(
        (team.row().unwrap().version, team.row().unwrap().state),
        (v(5), KeyVersionState::Ok)
    );

    t.facts.know(&t.a, 1);
    let confirmed = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(confirmed.events, [TeamEvent::Advanced { version: v(6) }]);
}

#[tokio::test]
async fn a_version_whose_signer_certificate_has_not_arrived_is_held_not_refused() {
    let mut t = five();
    t.facts.certificates.remove(&(t.a.id, v(1)));
    let mut team = book(&t.me, Some(row(5, &[t.a.holder(1)], KeyVersionState::Ok)));
    let objects = version(6, Start::Next, &key(), Some(&key()), (&t.a, 1), &[]);
    insert_all(&mut team, &objects);

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert!(progress.refused.is_empty());
    assert!(progress.held.contains(&objects[0].id.to_wire()));
    assert_eq!(team.row().unwrap().state, KeyVersionState::Ok);
}

#[tokio::test]
async fn a_version_record_signed_by_another_key_than_its_signer_names_is_keys_signature() {
    let mut t = five();
    let mut team = book(&t.me, Some(row(5, &[t.a.holder(1)], KeyVersionState::Ok)));
    let forged = VersionRecord::sign(
        &origin(),
        KeyRef {
            owner: team_id().0,
            purpose: KeyPurpose::Team,
            version: v(6),
        },
        Start::Next,
        &key(),
        t.a.id,
        v(1),
        &Ed25519Seed::generate().unwrap(),
    )
    .unwrap();
    let object = KeyObject {
        id: KeyRecordId::Version(forged.key),
        body: KeyBody::Version(VersionBody::of(&forged)),
    };
    team.insert(&object, true).unwrap();

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(progress.refused[0].error, KeysError::Signature);
    assert_eq!(team.row().unwrap().state, KeyVersionState::Stopped);
}

fn team_id() -> tablepro_keys::encoding::TeamId {
    team()
}

#[tokio::test]
async fn another_record_at_the_version_held_is_an_alarm_and_the_device_moves_no_further_on_it() {
    let mut t = five();
    let objects = version(5, Start::Next, &key(), Some(&key()), (&t.a, 1), &[]);
    let mut held = row(5, &[t.a.holder(1)], KeyVersionState::Ok);
    held.record = [7; 32];
    let mut team = book(&t.me, Some(held));
    insert_all(&mut team, &objects);

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(refusal(&progress, &objects, "key.version"), Some("keys.conflict"));
    assert!(progress.events.is_empty());
    assert_eq!(team.row().unwrap().state, KeyVersionState::Ok);
    assert_eq!(team.check_anchor().unwrap_err().code(), "keys.conflict");

    let later = version(6, Start::Next, &key(), Some(&key()), (&t.a, 1), &[(&t.me, 1)]);
    insert_all(&mut team, &later);
    assert!(team.advance(&mut t.facts).await.unwrap().events.is_empty());
    assert_eq!(team.row().unwrap().version, v(5));
}

#[tokio::test]
async fn a_wrap_by_a_non_holder_adds_no_holder_and_one_under_an_older_av_is_stale() {
    let mut t = five();
    t.a.keys
        .insert(2, tablepro_keys::keys::AccountKeys::generate().unwrap());
    t.a.sign_rotation(2);
    t.facts.know(&t.a, 2);
    let outsider = Account::generated(9, 1);
    t.facts.know(&outsider, 1);
    let five_key = key();
    let mut team = book(
        &t.me,
        Some(row(5, &[t.a.holder(2), t.me.holder(1)], KeyVersionState::Ok)),
    );
    let by_outsider = wrap(5, &five_key, (&outsider, 1), (&t.m, 1));
    let other = Account::generated(10, 1);
    t.facts.know(&other, 1);
    let by_old_key = wrap(5, &five_key, (&t.a, 1), (&other, 1));

    team.insert(&by_outsider, true).unwrap();
    let progress = team.advance(&mut t.facts).await.unwrap();
    assert_eq!(progress.refused[0].error.code(), "keys.not_holder");

    team.insert(&by_old_key, true).unwrap();
    let progress = team.advance(&mut t.facts).await.unwrap();
    assert!(
        progress
            .refused
            .iter()
            .any(|refused| refused.error.code() == "keys.stale")
    );
    let holders = &team.row().unwrap().holders;
    assert!(
        !holders
            .iter()
            .any(|holder| holder.account == t.m.id || holder.account == other.id)
    );
}

#[tokio::test]
async fn a_confirmation_by_a_member_the_rotation_made_a_holder_counts_whatever_order_they_came_in() {
    let mut t = five();
    let mut team = book(
        &t.me,
        Some(row(5, &[t.a.holder(1), t.me.holder(1)], KeyVersionState::Ok)),
    );
    let (five_key, six) = (key(), key());
    let rotation = version(
        6,
        Start::Next,
        &six,
        Some(&five_key),
        (&t.a, 1),
        &[(&t.a, 1), (&t.m, 1)],
    );
    let newcomer = Account::generated(4, 1);
    t.facts.know(&newcomer, 1);
    let confirmation = wrap(6, &six, (&t.m, 1), (&newcomer, 1));
    team.insert(&confirmation, true).unwrap();
    insert_all(&mut team, &rotation);

    team.advance(&mut t.facts).await.unwrap();

    let holders = &team.row().unwrap().holders;
    assert!(holders.contains(&t.m.holder(1)) && holders.contains(&newcomer.holder(1)));
    assert!(!holders.contains(&t.me.holder(1)));
}

// The row stays as it is until the person accepts the signer's changed key, so only the next version says what waits.
#[tokio::test]
async fn a_next_version_behind_its_signers_open_key_change_says_how_it_starts() {
    let mut t = five();
    let mut owner = Account::generated(5, 1);
    t.facts.know(&owner, 1);
    owner.change_ik(2, false);
    t.facts.alert(&owner, 2);
    let forger = Account::generated(5, 2);
    let stranger = Account::generated(11, 1);
    let (over, next) = (Start::Over, Start::Next);
    let cases = [
        ("a restart", 6, over, (&owner, 2), Some(over)),
        ("a restart under the owner's old key", 6, over, (&owner, 1), Some(over)),
        ("an ordinary version", 6, next, (&owner, 2), Some(next)),
        ("one of a signer nobody confirmed", 6, next, (&owner, 2), None),
        ("two versions ahead", 7, over, (&owner, 2), None),
        ("one the owner did not sign", 6, over, (&forger, 2), None),
        ("another owner's restart", 6, over, (&t.a, 1), None),
        ("another owner's ordinary version", 6, next, (&t.a, 1), None),
        (
            "one whose signer's certificate has not come",
            6,
            over,
            (&stranger, 1),
            None,
        ),
        ("this account's own restart", 6, over, (&t.me, 1), None),
    ];
    let owner_id = owner.id;
    for (case, number, start, by, expected) in cases {
        let expected = expected.map(|start| (owner_id, start));
        let below = key();
        let below = (start == Start::Next).then_some(&below);
        let mut team = book(&t.me, Some(row(5, &[t.a.holder(1)], KeyVersionState::Ok)));
        insert_all(&mut team, &version(number, start, &key(), below, by, &[(&t.me, 1)]));
        if case != "one of a signer nobody confirmed" {
            insert_all(&mut team, &[wrap(5, &key(), (&t.a, 1), (&owner, 2))]);
        }

        let told = team.held_behind_key_change(&mut t.facts).await.unwrap();
        let progress = team.advance(&mut t.facts).await.unwrap();

        assert_eq!(told, expected, "{case}");
        if expected.is_some() {
            assert!(progress.events.is_empty() && progress.refused.is_empty(), "{case}");
            let held = team.row().unwrap();
            assert_eq!((held.version, held.state), (v(5), KeyVersionState::Ok), "{case}");
        }
    }
}

// A holder never takes a restart (0056, Teams), so accepting the key would only stop them.
#[tokio::test]
async fn a_restart_behind_a_key_change_asks_a_holder_nothing() {
    let mut t = five();
    t.a.change_ik(2, false);
    t.facts.alert(&t.a, 2);
    let held = [t.a.holder(1), t.me.holder(1)];
    let mut team = book(&t.me, Some(row(5, &held, KeyVersionState::Ok)));
    insert_all(
        &mut team,
        &version(6, Start::Over, &key(), None, (&t.a, 2), &[(&t.me, 1)]),
    );

    assert_eq!(team.held_behind_key_change(&mut t.facts).await.unwrap(), None);
}

// A, M and P reset theirs. M and P each confirmed the signer, so either is enough, and A has nothing to do with it.
#[tokio::test]
async fn of_several_open_alerts_the_one_that_is_enough_alone_is_named() {
    let mut t = five();
    let (mut p, newcomer) = (Account::generated(4, 1), Account::generated(5, 1));
    t.facts.know(&p, 1);
    t.facts.know(&newcomer, 1);
    let holders = [t.a.holder(1), t.m.holder(1), p.holder(1), t.me.holder(1)];
    let (five_key, other) = (key(), Account::generated(6, 1));
    t.facts.know(&other, 1);
    for account in [&mut t.a, &mut t.m, &mut p] {
        account.change_ik(2, false);
        t.facts.alert(account, 2);
    }
    let mut team = book(&t.me, Some(row(5, &holders, KeyVersionState::Ok)));
    for again in [&t.a, &t.m, &p] {
        insert_all(&mut team, &[wrap(5, &five_key, (&t.me, 1), (again, 2))]);
    }
    for (by, to) in [(&t.a, &other), (&t.m, &newcomer), (&p, &newcomer)] {
        insert_all(&mut team, &[wrap(5, &five_key, (by, 2), (to, 1))]);
    }
    let next = version(6, Start::Next, &key(), Some(&five_key), (&newcomer, 1), &[(&t.me, 1)]);
    insert_all(&mut team, &next);

    assert_eq!(
        team.held_behind_key_change(&mut t.facts).await.unwrap(),
        Some((t.m.id, Start::Next))
    );
}

// A reset their key and was confirmed again, confirmed a newcomer, and the newcomer signed the next version.
#[tokio::test]
async fn a_next_version_behind_whoever_confirmed_its_signer_names_them() {
    let mut t = five();
    let newcomer = Account::generated(4, 1);
    t.facts.know(&newcomer, 1);
    t.a.change_ik(2, false);
    t.facts.alert(&t.a, 2);
    let (five_key, six) = (key(), key());
    let again = wrap(5, &five_key, (&t.m, 1), (&t.a, 2));
    let confirmed = wrap(5, &five_key, (&t.a, 2), (&newcomer, 1));
    let next = version(6, Start::Next, &six, Some(&five_key), (&newcomer, 1), &[(&t.me, 1)]);
    let held = row(5, &[t.a.holder(1), t.m.holder(1), t.me.holder(1)], KeyVersionState::Ok);
    let mut team = book(&t.me, Some(held.clone()));
    insert_all(&mut team, &[again, confirmed]);
    insert_all(&mut team, &next);
    team.advance(&mut t.facts).await.unwrap();

    assert_eq!(team.row().unwrap().version, v(5));
    assert_eq!(
        team.held_behind_key_change(&mut t.facts).await.unwrap(),
        Some((t.a.id, Start::Next))
    );

    let mut unconfirmed = book(&t.me, Some(held));
    insert_all(&mut unconfirmed, &next);
    assert_eq!(
        unconfirmed.held_behind_key_change(&mut t.facts).await.unwrap(),
        None,
        "no alert is what keeps out a signer nobody confirmed"
    );
}

// 0064: a device that held a version holds another account's restart until the person compares words, rather than
// taking it on first use.
#[tokio::test]
async fn a_restart_is_held_by_a_member_that_held_a_version_and_signed_under_an_older_av_is_stale() {
    let mut t = five();
    let owner = Account::generated(5, 2);
    t.facts.know(&owner, 2);
    let objects = version(6, Start::Over, &key(), None, (&owner, 2), &[(&owner, 2), (&t.me, 1)]);
    let mut held = book(&t.me, Some(row(5, &[t.a.holder(1)], KeyVersionState::Ok)));
    insert_all(&mut held, &objects);

    let progress = held.advance(&mut t.facts).await.unwrap();

    assert_eq!(
        progress.events,
        [TeamEvent::RestartHeld {
            version: v(6),
            signer: owner.id
        }]
    );
    let after = held.row().unwrap();
    assert_eq!(
        (after.version, after.state, after.stopped_cause),
        (v(5), KeyVersionState::Stopped, Some(StoppedCause::RestartHeld))
    );
    assert!(progress.refused.is_empty());
    assert!(progress.held.contains(&objects[0].id.to_wire()));
    let again = held.advance(&mut t.facts).await.unwrap();
    assert!(again.events.is_empty());

    let stale = version(6, Start::Over, &key(), None, (&owner, 1), &[(&t.me, 1)]);
    let mut refused = book(&t.me, Some(row(5, &[t.a.holder(1)], KeyVersionState::Ok)));
    insert_all(&mut refused, &stale);
    let progress = refused.advance(&mut t.facts).await.unwrap();
    assert_eq!(refusal(&progress, &stale, "key.version"), Some("keys.stale"));
}

#[tokio::test]
async fn a_version_two_above_waits_for_the_one_between_and_stops_nothing() {
    let mut t = five();
    let mut team = book(&t.me, Some(row(5, &[t.a.holder(1)], KeyVersionState::Ok)));
    let objects = version(7, Start::Next, &key(), Some(&key()), (&t.a, 1), &[]);
    insert_all(&mut team, &objects);

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert!(progress.refused.is_empty());
    assert!(progress.held.contains(&objects[0].id.to_wire()));
    assert_eq!(team.row().unwrap().state, KeyVersionState::Ok);
}

#[tokio::test]
async fn objects_of_another_team_or_purpose_are_keys_encoding() {
    let t = five();
    let mut team = book(&t.me, None);
    let personal = VersionRecord::sign(
        &origin(),
        KeyRef {
            owner: t.me.id.0,
            purpose: KeyPurpose::Personal,
            version: v(1),
        },
        Start::Over,
        &key(),
        t.me.id,
        v(1),
        &t.me.keys[&1].ask,
    )
    .unwrap();
    let personal = KeyObject {
        id: KeyRecordId::Version(personal.key),
        body: KeyBody::Version(VersionBody::of(&personal)),
    };
    let mut other = wrap(1, &key(), (&t.a, 1), (&t.me, 1));
    if let KeyRecordId::Wrap(target) = &mut other.id {
        target.owner = Uuid::from_u128(77);
    }

    assert_eq!(team.insert(&personal, true).unwrap_err().code(), "keys.encoding");
    assert_eq!(team.insert(&other, true).unwrap_err().code(), "keys.encoding");
}

// 0108: a device with no version of the team takes the newest one wrapped to its account, and reads the older keys
// down the rings.
#[tokio::test]
async fn a_new_member_joins_at_the_newest_version_wrapped_to_it_and_reads_the_one_below_down_the_ring() {
    let mut t = five();
    let (three, four) = (key(), key());
    let mut team = book(&t.me, None);
    insert_all(
        &mut team,
        &version(3, Start::Next, &three, Some(&key()), (&t.a, 1), &[(&t.a, 1)]),
    );
    team.insert(&wrap(3, &three, (&t.a, 1), (&t.me, 1)), true).unwrap();
    insert_all(
        &mut team,
        &version(4, Start::Next, &four, Some(&three), (&t.a, 1), &[(&t.a, 1), (&t.me, 1)]),
    );

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(progress.events, [TeamEvent::Joined { version: v(4) }]);
    assert!(team.row().unwrap().holders.contains(&t.me.holder(1)));
    let keyring = TestKeyring { account: t.me.clone() };
    let read = secrets::team_key(&keyring, super::team(), &team, &mut t.facts, v(3), v(4))
        .await
        .unwrap();
    assert_eq!(read.expose(), three.expose());
}

// 0108: version 4 was signed under A's `av` 1 before A moved to `av` 2 and signed version 5. A device with no version of
// the team joins at 5 and never judges 4 by the `av` A holds now.
#[tokio::test]
async fn a_device_new_to_the_team_joins_past_versions_signed_under_an_av_their_signer_has_left() {
    let (mut a, me) = (Account::generated(1, 1), Account::generated(3, 1));
    a.keys.insert(2, tablepro_keys::keys::AccountKeys::generate().unwrap());
    a.sign_rotation(2);
    let mut facts = TestFacts::default();
    facts.know(&a, 2);
    facts.know(&me, 1);
    let (three, four, five_key) = (key(), key(), key());
    let mut team = book(&me, None);
    insert_all(
        &mut team,
        &version(3, Start::Next, &three, Some(&key()), (&a, 1), &[(&a, 1), (&me, 1)]),
    );
    insert_all(
        &mut team,
        &version(4, Start::Next, &four, Some(&three), (&a, 1), &[(&a, 1), (&me, 1)]),
    );
    insert_all(
        &mut team,
        &version(5, Start::Next, &five_key, Some(&four), (&a, 2), &[(&a, 2), (&me, 1)]),
    );

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(progress.events, [TeamEvent::Joined { version: v(5) }]);
    assert!(progress.refused.is_empty(), "{:?}", progress.refused);
    let keyring = TestKeyring { account: me.clone() };
    let read = secrets::team_key(&keyring, super::team(), &team, &mut facts, v(3), v(5))
        .await
        .unwrap();
    assert_eq!(read.expose(), three.expose());
}

// 0108: a version an old account key signed above the newest one its account signed since is never the join point.
// The device joins below it, and Advancing stops it there.
#[tokio::test]
async fn a_device_new_to_the_team_never_joins_a_version_signed_under_an_av_its_signer_left_before_the_one_below() {
    let (mut a, me) = (Account::generated(1, 1), Account::generated(3, 1));
    a.keys.insert(2, tablepro_keys::keys::AccountKeys::generate().unwrap());
    a.sign_rotation(2);
    let mut facts = TestFacts::default();
    facts.know(&a, 2);
    facts.know(&me, 1);
    let (five_key, forged) = (key(), key());
    let mut team = book(&me, None);
    insert_all(
        &mut team,
        &version(5, Start::Next, &five_key, Some(&key()), (&a, 2), &[(&a, 2), (&me, 1)]),
    );
    let six = version(6, Start::Next, &forged, Some(&five_key), (&a, 1), &[(&a, 1), (&me, 1)]);
    insert_all(&mut team, &six);

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(
        progress.events,
        [TeamEvent::Joined { version: v(5) }, TeamEvent::Stopped { at: v(5) }]
    );
    assert_eq!(refusal(&progress, &six, "key.version"), Some("keys.stale"));
}

// 0108: the chain above the first-use version ends at one no holder signed, so a version an account the server made up
// appends above the history is never where a device new to the team joins.
#[tokio::test]
async fn a_device_new_to_the_team_never_joins_above_a_version_no_holder_signed() {
    let mut t = five();
    let (five_key, six) = (key(), key());
    let mut team = book(&t.me, None);
    insert_all(
        &mut team,
        &version(
            5,
            Start::Next,
            &five_key,
            Some(&key()),
            (&t.a, 1),
            &[(&t.a, 1), (&t.me, 1)],
        ),
    );
    let appended = version(
        6,
        Start::Next,
        &six,
        Some(&five_key),
        (&t.m, 1),
        &[(&t.m, 1), (&t.me, 1)],
    );
    insert_all(&mut team, &appended);

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(
        progress.events,
        [TeamEvent::Joined { version: v(5) }, TeamEvent::Stopped { at: v(5) }]
    );
    assert_eq!(refusal(&progress, &appended, "key.version"), Some("keys.not_holder"));
}

// 0108: after A removed a device, O's rotation to version 6 wrapped it to A's `av` 2. A wrap of version 6 the stolen
// device signs under A's `av` 1 to M then makes M no holder, so M's version 7 is never where a new device joins.
#[tokio::test]
async fn a_wrap_a_removed_device_signs_after_a_rotation_named_its_accounts_later_av_adds_no_holder() {
    let (o, a, m, me) = (
        Account::generated(1, 1),
        Account::generated(2, 2),
        Account::generated(4, 1),
        Account::generated(3, 1),
    );
    let mut facts = TestFacts::default();
    for (account, av) in [(&o, 1), (&a, 2), (&m, 1), (&me, 1)] {
        facts.know(account, av);
    }
    let (five_key, six, seven) = (key(), key(), key());
    let mut team = book(&me, None);
    insert_all(
        &mut team,
        &version(
            5,
            Start::Next,
            &five_key,
            Some(&key()),
            (&o, 1),
            &[(&o, 1), (&a, 1), (&me, 1)],
        ),
    );
    insert_all(
        &mut team,
        &version(
            6,
            Start::Next,
            &six,
            Some(&five_key),
            (&o, 1),
            &[(&o, 1), (&a, 2), (&me, 1)],
        ),
    );
    team.insert(&wrap(6, &six, (&a, 1), (&m, 1)), true).unwrap();
    let injected = version(7, Start::Next, &seven, Some(&six), (&m, 1), &[(&m, 1), (&me, 1)]);
    insert_all(&mut team, &injected);

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(
        progress.events,
        [TeamEvent::Joined { version: v(6) }, TeamEvent::Stopped { at: v(6) }]
    );
    assert_eq!(refusal(&progress, &injected, "key.version"), Some("keys.not_holder"));
}

// 0100: this device joined version 1 with none of its keys, which its account wrapped to A under `av` 1 before it moved
// to `av` 3. A's version 2 lets it back in. One that no holder signed, one still short of its wrap, and a restart do not.
#[tokio::test]
async fn a_device_that_opens_nothing_of_its_version_goes_up_only_the_chain_a_new_one_would() {
    let (a, m, mut me) = (
        Account::generated(1, 1),
        Account::generated(2, 1),
        Account::generated(3, 1),
    );
    for av in [2, 3] {
        me.keys
            .insert(av, tablepro_keys::keys::AccountKeys::generate().unwrap());
        me.sign_rotation(av);
    }
    let mut facts = TestFacts::default();
    facts.know(&a, 1);
    facts.know(&m, 1);
    facts.know(&me, 3);
    let mut device = me.clone();
    device.keys.remove(&1);
    let keyring = TestKeyring { account: device };
    let (one, two) = (key(), key());
    let first = version(1, Start::Over, &one, None, (&me, 1), &[(&me, 1), (&a, 1)]);
    let next = |signer, start| {
        let below = (start == Start::Next).then_some(&one);
        version(2, start, &two, below, (signer, 1), &[(signer, 1), (&me, 3)])
    };
    let no_wrap = version(2, Start::Next, &two, Some(&one), (&a, 1), &[(&a, 1)]);
    let mut over_later = no_wrap.clone();
    over_later.extend(version(3, Start::Over, &key(), None, (&a, 1), &[(&a, 1), (&me, 3)]));
    for (above, holders) in [
        (next(&a, Start::Next), true, false),
        (next(&m, Start::Next), false, false),
        (no_wrap, false, false),
        (over_later, false, true),
        (next(&a, Start::Over), false, true),
        (Vec::new(), false, true),
    ]
    .into_iter()
    // An approval imports the version with no holders.
    .flat_map(|case| [(case.clone(), vec![me.holder(1)]), (case, Vec::new())])
    {
        let (above, takes, leaves) = above;
        let mut held = row(1, &holders, KeyVersionState::Ok);
        held.record = first
            .iter()
            .find_map(KeyObject::version_record)
            .unwrap()
            .digest(&origin())
            .unwrap();
        let mut team = book(&me, Some(held));
        insert_all(&mut team, &first);
        insert_all(&mut team, &above);
        assert!(secrets::out_of_reach(&keyring, &team, &mut facts).await.unwrap());

        let progress = team.rejoin(&mut facts).await.unwrap();

        assert_eq!(progress.is_none(), leaves, "{above:?}");
        let row = team.row().unwrap();
        assert_eq!(
            (row.version, row.state),
            (v(if takes { 2 } else { 1 }), KeyVersionState::Ok)
        );
        assert_eq!(
            secrets::out_of_reach(&keyring, &team, &mut facts).await.unwrap(),
            !takes
        );
        assert!(progress.is_none_or(|progress| progress.refused.is_empty()));
    }
}

// 0100: the version it goes up to is wrapped to the keys it left too, and the one above starts over.
#[tokio::test]
async fn a_device_that_opens_nothing_of_the_next_version_either_leaves_a_restart_above_it_to_advancing() {
    let (a, mut me) = (Account::generated(1, 1), Account::generated(3, 1));
    for av in [2, 3] {
        me.keys
            .insert(av, tablepro_keys::keys::AccountKeys::generate().unwrap());
        me.sign_rotation(av);
    }
    let mut facts = TestFacts::default();
    facts.know(&a, 1);
    facts.know(&me, 3);
    let mut device = me.clone();
    device.keys.remove(&1);
    let keyring = TestKeyring { account: device };
    let (one, two) = (key(), key());
    let first = version(1, Start::Over, &one, None, (&me, 1), &[(&me, 1), (&a, 1)]);
    let mut held = row(1, &[me.holder(1), a.holder(1)], KeyVersionState::Ok);
    held.record = first
        .iter()
        .find_map(KeyObject::version_record)
        .unwrap()
        .digest(&origin())
        .unwrap();
    let mut team = book(&me, Some(held));
    insert_all(&mut team, &first);
    insert_all(
        &mut team,
        &version(2, Start::Next, &two, Some(&one), (&a, 1), &[(&a, 1), (&me, 1)]),
    );
    insert_all(
        &mut team,
        &version(3, Start::Over, &key(), None, (&a, 1), &[(&a, 1), (&me, 3)]),
    );

    assert!(team.rejoin(&mut facts).await.unwrap().is_some());

    assert_eq!(team.row().unwrap().version, v(2));
    assert!(secrets::out_of_reach(&keyring, &team, &mut facts).await.unwrap());
    assert!(team.rejoin(&mut facts).await.unwrap().is_none());
}

// 0108, 0064: the chain ends at another account's restart, so a device whose account held the version below never
// joins at or above the restart, and refuses it as a device that held that version does.
#[tokio::test]
async fn a_device_new_to_the_team_never_joins_past_another_accounts_restart_of_a_version_its_account_held() {
    let mut t = five();
    let (five_key, six, seven) = (key(), key(), key());
    let mut team = book(&t.me, None);
    insert_all(
        &mut team,
        &version(
            5,
            Start::Next,
            &five_key,
            Some(&key()),
            (&t.a, 1),
            &[(&t.a, 1), (&t.me, 1)],
        ),
    );
    let restart = version(6, Start::Over, &six, None, (&t.m, 1), &[(&t.m, 1), (&t.me, 1)]);
    insert_all(&mut team, &restart);
    insert_all(
        &mut team,
        &version(7, Start::Next, &seven, Some(&six), (&t.m, 1), &[(&t.m, 1), (&t.me, 1)]),
    );

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(progress.events.first(), Some(&TeamEvent::Joined { version: v(5) }));
    assert_eq!(refusal(&progress, &restart, "key.version"), Some("keys.not_holder"));
    assert_eq!(team.row().unwrap().version, v(5));
}

// 0108: a pull that stops a device and also brings a counted holder's re-confirmation clears the stop in that call.
#[tokio::test]
async fn a_catch_up_stop_takes_a_re_confirmation_the_same_call_holds() {
    let mut t = five();
    let held = [t.a.holder(1), t.me.holder(1)];
    let mut team = book(&t.me, Some(row(5, &held, KeyVersionState::Ok)));
    let (six, seven) = (key(), key());
    let six_objects = version(6, Start::Next, &six, Some(&key()), (&t.m, 1), &[(&t.me, 1)]);
    insert_all(&mut team, &six_objects);
    insert_all(
        &mut team,
        &version(7, Start::Next, &seven, Some(&six), (&t.a, 1), &[(&t.a, 1), (&t.me, 1)]),
    );

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(refusal(&progress, &six_objects, "key.version"), Some("keys.not_holder"));
    assert_eq!(
        progress.events,
        [TeamEvent::Stopped { at: v(5) }, TeamEvent::Cleared { version: v(7) }]
    );
    assert_eq!(progress.cleared.len(), 1);
    assert_eq!(team.row().unwrap().state, KeyVersionState::Ok);
}

#[tokio::test]
async fn a_stopped_device_counts_no_new_wrap_and_needs_its_own_wrap_from_a_counted_holder_to_clear() {
    let mut t = five();
    let held = [t.a.holder(1), t.me.holder(1)];
    let mut team = book(&t.me, Some(row(5, &held, KeyVersionState::Stopped)));
    let (five_key, six) = (key(), key());
    team.insert(&wrap(5, &five_key, (&t.a, 1), (&t.m, 1)), true).unwrap();
    insert_all(
        &mut team,
        &version(6, Start::Next, &six, Some(&five_key), (&t.a, 1), &[(&t.a, 1)]),
    );

    let without_own = team.advance(&mut t.facts).await.unwrap();

    assert!(without_own.events.is_empty());
    assert_eq!(team.row().unwrap().holders, row(5, &held, KeyVersionState::Ok).holders);

    team.insert(&wrap(6, &six, (&t.m, 1), (&t.me, 1)), true).unwrap();
    let by_uncounted = team.advance(&mut t.facts).await.unwrap();
    assert!(
        by_uncounted
            .refused
            .iter()
            .any(|refused| refused.error.code() == "keys.not_holder")
    );
    assert_eq!(team.row().unwrap().state, KeyVersionState::Stopped);

    // A wrap id is one per recipient, so the counted holder's wrap comes in a team that never saw M's.
    let mut team = book(&t.me, Some(row(5, &held, KeyVersionState::Stopped)));
    insert_all(
        &mut team,
        &version(6, Start::Next, &six, Some(&five_key), (&t.a, 1), &[(&t.a, 1)]),
    );
    team.insert(&wrap(6, &six, (&t.a, 1), (&t.me, 1)), true).unwrap();
    let cleared = team.advance(&mut t.facts).await.unwrap();
    assert_eq!(cleared.events, [TeamEvent::Cleared { version: v(6) }]);
    assert_eq!(team.row().unwrap().stopped_cause, None);
}

#[tokio::test]
async fn a_restart_by_a_counted_holder_never_clears_the_stop_of_a_device_whose_account_held_the_version() {
    let mut t = five();
    let held = [t.a.holder(1), t.me.holder(1)];
    let mut team = book(&t.me, Some(row(5, &held, KeyVersionState::Stopped)));
    let objects = version(6, Start::Over, &key(), None, (&t.a, 1), &[(&t.a, 1), (&t.me, 1)]);
    insert_all(&mut team, &objects);

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(refusal(&progress, &objects, "key.version"), Some("keys.not_holder"));
    assert_eq!(team.row().unwrap().state, KeyVersionState::Stopped);
}

#[tokio::test]
async fn a_wrap_whose_wrapper_waits_on_a_missing_certificate_is_held_not_refused() {
    let mut t = five();
    let newcomer = Account::generated(12, 1);
    let late = Account::generated(13, 1);
    t.facts.know(&newcomer, 1);
    t.facts.know(&late, 1);
    t.facts.certificates.remove(&(late.id, v(1)));
    let five_key = key();
    let mut team = book(
        &t.me,
        Some(row(5, &[t.a.holder(1), t.me.holder(1)], KeyVersionState::Ok)),
    );
    let to_late = wrap(5, &five_key, (&t.a, 1), (&late, 1));
    let by_late = wrap(5, &five_key, (&late, 1), (&newcomer, 1));
    team.insert(&by_late, true).unwrap();
    team.insert(&to_late, true).unwrap();

    let waiting = team.advance(&mut t.facts).await.unwrap();

    assert!(waiting.refused.is_empty(), "{:?}", waiting.refused);
    assert!(waiting.held.contains(&to_late.id.to_wire()) && waiting.held.contains(&by_late.id.to_wire()));

    t.facts.know(&late, 1);
    let arrived = team.advance(&mut t.facts).await.unwrap();

    assert!(arrived.refused.is_empty());
    let holders = &team.row().unwrap().holders;
    assert!(holders.contains(&late.holder(1)) && holders.contains(&newcomer.holder(1)));
}

#[tokio::test]
async fn a_restore_stop_is_left_to_the_restore_flow_and_a_catch_up_failure_met_meanwhile_makes_it_a_catch_up() {
    let mut t = five();
    let held = [t.a.holder(1), t.me.holder(1)];
    let mut waiting = row(5, &held, KeyVersionState::Stopped);
    waiting.stopped_cause = Some(StoppedCause::RestoreWait);
    let (five_key, six) = (key(), key());

    let mut passing = book(&t.me, Some(waiting.clone()));
    insert_all(
        &mut passing,
        &version(6, Start::Next, &six, Some(&five_key), (&t.a, 1), &[(&t.me, 1)]),
    );
    let progress = passing.advance(&mut t.facts).await.unwrap();
    assert!(progress.events.is_empty());
    assert_eq!(passing.row().unwrap().stopped_cause, Some(StoppedCause::RestoreWait));
    assert_eq!(passing.row().unwrap().version, v(5));

    let mut failing = book(&t.me, Some(waiting));
    t.a.keys
        .insert(2, tablepro_keys::keys::AccountKeys::generate().unwrap());
    t.a.sign_rotation(2);
    t.facts.know(&t.a, 2);
    let objects = version(6, Start::Next, &six, Some(&five_key), (&t.a, 1), &[(&t.me, 1)]);
    insert_all(&mut failing, &objects);
    let progress = failing.advance(&mut t.facts).await.unwrap();
    assert_eq!(refusal(&progress, &objects, "key.version"), Some("keys.stale"));
    assert_eq!(failing.row().unwrap().stopped_cause, Some(StoppedCause::CatchUp));
}

#[tokio::test]
async fn a_stopped_device_refuses_a_counted_holder_signing_under_an_older_av() {
    let mut t = five();
    t.a.keys
        .insert(2, tablepro_keys::keys::AccountKeys::generate().unwrap());
    t.a.sign_rotation(2);
    t.facts.know(&t.a, 2);
    let held = [t.a.holder(1), t.me.holder(1)];
    let mut team = book(&t.me, Some(row(5, &held, KeyVersionState::Stopped)));
    let objects = version(6, Start::Next, &key(), Some(&key()), (&t.a, 1), &[(&t.me, 1)]);
    insert_all(&mut team, &objects);

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(refusal(&progress, &objects, "key.version"), Some("keys.stale"));
    assert_eq!(team.row().unwrap().state, KeyVersionState::Stopped);
}

#[tokio::test]
async fn reading_walks_the_rings_down_and_a_key_that_misses_its_kid_opens_nothing() {
    let mut t = five();
    let (four, five_key, six) = (key(), key(), key());
    let mut team = book(
        &t.me,
        Some(row(6, &[t.a.holder(1), t.me.holder(1)], KeyVersionState::Ok)),
    );
    insert_all(&mut team, &version(4, Start::Next, &four, Some(&key()), (&t.a, 1), &[]));
    insert_all(
        &mut team,
        &version(5, Start::Next, &five_key, Some(&four), (&t.a, 1), &[]),
    );
    insert_all(
        &mut team,
        &version(6, Start::Next, &six, Some(&five_key), (&t.a, 1), &[(&t.me, 1)]),
    );
    let keyring = TestKeyring { account: t.me.clone() };

    let read = secrets::team_key(&keyring, super::team(), &team, &mut t.facts, v(4), v(6))
        .await
        .unwrap();
    assert_eq!(read.expose(), four.expose());

    let mut wrong = book(
        &t.me,
        Some(row(7, &[t.a.holder(1), t.me.holder(1)], KeyVersionState::Ok)),
    );
    let record = version(7, Start::Over, &key(), None, (&t.a, 1), &[]);
    insert_all(&mut wrong, &record);
    wrong.insert(&wrap(7, &key(), (&t.a, 1), (&t.me, 1)), true).unwrap();
    let missed = secrets::team_key(&keyring, super::team(), &wrong, &mut t.facts, v(7), v(7)).await;
    assert_eq!(missed.unwrap_err().code(), "sync.not_allowed");
}

#[tokio::test]
async fn a_restart_without_a_ring_ends_the_walk_down() {
    let mut t = five();
    let (five_key, six) = (key(), key());
    let mut team = book(&t.me, Some(row(6, &[t.me.holder(1)], KeyVersionState::Ok)));
    insert_all(
        &mut team,
        &version(5, Start::Next, &five_key, Some(&key()), (&t.a, 1), &[]),
    );
    insert_all(
        &mut team,
        &version(6, Start::Over, &six, None, (&t.me, 1), &[(&t.me, 1)]),
    );
    let keyring = TestKeyring { account: t.me.clone() };

    assert!(
        secrets::team_key(&keyring, super::team(), &team, &mut t.facts, v(6), v(6))
            .await
            .is_ok()
    );
    let five_read = secrets::team_key(&keyring, super::team(), &team, &mut t.facts, v(5), v(6)).await;
    assert_eq!(five_read.unwrap_err().code(), "sync.not_allowed");
}

// A member that joined at a restart never passed the version below it. M, an account the server made and the device
// pinned on first use, signs that version with a wrap to this account: a snapshot envelope under it opens nothing.
#[tokio::test]
async fn a_version_below_a_restart_opens_only_down_a_ring_never_through_a_wrap() {
    let mut t = five();
    let (six, forged_five) = (key(), key());
    let mut team = book(&t.me, None);
    insert_all(
        &mut team,
        &version(6, Start::Over, &six, None, (&t.a, 1), &[(&t.a, 1), (&t.me, 1)]),
    );
    assert_eq!(
        team.advance(&mut t.facts).await.unwrap().events,
        [TeamEvent::Joined { version: v(6) }]
    );
    insert_all(
        &mut team,
        &version(5, Start::Next, &forged_five, Some(&key()), (&t.m, 1), &[(&t.me, 1)]),
    );
    let keyring = TestKeyring { account: t.me.clone() };

    let read = secrets::team_key(&keyring, super::team(), &team, &mut t.facts, v(5), v(6)).await;

    assert_eq!(read.unwrap_err().code(), "sync.not_allowed");
    assert!(check_open_kv(v(5), None, v(6), None).is_ok());
}

#[test]
fn a_confirmation_past_five_thousand_members_holding_the_key_is_team_full() {
    let account = |index: u128| tablepro_keys::encoding::AccountId(Uuid::from_u128(index + 1));
    let holders: Vec<Holder> = (0..5_000_u128)
        .map(|index| Holder {
            account: account(index),
            ik: tablepro_keys::keys::Ed25519Public([0; 32]),
        })
        .collect();
    let on_roster = |count: u128| {
        let members = (0..count)
            .map(|index| TeamMember {
                account: account(index),
                role: Role::Member,
            })
            .chain(std::iter::once(TeamMember {
                account: account(9_999),
                role: Role::Member,
            }))
            .collect();
        crate::keys::test_roster(
            super::team(),
            members,
            Some(Role::Admin),
            false,
            true,
            crate::api::ids::EpochId(uuid::Uuid::nil()),
        )
    };
    let newcomer = account(9_999);
    let team_full = crate::api::error::SyncError::Rejected {
        code: RejectedCode::TeamFull,
    };

    assert_eq!(
        roster::check_room(&on_roster(5_000), &holders, newcomer),
        Err(team_full.clone())
    );
    assert_eq!(RejectedCode::TeamFull.as_str(), "team_full");
    assert!(roster::check_room(&on_roster(5_000), &holders, holders[0].account).is_ok());
    assert!(roster::check_room(&on_roster(5_000), &holders[..4_999], newcomer).is_ok());
    // A holder that left the roster no longer counts against the limit.
    assert!(roster::check_room(&on_roster(4_999), &holders, newcomer).is_ok());
    assert!(roster::check_fits(5_000).is_ok());
    assert_eq!(roster::check_fits(5_001), Err(team_full));
}

#[test]
fn an_envelope_counts_only_under_the_version_in_force_and_never_below_the_copy_held() {
    let stale = check_open_kv(v(2), Some(v(3)), v(3), None).unwrap_err();
    assert_eq!(stale.code(), "keys.stale");
    assert_eq!(
        check_open_kv(v(4), Some(v(3)), v(4), None).unwrap_err().code(),
        "sync.not_allowed"
    );
    assert!(check_open_kv(v(3), Some(v(3)), v(4), None).is_ok());
    assert!(check_open_kv(v(1), None, v(4), None).is_ok());
    assert_eq!(
        check_open_kv(v(5), None, v(4), None).unwrap_err().code(),
        "sync.not_allowed"
    );
    assert_eq!(
        check_open_kv(v(2), None, v(4), Some(v(3))).unwrap_err().code(),
        "keys.stale"
    );
}

#[test]
fn a_team_due_a_rotation_holds_new_envelopes_and_a_plain_member_writes_none() {
    let due = crate::keys::test_roster(
        super::team(),
        Vec::new(),
        Some(Role::Editor),
        true,
        true,
        crate::api::ids::EpochId(uuid::Uuid::nil()),
    );
    let mut member = due.clone();
    member.rotation_due = false;
    member.role = Some(Role::Member);
    let mut editor = due.clone();
    editor.rotation_due = false;
    let code = |result: Result<(), crate::api::error::SyncError>| match result {
        Err(crate::api::error::SyncError::Rejected { code }) => code.as_str().to_owned(),
        other => format!("{other:?}"),
    };

    assert_eq!(code(check_not_due(Some(&due), false)), "rotation_due");
    assert_eq!(code(check_not_due(Some(&editor), true)), "rotation_due");
    assert_eq!(code(check_role_seals(Some(&member))), "role");
    assert!(check_not_due(Some(&editor), false).is_ok() && check_role_seals(Some(&editor)).is_ok());
}

#[tokio::test]
async fn the_roster_never_makes_a_holder_and_an_alert_keeps_a_stopped_team_from_ending() {
    let mut t = five();
    let held = [t.a.holder(1), t.me.holder(1)];
    let admin_m = members(&[(&t.m, Role::Admin), (&t.me, Role::Member)]);
    let admin_a = members(&[(&t.a, Role::Admin), (&t.me, Role::Member)]);

    assert!(
        !roster::someone_can_reconfirm(&origin(), &mut t.facts, &admin_m, &held)
            .await
            .unwrap()
    );
    assert!(
        roster::someone_can_reconfirm(&origin(), &mut t.facts, &admin_a, &held)
            .await
            .unwrap()
    );

    t.a.change_ik(2, false);
    t.facts.know(&t.a, 2);
    assert!(
        !roster::someone_can_reconfirm(&origin(), &mut t.facts, &admin_a, &held)
            .await
            .unwrap()
    );

    t.facts.alert(&t.a, 2);
    assert!(
        roster::someone_can_reconfirm(&origin(), &mut t.facts, &admin_a, &held)
            .await
            .unwrap()
    );
}

async fn status(
    facts: &mut TestFacts,
    held: &[Holder],
    account: tablepro_keys::encoding::AccountId,
) -> MemberKeyStatus {
    roster::member_status(&origin(), facts, held, account).await.unwrap()
}

#[tokio::test]
async fn members_show_with_no_keys_under_an_alert_as_holders_or_waiting_for_confirmation() {
    let mut t = five();
    let stranger = Account::generated(8, 1);
    let held = [t.a.holder(1)];

    assert_eq!(status(&mut t.facts, &held, stranger.id).await, MemberKeyStatus::NoKeys);
    assert_eq!(status(&mut t.facts, &held, t.a.id).await, MemberKeyStatus::Holder);
    assert_eq!(
        status(&mut t.facts, &held, t.m.id).await,
        MemberKeyStatus::AwaitingConfirmation
    );
    t.facts.alert(&t.m, 1);
    assert_eq!(status(&mut t.facts, &held, t.m.id).await, MemberKeyStatus::Alert);
}

#[tokio::test]
async fn a_rotation_wraps_to_holders_on_the_roster_less_alerts_and_removals_and_always_to_itself() {
    let mut t = five();
    let gone = Account::generated(6, 1);
    let alerted = Account::generated(7, 1);
    t.facts.know(&gone, 1);
    t.facts.know(&alerted, 1);
    t.facts.alert(&alerted, 1);
    let held = [
        t.a.holder(1),
        t.m.holder(1),
        t.me.holder(1),
        gone.holder(1),
        alerted.holder(1),
    ];
    let on_roster = members(&[
        (&t.a, Role::Admin),
        (&t.m, Role::Member),
        (&t.me, Role::Editor),
        (&alerted, Role::Member),
    ]);

    let recipients = roster::rotation_recipients(&origin(), &mut t.facts, &on_roster, &held, t.me.id, &[t.m.id])
        .await
        .unwrap();

    let mut accounts: Vec<_> = recipients.iter().map(|certificate| certificate.account).collect();
    accounts.sort();
    let mut expected = vec![t.a.id, t.me.id];
    expected.sort();
    assert_eq!(accounts, expected);

    t.facts
        .certificates
        .insert((t.a.id, v(1)), Certificate::Invalid(KeysError::Signature));
    let missing = roster::rotation_recipients(&origin(), &mut t.facts, &on_roster, &held, t.me.id, &[]).await;
    assert_eq!(missing.unwrap_err().code(), "sync.not_allowed");
}

#[tokio::test]
async fn a_team_due_after_a_members_own_account_rotation_is_left_to_its_review_and_any_other_cause_to_anyone() {
    let mut t = five();
    let six = key();
    let mut team = book(
        &t.me,
        Some(row(
            6,
            &[t.a.holder(1), t.m.holder(1), t.me.holder(1)],
            KeyVersionState::Ok,
        )),
    );
    insert_all(
        &mut team,
        &version(
            6,
            Start::Next,
            &six,
            Some(&key()),
            (&t.a, 1),
            &[(&t.a, 1), (&t.m, 1), (&t.me, 1)],
        ),
    );
    let on_roster = members(&[(&t.a, Role::Admin), (&t.m, Role::Member), (&t.me, Role::Editor)]);

    assert!(
        !roster::rotation_left_to_a_member(&team, &mut t.facts, &on_roster, false)
            .await
            .unwrap()
    );

    // M removed a lost device: a rotation at `av` 2 under the same IK, which M's review rotates the team after.
    t.m.keys
        .insert(2, tablepro_keys::keys::AccountKeys::generate().unwrap());
    t.m.sign_rotation(2);
    t.facts.know(&t.m, 2);
    assert!(
        roster::rotation_left_to_a_member(&team, &mut t.facts, &on_roster, false)
            .await
            .unwrap()
    );
    // M's device reported that it cannot open a version. An older one than the version in force gives the rotation up too:
    // the device never got past it.
    let report = |account, version| StopReport {
        account,
        device: DeviceRowId("dev_m".to_owned()),
        version: v(version),
    };
    for (reports, left) in [
        (vec![report(t.m.id, 6)], false),
        (vec![report(t.m.id, 5)], false),
        (vec![report(t.m.id, 7)], true),
        (vec![report(t.a.id, 6)], true),
    ] {
        let mut roster = on_roster.clone();
        roster.stopped = reports;
        assert_eq!(
            roster::rotation_left_to_a_member(&team, &mut t.facts, &roster, false)
                .await
                .unwrap(),
            left,
            "{:?}",
            roster.stopped
        );
    }
    // M's other devices wait for the one that ran the review too; the pins refusing the certificate holds nothing back.
    t.facts.alert(&t.m, 2);
    assert!(
        !roster::rotation_left_to_a_member(&team, &mut t.facts, &on_roster, false)
            .await
            .unwrap()
    );

    // A replaced the recovery key instead: any holder rotates.
    let mut replaced = five();
    replaced.a.change_ik(2, true);
    replaced.facts.know(&replaced.a, 2);
    let mut team = book(&replaced.me, Some(row(6, &[replaced.a.holder(1)], KeyVersionState::Ok)));
    insert_all(
        &mut team,
        &version(
            6,
            Start::Next,
            &six,
            Some(&key()),
            (&replaced.a, 1),
            &[(&replaced.a, 1)],
        ),
    );
    let on_roster = members(&[(&replaced.a, Role::Admin), (&replaced.me, Role::Editor)]);
    assert!(
        !roster::rotation_left_to_a_member(&team, &mut replaced.facts, &on_roster, false)
            .await
            .unwrap()
    );
}

// M removed a device after the last rotation. Of a version nobody new can check, that keeps it waiting only when M gave
// it to someone still on the roster.
#[tokio::test]
async fn a_version_nobody_new_can_check_waits_only_for_a_member_who_gave_it_to_someone() {
    let mut t = five();
    let newcomer = Account::generated(4, 1);
    t.facts.know(&newcomer, 1);
    let six = key();
    let mut team = book(
        &t.me,
        Some(row(6, &[t.a.holder(1), t.m.holder(1)], KeyVersionState::Ok)),
    );
    let recipients = [(&t.a, 1), (&t.m, 1), (&t.me, 1)];
    insert_all(
        &mut team,
        &version(6, Start::Next, &six, Some(&key()), (&t.a, 1), &recipients),
    );
    insert_all(&mut team, &[wrap(6, &six, (&t.m, 1), (&newcomer, 1))]);
    t.m.keys
        .insert(2, tablepro_keys::keys::AccountKeys::generate().unwrap());
    t.m.sign_rotation(2);
    t.facts.know(&t.m, 2);
    let without = members(&[(&t.a, Role::Admin), (&t.m, Role::Member), (&t.me, Role::Owner)]);
    let with = members(&[
        (&t.a, Role::Admin),
        (&t.m, Role::Member),
        (&t.me, Role::Owner),
        (&newcomer, Role::Editor),
    ]);

    for (roster, left) in [(&without, false), (&with, true)] {
        let waits = roster::rotation_left_to_a_member(&team, &mut t.facts, roster, true).await;
        assert_eq!(waits.unwrap(), left);
    }
}

// The security pass's attacks on the first cut, each now failing closed.

#[tokio::test]
async fn a_pin_left_behind_a_held_certificate_under_its_ik_still_makes_an_old_key_signature_stale() {
    let (a, m, me) = (
        Account::generated(1, 3),
        Account::generated(2, 1),
        Account::generated(3, 1),
    );
    let mut facts = TestFacts::default();
    facts.know(&a, 1);
    facts
        .certificates
        .insert((a.id, v(3)), Certificate::Usable(a.certificates[&3].clone()));
    facts.know(&m, 1);
    facts.know(&me, 1);
    let mut team = book(&me, Some(row(6, &[a.holder(1), me.holder(1)], KeyVersionState::Ok)));
    let (six, seven, eight) = (key(), key(), key());
    let old_key = version(7, Start::Next, &seven, Some(&six), (&a, 1), &[(&m, 1)]);
    insert_all(&mut team, &old_key);
    insert_all(
        &mut team,
        &version(8, Start::Next, &eight, Some(&seven), (&m, 1), &[(&m, 1), (&me, 1)]),
    );

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(refusal(&progress, &old_key, "key.version"), Some("keys.stale"));
    assert_eq!(
        (team.row().unwrap().version, team.row().unwrap().state),
        (v(6), KeyVersionState::Stopped)
    );
}

#[tokio::test]
async fn an_ik_the_pin_saw_replaced_never_signs_a_version_that_advances() {
    let (mut a, me) = (Account::generated(1, 1), Account::generated(3, 1));
    let old_holder = a.holder(1);
    let old_ik = a.change_ik(2, true);
    let mut facts = TestFacts::default();
    facts.know(&a, 2);
    facts.know(&me, 1);
    let mut attacker = a.clone();
    attacker.ik = old_ik;
    attacker
        .keys
        .insert(3, tablepro_keys::keys::AccountKeys::generate().unwrap());
    attacker.sign_rotation(3);
    facts
        .certificates
        .insert((a.id, v(3)), Certificate::Retired(attacker.certificates[&3].clone()));
    let mut team = book(&me, Some(row(5, &[old_holder, me.holder(1)], KeyVersionState::Ok)));
    let forged = version(6, Start::Next, &key(), Some(&key()), (&attacker, 3), &[(&me, 1)]);
    insert_all(&mut team, &forged);

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(refusal(&progress, &forged, "key.version"), Some("keys.retired_ik"));
    assert_eq!(team.row().unwrap().version, v(5));
}

#[tokio::test]
async fn an_imported_version_whose_signer_certificate_is_withheld_holds_the_next_instead_of_stopping() {
    let (a, b, me) = (
        Account::generated(1, 1),
        Account::generated(2, 1),
        Account::generated(3, 1),
    );
    let mut facts = TestFacts::default();
    facts.know(&b, 1);
    facts.know(&me, 1);
    let (five, six) = (key(), key());
    let five_objects = version(5, Start::Next, &five, Some(&key()), (&a, 1), &[(&b, 1), (&me, 1)]);
    let mut imported = row(5, &[], KeyVersionState::Ok);
    imported.record = five_objects[0].version_record().unwrap().digest(&origin()).unwrap();
    let mut team = book(&me, Some(imported));
    insert_all(&mut team, &five_objects);
    let next = version(6, Start::Next, &six, Some(&five), (&b, 1), &[(&b, 1), (&me, 1)]);
    insert_all(&mut team, &next);

    let progress = team.advance(&mut facts).await.unwrap();

    assert!(progress.events.is_empty());
    assert!(progress.held.contains(&next[0].id.to_wire()));
    assert_eq!(team.row().unwrap().state, KeyVersionState::Ok);
}

#[tokio::test]
async fn an_unsigned_record_at_the_version_held_is_an_alarm_that_ends_nothing() {
    let (a, me) = (Account::generated(1, 1), Account::generated(3, 1));
    let mut facts = TestFacts::default();
    facts.know(&a, 1);
    facts.know(&me, 1);
    let genuine = version(5, Start::Next, &key(), Some(&key()), (&a, 1), &[(&me, 1)]);
    let mut imported = row(5, &[], KeyVersionState::Ok);
    imported.record = genuine[0].version_record().unwrap().digest(&origin()).unwrap();
    let mut team = book(&me, Some(imported));
    let junk = VersionRecord::sign(
        &origin(),
        KeyRef {
            owner: team_id().0,
            purpose: KeyPurpose::Team,
            version: v(5),
        },
        Start::Next,
        &key(),
        a.id,
        v(1),
        &Ed25519Seed::generate().unwrap(),
    )
    .unwrap();
    let junk = KeyObject {
        id: KeyRecordId::Version(junk.key),
        body: KeyBody::Version(VersionBody::of(&junk)),
    };
    team.insert(&junk, true).unwrap();

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(progress.refused[0].error.code(), "keys.conflict");
    assert!(!progress.events.contains(&TeamEvent::Ended));
    assert_eq!(team.row().unwrap().state, KeyVersionState::Ok);
}

#[tokio::test]
async fn a_forged_version_below_the_join_point_opens_nothing_the_ring_chain_does_not_give() {
    let (a, m, me) = (
        Account::generated(1, 1),
        Account::generated(2, 1),
        Account::generated(3, 1),
    );
    let mut facts = TestFacts::default();
    facts.know(&a, 1);
    facts.know(&m, 1);
    facts.know(&me, 1);
    let (three, four, five, forged_three) = (key(), key(), key(), key());
    let mut team = book(&me, None);
    insert_all(
        &mut team,
        &version(5, Start::Next, &five, Some(&four), (&a, 1), &[(&a, 1), (&me, 1)]),
    );
    insert_all(&mut team, &version(4, Start::Next, &four, Some(&three), (&a, 1), &[]));
    assert_eq!(
        team.advance(&mut facts).await.unwrap().events,
        [TeamEvent::Joined { version: v(5) }]
    );
    insert_all(
        &mut team,
        &version(3, Start::Over, &forged_three, None, (&m, 1), &[(&me, 1)]),
    );
    let keyring = TestKeyring { account: me.clone() };

    let read = secrets::team_key(&keyring, super::team(), &team, &mut facts, v(3), v(5)).await;

    // The genuine ring of 4 opens the real key of 3, which the forged record's `kid` does not match.
    assert_eq!(read.unwrap_err().code(), "keys.kid");
    let four_read = secrets::team_key(&keyring, super::team(), &team, &mut facts, v(4), v(5))
        .await
        .unwrap();
    assert_eq!(four_read.expose(), four.expose());
}

#[tokio::test]
async fn a_member_joins_from_a_wrap_its_wrapper_signed_before_replacing_its_key() {
    let (mut a, me) = (Account::generated(1, 1), Account::generated(3, 1));
    let five = key();
    let objects = version(5, Start::Next, &five, Some(&key()), (&a, 1), &[(&a, 1), (&me, 1)]);
    let before_replace = a.certificates[&1].clone();
    a.change_ik(2, true);
    let mut facts = TestFacts::default();
    facts.know(&a, 2);
    facts
        .certificates
        .insert((a.id, v(1)), Certificate::Retired(before_replace));
    facts.know(&me, 1);
    let mut team = book(&me, None);
    insert_all(&mut team, &objects);

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(progress.events, [TeamEvent::Joined { version: v(5) }]);
}

#[tokio::test]
async fn a_version_signed_before_its_signers_replace_is_stale_and_one_after_it_retired() {
    let (mut a, me) = (Account::generated(1, 1), Account::generated(3, 1));
    let holder = a.holder(1);
    let before_replace = a.certificates[&1].clone();
    let old_ik = a.change_ik(2, true);
    let mut facts = TestFacts::default();
    facts.know(&a, 2);
    facts
        .certificates
        .insert((a.id, v(1)), Certificate::Retired(before_replace));
    facts.know(&me, 1);
    let before = version(6, Start::Next, &key(), Some(&key()), (&a, 1), &[(&me, 1)]);
    let mut team = book(&me, Some(row(5, &[holder, me.holder(1)], KeyVersionState::Ok)));
    insert_all(&mut team, &before);

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(refusal(&progress, &before, "key.version"), Some("keys.stale"));

    let mut attacker = a.clone();
    attacker.ik = old_ik;
    attacker
        .keys
        .insert(3, tablepro_keys::keys::AccountKeys::generate().unwrap());
    attacker.sign_rotation(3);
    facts
        .certificates
        .insert((a.id, v(3)), Certificate::Retired(attacker.certificates[&3].clone()));
    let after = version(6, Start::Next, &key(), Some(&key()), (&attacker, 3), &[(&me, 1)]);
    let mut team = book(&me, Some(row(5, &[holder, me.holder(1)], KeyVersionState::Ok)));
    insert_all(&mut team, &after);

    let progress = team.advance(&mut facts).await.unwrap();

    assert_eq!(refusal(&progress, &after, "key.version"), Some("keys.retired_ik"));
}

// Whoever the server only names in a record or a wrap no holder signed stands behind nothing: it could make up as many
// as it likes, and an approval could then leave out nobody.
#[tokio::test]
async fn a_held_version_rests_on_its_signer_its_holders_and_the_unproven_and_on_nobody_the_server_made_up() {
    let [a, b, c, d, stranger, made_up] = [1, 2, 3, 4, 5, 6].map(|id| Account::generated(id, 1));
    let key = ScopeKey::generate().unwrap();
    let mut facts = TestFacts::default();
    for account in [&a, &b, &c, &d, &stranger, &made_up] {
        facts.know(account, 1);
    }
    let mut objects = version(1, Start::Over, &key, None, (&a, 1), &[(&a, 1), (&b, 1)]);
    objects.push(wrap(1, &key, (&b, 1), (&c, 1)));
    objects.push(wrap(1, &key, (&stranger, 1), (&made_up, 1)));
    let as_if_by_a = Account {
        id: a.id,
        ..stranger.clone()
    };
    objects.push(wrap(1, &key, (&as_if_by_a, 1), (&stranger, 1)));
    let record = objects
        .iter()
        .find_map(KeyObject::version_record)
        .unwrap()
        .digest(&origin())
        .unwrap();
    let imported = KeyVersionRow {
        record,
        ..row(1, &[], KeyVersionState::Ok)
    };
    let accounts = |of: &[&Account]| Some(of.iter().map(|account| account.id).collect::<BTreeSet<_>>());

    let mut came_with_an_approval = book(&a, Some(imported.clone())).with_unproven(&[d.holder(1)]);
    assert_eq!(came_with_an_approval.vouchers(&mut facts).await.unwrap(), None);
    insert_all(&mut came_with_an_approval, &objects);
    assert_eq!(
        came_with_an_approval.vouchers(&mut facts).await.unwrap(),
        accounts(&[&a, &b, &c, &d])
    );

    let mut held = book(&a, Some(row(1, &[a.holder(1), b.holder(1)], KeyVersionState::Stopped)));
    insert_all(&mut held, &objects);
    assert_eq!(held.vouchers(&mut facts).await.unwrap(), accounts(&[&a, &b, &c]));

    let mut another_record = book(&a, Some(row(1, &[], KeyVersionState::Ok)));
    insert_all(&mut another_record, &objects);
    assert_eq!(another_record.vouchers(&mut facts).await.unwrap(), None);
}
