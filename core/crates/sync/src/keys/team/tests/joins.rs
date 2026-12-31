// Whom a device that joins with no record of the team may count (0108): a holder proven by a signature under its
// signer's newest `av` gets the next key; one that only an earlier signature names is unproven, gets nothing, and may
// still sign the version this device takes next.

use tablepro_keys::body::KeyObject;
use tablepro_keys::scope_key::Start;

use super::rules::{key, members};
use super::{Account, TestFacts, book, insert_all, origin, row, v, version, wrap};
use crate::api::scopes::Role;
use crate::api::state::{Holder, KeyVersionState};
use crate::keys::team::book::{TeamBook, TeamEvent};
use crate::keys::team::roster;

fn moved(account: &mut Account, av: u32) {
    account
        .keys
        .insert(av, tablepro_keys::keys::AccountKeys::generate().unwrap());
    account.sign_rotation(av);
}

// This account made version 1, confirmed A and B under `av` 1, and moved to `av` 2.
struct Made {
    me: Account,
    a: Account,
    b: Account,
    // An account on the roster nobody confirmed.
    m: Account,
    facts: TestFacts,
    one: tablepro_keys::keys::ScopeKey,
    objects: Vec<KeyObject>,
}

fn made(move_on: impl FnOnce(&mut Account)) -> Made {
    let [mut me, a, b, m] = [3, 1, 2, 4].map(|id| Account::generated(id, 1));
    let one = key();
    let objects = version(1, Start::Over, &one, None, (&me, 1), &[(&me, 1), (&a, 1), (&b, 1)]);
    move_on(&mut me);
    let mut facts = TestFacts::default();
    facts.know(&me, 2);
    for account in [&a, &b, &m] {
        facts.know(account, 1);
    }
    Made {
        me,
        a,
        b,
        m,
        facts,
        one,
        objects,
    }
}

impl Made {
    async fn joined(&mut self) -> TeamBook {
        let mut team = book(&self.me, None);
        insert_all(&mut team, &self.objects);
        team.advance(&mut self.facts).await.unwrap();
        team
    }

    async fn unproven(&mut self, team: &TeamBook) -> Vec<tablepro_keys::encoding::AccountId> {
        let on_roster = members(&[
            (&self.me, Role::Owner),
            (&self.a, Role::Editor),
            (&self.b, Role::Editor),
            (&self.m, Role::Editor),
        ]);
        let mut found = roster::unproven_members(&origin(), &mut self.facts, &on_roster, team, &[])
            .await
            .unwrap();
        found.sort();
        found
    }
}

fn sorted(mut holders: Vec<Holder>) -> Vec<Holder> {
    holders.sort();
    holders
}

#[tokio::test]
async fn whoever_an_earlier_key_of_this_account_confirmed_is_unproven_under_the_same_or_an_endorsed_identity() {
    for replaced in [false, true] {
        let mut t = made(|me| {
            if replaced {
                me.change_ik(2, true);
            } else {
                moved(me, 2);
            }
        });

        let team = t.joined().await;

        assert_eq!(team.row().unwrap().holders, [t.me.holder(1)], "replaced {replaced}");
        assert_eq!(team.unproven(), sorted(vec![t.a.holder(1), t.b.holder(1)]));
        assert_eq!(t.unproven(&team).await, [t.a.id, t.b.id]);
    }
}

// 0056, Reset: the new identity vouches for nothing the old one signed, so there is nobody to wait for, and the account
// holds nothing it could rotate.
#[tokio::test]
async fn a_reset_account_counts_nobody_its_old_identity_confirmed() {
    let mut t = made(|me| {
        me.change_ik(2, false);
    });

    let team = t.joined().await;

    assert!(!team.own_holds(&mut t.facts).await.unwrap());
    assert_eq!(team.unproven(), Vec::new());
}

#[tokio::test]
async fn a_member_who_reset_since_is_waited_for_no_more() {
    let mut t = made(|me| moved(me, 2));
    let team = t.joined().await;
    t.a.change_ik(2, false);
    t.facts.know(&t.a, 2);

    assert_eq!(t.unproven(&team).await, [t.b.id]);
}

#[tokio::test]
async fn a_version_this_account_signed_under_an_av_it_left_is_where_its_new_device_joins() {
    let mut t = made(|me| moved(me, 2));
    let two = key();
    t.objects.extend(version(
        2,
        Start::Next,
        &two,
        Some(&t.one),
        (&t.me, 1),
        &[(&t.me, 1), (&t.a, 1)],
    ));

    let team = t.joined().await;

    let row = team.row().unwrap();
    assert_eq!((row.version, row.state), (v(2), KeyVersionState::Ok));
    assert_eq!(team.unproven(), [t.a.holder(1)]);
}

#[tokio::test]
async fn a_version_an_unproven_member_signs_is_taken_and_proves_whom_it_wraps_to() {
    let mut t = made(|me| moved(me, 2));
    let mut team = t.joined().await;
    let two = key();
    insert_all(
        &mut team,
        &version(
            2,
            Start::Next,
            &two,
            Some(&t.one),
            (&t.a, 1),
            &[(&t.me, 2), (&t.a, 1), (&t.b, 1)],
        ),
    );

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(progress.events, [TeamEvent::Advanced { version: v(2) }]);
    assert_eq!(
        team.row().unwrap().holders,
        sorted(vec![t.a.holder(1), t.b.holder(1), t.me.holder(2)])
    );
    assert_eq!(team.unproven(), Vec::new());
}

// A confirms M after this device joined. M is unproven as A is, and M's version counts; one from an account only this
// account's left keys confirm later does not, nor one those keys sign.
#[tokio::test]
async fn after_the_join_only_the_newest_keys_of_an_unproven_member_add_another() {
    let mut t = made(|me| moved(me, 2));
    let confirmed = wrap(1, &t.one, (&t.a, 1), (&t.m, 1));
    let planted = wrap(1, &t.one, (&t.me, 1), (&t.m, 1));
    let by_m = version(
        2,
        Start::Next,
        &key(),
        Some(&t.one),
        (&t.m, 1),
        &[(&t.m, 1), (&t.me, 2)],
    );
    let by_left_keys = version(2, Start::Next, &key(), Some(&t.one), (&t.me, 1), &[(&t.me, 2)]);
    for (above, reached) in [
        ([vec![confirmed], by_m.clone()].concat(), 2),
        ([vec![planted], by_m].concat(), 1),
        (by_left_keys, 1),
    ] {
        let mut team = t.joined().await;
        insert_all(&mut team, &above);

        team.advance(&mut t.facts).await.unwrap();

        let row = team.row().unwrap();
        assert_eq!((row.version, row.state), (v(reached), KeyVersionState::Ok));
    }
}

#[tokio::test]
async fn a_version_an_approval_imported_leaves_the_same_members_unproven() {
    let mut t = made(|me| moved(me, 2));
    let mut held = row(1, &[], KeyVersionState::Ok);
    held.record = t
        .objects
        .iter()
        .find_map(KeyObject::version_record)
        .unwrap()
        .digest(&origin())
        .unwrap();
    let mut team = book(&t.me, Some(held));
    insert_all(&mut team, &t.objects);

    team.advance(&mut t.facts).await.unwrap();

    assert_eq!(team.unproven(), sorted(vec![t.a.holder(1), t.b.holder(1)]));
}

// The copy this account makes for its own new keys while it waits ends nobody's wait: teammates and its other devices
// still leave the rotation to the person.
#[tokio::test]
async fn a_copy_for_its_own_new_keys_is_no_rotation() {
    let mut t = made(|me| moved(me, 2));
    let on_roster = members(&[(&t.me, Role::Owner), (&t.a, Role::Editor), (&t.b, Role::Editor)]);
    t.objects.push(wrap(1, &t.one, (&t.me, 2), (&t.me, 2)));
    for reader in [&t.a, &t.me] {
        let mut team = book(reader, Some(row(1, &[], KeyVersionState::Ok)));
        insert_all(&mut team, &t.objects);

        assert!(
            roster::rotation_left_to_a_member(&team, &mut t.facts, &on_roster, false)
                .await
                .unwrap()
        );
    }
}

// Nor does it prove whom the account confirmed before, or hide them from a device that joins later.
#[tokio::test]
async fn a_copy_for_its_own_new_keys_leaves_the_same_members_unproven() {
    let mut t = made(|me| moved(me, 2));
    t.objects.push(wrap(1, &t.one, (&t.me, 2), (&t.me, 2)));

    let team = t.joined().await;

    assert_eq!(team.unproven(), sorted(vec![t.a.holder(1), t.b.holder(1)]));
    assert_eq!(t.unproven(&team).await, [t.a.id, t.b.id]);
}

// Nor is it what ends the owed rotation of the device that wrote it.
#[tokio::test]
async fn a_copy_for_its_own_new_keys_is_not_the_wrap_a_rotation_brings() {
    let mut t = made(|me| moved(me, 2));
    t.objects.push(wrap(1, &t.one, (&t.me, 2), (&t.me, 2)));
    let team = t.joined().await;

    let (_, rotated) = team
        .holders_with_wraps_since(v(1), t.me.id, v(2), &mut t.facts)
        .await
        .unwrap()
        .unwrap();

    assert!(rotated.is_empty());
}

// B, whom only the keys this account left confirmed, wrote version 2 after that copy. A new device of A still reads the
// chain through B's confirmation.
#[tokio::test]
async fn a_copy_for_its_own_new_keys_hides_no_earlier_confirmation_from_a_later_device() {
    let mut t = made(|me| moved(me, 2));
    let mut team = book(&t.a, None);
    insert_all(&mut team, &t.objects);
    team.insert(&wrap(1, &t.one, (&t.me, 2), (&t.me, 2)), true).unwrap();
    insert_all(
        &mut team,
        &version(
            2,
            Start::Next,
            &key(),
            Some(&t.one),
            (&t.b, 1),
            &[(&t.b, 1), (&t.a, 1), (&t.me, 2)],
        ),
    );

    let progress = team.advance(&mut t.facts).await.unwrap();

    assert_eq!(progress.events, [TeamEvent::Joined { version: v(2) }]);
}
