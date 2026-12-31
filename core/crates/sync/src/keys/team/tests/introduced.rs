// Whom a change of the key leaves out when it waits for nobody (0163).

use tablepro_keys::body::KeyObject;
use tablepro_keys::encoding::AccountId;
use tablepro_keys::keys::{AccountKeys, ScopeKey};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::Start;
use tablepro_keys::wrap::Recipient;

use super::rules::members;
use super::{Account, TestFacts, book, insert_all, row, version, wrap};
use crate::api::scopes::Role;
use crate::api::state::{Holder, KeyVersionState};
use crate::keys::team::introduced::no_longer_vouched;

// The Owner's device reads. C started the key, and M is the one who removed a computer or recovered.
struct Vault {
    owner: Account,
    c: Account,
    m: Account,
    p: Account,
    x: Account,
    y: Account,
    objects: Vec<KeyObject>,
    compared: Vec<AccountId>,
    alerts: Vec<AccountId>,
}

impl Vault {
    fn new() -> Self {
        Self {
            owner: Account::generated(1, 1),
            c: Account::generated(2, 1),
            m: Account::generated(3, 1),
            p: Account::generated(4, 1),
            x: Account::generated(5, 1),
            y: Account::generated(6, 1),
            objects: Vec::new(),
            compared: Vec::new(),
            alerts: Vec::new(),
        }
    }

    fn started(mut self) -> Self {
        let first = [(&self.c, 1), (&self.owner, 1), (&self.m, 1), (&self.p, 1)];
        self.objects = version(1, Start::Over, &key(), None, (&self.c, 1), &first);
        self
    }

    async fn left_out(&self, newest: u32) -> Vec<AccountId> {
        self.left_out_with(newest, &[]).await
    }

    // `counted` has the version by the device's own row, with no wrap here that says so.
    async fn left_out_with(&self, newest: u32, counted: &[&Account]) -> Vec<AccountId> {
        let everyone = [&self.owner, &self.c, &self.m, &self.p, &self.x, &self.y];
        let mut facts = TestFacts::default();
        for account in everyone {
            facts.know(account, *account.certificates.keys().last().unwrap());
            let pin = facts.pins.get_mut(&account.id).unwrap();
            pin.compared = self.compared.contains(&account.id);
            pin.alert = self.alerts.contains(&account.id);
        }
        let given = self.objects.iter().filter_map(|object| match object.id {
            KeyRecordId::Wrap(target) if target.version == super::v(newest) => match target.recipient {
                Recipient::Account(account) => Some(account),
                _ => None,
            },
            _ => None,
        });
        let has: Vec<AccountId> = given.chain(counted.iter().map(|account| account.id)).collect();
        let holders: Vec<Holder> = everyone
            .iter()
            .filter(|account| has.contains(&account.id))
            .map(|account| account.holder(1))
            .collect();
        let mut team = book(&self.owner, Some(row(newest, &holders, KeyVersionState::Ok)));
        insert_all(&mut team, &self.objects);
        let roster = members(&everyone.map(|account| (account, Role::Admin)));
        no_longer_vouched(&team, &mut facts, &roster).await.unwrap()
    }
}

fn key() -> ScopeKey {
    ScopeKey::generate().unwrap()
}

fn moved(account: &mut Account) {
    account.keys.insert(2, AccountKeys::generate().unwrap());
    account.sign_rotation(2);
}

#[tokio::test]
async fn whoever_only_the_old_keys_of_a_member_vouch_for_is_left_out() {
    let mut v = Vault::new().started();
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    v.objects.push(wrap(1, &key(), (&v.p, 1), (&v.y, 1)));
    assert!(v.left_out(1).await.is_empty());

    moved(&mut v.m);

    assert_eq!(v.left_out(1).await, [v.x.id]);
}

// M's old keys let X in, and X let Y in.
#[tokio::test]
async fn whoever_they_let_in_goes_with_them() {
    let mut v = Vault::new().started();
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    v.objects.push(wrap(1, &key(), (&v.x, 1), (&v.y, 1)));
    moved(&mut v.m);

    assert_eq!(v.left_out(1).await, [v.x.id, v.y.id]);
}

// Y confirmed X again after X replaced their recovery key.
#[tokio::test]
async fn two_people_let_in_by_the_old_keys_do_not_vouch_for_each_other() {
    let mut v = Vault::new().started();
    v.x.change_ik(2, true);
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    v.objects.push(wrap(1, &key(), (&v.x, 1), (&v.y, 1)));
    v.objects.push(wrap(1, &key(), (&v.y, 1), (&v.x, 2)));
    assert!(v.left_out(1).await.is_empty());

    moved(&mut v.m);

    assert_eq!(v.left_out(1).await, [v.x.id, v.y.id]);
}

#[tokio::test]
async fn a_copy_to_oneself_vouches_for_nobody() {
    let mut v = Vault::new().started();
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    moved(&mut v.m);
    moved(&mut v.x);
    v.objects.push(wrap(1, &key(), (&v.x, 2), (&v.x, 2)));

    assert_eq!(v.left_out(1).await, [v.x.id]);
}

// P confirmed X once X had new keys, and the later rotations passed the key on.
#[tokio::test]
async fn a_second_confirmation_keeps_them() {
    let mut v = Vault::new().started();
    v.x.change_ik(2, true);
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    v.objects.push(wrap(1, &key(), (&v.p, 1), (&v.x, 2)));
    let everyone = [(&v.owner, 1), (&v.c, 1), (&v.m, 1), (&v.p, 1), (&v.x, 2)];
    v.objects
        .extend(version(2, Start::Next, &key(), Some(&key()), (&v.owner, 1), &everyone));
    moved(&mut v.m);

    assert!(v.left_out(2).await.is_empty());
}

// M removed a computer, was asked whom to leave out, and kept X.
#[tokio::test]
async fn whoever_the_member_kept_with_new_keys_stays() {
    let mut v = Vault::new().started();
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    moved(&mut v.m);
    let kept = [(&v.owner, 1), (&v.c, 1), (&v.m, 2), (&v.p, 1), (&v.x, 1)];
    v.objects
        .extend(version(2, Start::Next, &key(), Some(&key()), (&v.m, 2), &kept));

    assert!(v.left_out(2).await.is_empty());
}

// The rotation only passed the key on, however many came since M let X in.
#[tokio::test]
async fn a_rotation_vouches_for_nobody() {
    let mut v = Vault::new().started();
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    let everyone = [(&v.owner, 1), (&v.c, 1), (&v.m, 1), (&v.p, 1), (&v.x, 1)];
    for number in [2, 3] {
        v.objects.extend(version(
            number,
            Start::Next,
            &key(),
            Some(&key()),
            (&v.owner, 1),
            &everyone,
        ));
    }
    moved(&mut v.m);

    assert_eq!(v.left_out(3).await, [v.x.id]);
}

// P let X in once. Taken out since, X came back through M.
#[tokio::test]
async fn an_older_stay_does_not_count() {
    let mut v = Vault::new().started();
    v.objects.push(wrap(1, &key(), (&v.p, 1), (&v.x, 1)));
    let without = [(&v.owner, 1), (&v.c, 1), (&v.m, 1), (&v.p, 1)];
    v.objects
        .extend(version(2, Start::Next, &key(), Some(&key()), (&v.owner, 1), &without));
    v.objects.push(wrap(2, &key(), (&v.m, 1), (&v.x, 1)));
    moved(&mut v.m);

    assert_eq!(v.left_out(2).await, [v.x.id]);
}

// Version 1 isn't there. The Owner signed version 2 and wrapped it to M, P and X, which may only have passed it on. What
// anyone else wrapped after it let that person in.
#[tokio::test]
async fn with_the_version_below_missing_only_a_wrap_by_someone_else_counts() {
    let mut v = Vault::new();
    let carried = [(&v.owner, 1), (&v.m, 1), (&v.p, 1), (&v.x, 1)];
    v.objects = version(2, Start::Next, &key(), Some(&key()), (&v.owner, 1), &carried);
    assert_eq!(v.left_out(2).await, [v.m.id, v.p.id, v.x.id]);

    let mut v = Vault::new();
    let carried = [(&v.owner, 1), (&v.c, 1), (&v.m, 1)];
    v.objects = version(2, Start::Next, &key(), Some(&key()), (&v.c, 1), &carried);
    v.objects.push(wrap(2, &key(), (&v.owner, 1), (&v.x, 1)));
    v.objects.push(wrap(2, &key(), (&v.x, 1), (&v.y, 1)));
    v.objects.push(wrap(2, &key(), (&v.m, 1), (&v.p, 1)));
    assert_eq!(v.left_out(2).await, [v.c.id, v.m.id, v.p.id]);
}

// The computer C lost may have started the key and confirmed everyone.
#[tokio::test]
async fn whoever_started_the_key_counts_only_with_the_keys_they_have() {
    let mut v = Vault::new().started();
    moved(&mut v.c);
    assert_eq!(v.left_out(1).await, [v.c.id, v.m.id, v.p.id]);

    v.objects.push(wrap(1, &key(), (&v.owner, 1), (&v.x, 1)));
    assert_eq!(v.left_out(1).await, [v.c.id, v.m.id, v.p.id]);
}

#[tokio::test]
async fn a_holder_whose_wrap_is_missing_is_left_out() {
    let v = Vault::new().started();
    assert_eq!(v.left_out_with(1, &[&v.x]).await, [v.x.id]);
}

// C started the key, let M in and lost a computer since. M let X in and signed version 2, and the Owner took it on M's
// words.
fn taken_on_the_words_of_m() -> Vault {
    let mut v = Vault::new();
    v.objects = version(1, Start::Over, &key(), None, (&v.c, 1), &[(&v.c, 1), (&v.m, 1)]);
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    let second = version(2, Start::Next, &key(), Some(&key()), (&v.m, 1), &[(&v.m, 1), (&v.x, 1)]);
    v.objects.extend(second);
    v.objects.push(wrap(2, &key(), (&v.m, 1), (&v.owner, 1)));
    moved(&mut v.c);
    v
}

#[tokio::test]
async fn whoever_signed_a_version_and_was_compared_stays_with_those_they_let_in() {
    let mut v = taken_on_the_words_of_m();
    assert_eq!(v.left_out(2).await, [v.m.id, v.x.id]);

    v.compared = vec![v.m.id];
    assert!(v.left_out(2).await.is_empty());

    v.alerts = vec![v.m.id];
    assert_eq!(v.left_out(2).await, [v.m.id, v.x.id]);
}

// X signed nothing, so comparing X says who they are and not that they were let in.
#[tokio::test]
async fn whoever_was_compared_and_signed_no_version_does_not_count() {
    let mut v = taken_on_the_words_of_m();
    v.compared = vec![v.x.id];

    assert_eq!(v.left_out(2).await, [v.m.id, v.x.id]);
}

#[tokio::test]
async fn a_comparison_counts_only_for_the_keys_a_version_was_signed_with() {
    let mut lost = taken_on_the_words_of_m();
    lost.compared = vec![lost.m.id];
    moved(&mut lost.m);
    assert_eq!(lost.left_out(2).await, [lost.m.id, lost.x.id]);

    for endorsed in [true, false] {
        let mut other = taken_on_the_words_of_m();
        other.compared = vec![other.m.id];
        other.m.change_ik(2, endorsed);
        assert_eq!(other.left_out(2).await, [other.m.id, other.x.id], "endorsed {endorsed}");
    }
}

// C lost every computer and the recovery key. That is no rotation, and whoever they let in stays.
#[tokio::test]
async fn a_reset_leaves_nobody_out() {
    let mut v = Vault::new().started();
    v.objects.push(wrap(1, &key(), (&v.m, 1), (&v.x, 1)));
    v.c.change_ik(2, false);
    v.m.change_ik(2, false);

    assert!(v.left_out(1).await.is_empty());
}
