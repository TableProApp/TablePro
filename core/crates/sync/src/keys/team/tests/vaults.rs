// Whose version a device new to a vault takes (0163): one that goes back to a version its creator or its Owner signed
// under the key pinned for them, through holders only.

use std::collections::BTreeSet;

use tablepro_keys::KeysError;
use tablepro_keys::body::KeyObject;
use tablepro_keys::cert::AccountCertificate;
use tablepro_keys::encoding::AccountId;
use tablepro_keys::keys::{Ed25519Seed, ScopeKey};
use tablepro_keys::scope_key::Start;

use super::rules::key;
use super::{Account, TestFacts, book, insert_all, origin, v, version, wrap};
use crate::keys::team::book::{Founders, Joining, Newcomers, TeamBook, TeamEvent};
use crate::keys::team::facts::Certificate;

struct Vault {
    creator: Account,
    owner: Account,
    admin: Account,
    me: Account,
    // An account the server made up.
    made_up: Account,
    facts: TestFacts,
    one: ScopeKey,
}

fn vault() -> Vault {
    let [creator, owner, admin, me, made_up] = [1, 2, 3, 4, 5].map(|id| Account::generated(id, 1));
    let mut facts = TestFacts::default();
    for account in [&creator, &owner, &admin, &me, &made_up] {
        facts.know(account, 1);
    }
    Vault {
        creator,
        owner,
        admin,
        me,
        made_up,
        facts,
        one: key(),
    }
}

impl Vault {
    fn people(&self) -> BTreeSet<AccountId> {
        [&self.creator, &self.owner, &self.admin, &self.me]
            .map(|account| account.id)
            .into()
    }

    fn compare(&mut self, account: &Account) {
        self.facts.pins.get_mut(&account.id).unwrap().compared = true;
    }

    fn named(&self) -> Founders {
        Founders::Named {
            creator: Some(self.creator.id),
            owner: self.owner.id,
            people: self.people(),
        }
    }

    fn owner_alone(&self) -> Founders {
        Founders::Named {
            creator: None,
            owner: self.owner.id,
            people: self.people(),
        }
    }

    fn first(&self, signer: (&Account, u32), to: &[(&Account, u32)]) -> Vec<KeyObject> {
        version(1, Start::Over, &self.one, None, signer, to)
    }

    async fn read(&mut self, founders: Founders, objects: &[KeyObject]) -> (TeamBook, Joining) {
        let mut team = book(&self.me, None).founded_by(founders);
        insert_all(&mut team, objects);
        let joining = team.joining(&mut self.facts).await.unwrap();
        let progress = team.advance(&mut self.facts).await.unwrap();
        let joined = progress
            .events
            .iter()
            .any(|event| matches!(event, TeamEvent::Joined { .. }));
        assert_eq!(joined, matches!(joining, Joining::Takes(..)), "{joining:?}");
        (team, joining)
    }

    // A key change of `account` at `av` 2 that came before this device met it: the pin is at the new key, and the old
    // one is on the replaced list.
    fn met_after_a_change(&mut self, account: &Account) {
        self.facts.know(account, 2);
        self.facts.certificates.insert(
            (account.id, v(1)),
            Certificate::Retired(account.certificates[&1].clone()),
        );
    }
}

#[tokio::test]
async fn a_version_that_goes_back_to_the_creator_or_the_owner_through_holders_is_taken() {
    let mut t = vault();
    let (creator, owner, admin, me) = (t.creator.clone(), t.owner.clone(), t.admin.clone(), t.me.clone());
    let mut later = t.first((&creator, 1), &[(&creator, 1), (&owner, 1)]);
    later.push(wrap(1, &t.one, (&owner, 1), (&admin, 1)));
    later.extend(version(
        2,
        Start::Next,
        &key(),
        Some(&t.one),
        (&admin, 1),
        &[(&admin, 1), (&owner, 1), (&me, 1)],
    ));
    let by_owner = t.first((&owner, 1), &[(&owner, 1), (&me, 1)]);
    let by_creator = t.first((&creator, 1), &[(&creator, 1), (&me, 1)]);

    for (founders, objects, taken) in [
        (t.named(), &later, 2),
        (t.named(), &by_creator, 1),
        (t.named(), &by_owner, 1),
        (t.owner_alone(), &by_owner, 1),
    ] {
        let (team, _) = t.read(founders, objects).await;

        assert_eq!(team.row().map(|row| row.version), Some(v(taken)));
    }
}

#[tokio::test]
async fn a_version_neither_the_creator_nor_the_owner_stands_behind_is_refused() {
    let mut t = vault();
    let (creator, admin, me, made_up) = (t.creator.clone(), t.admin.clone(), t.me.clone(), t.made_up.clone());
    let by_made_up = t.first((&made_up, 1), &[(&made_up, 1), (&me, 1)]);
    // The creator's own version 1, then a version from someone it was never wrapped to.
    let mut by_no_holder = t.first((&creator, 1), &[(&creator, 1)]);
    by_no_holder.extend(version(
        2,
        Start::Next,
        &key(),
        Some(&t.one),
        (&admin, 1),
        &[(&admin, 1), (&me, 1)],
    ));
    // The creator's version 1, wrapped to this account by someone who doesn't hold it.
    let mut wrapped_by_no_holder = t.first((&creator, 1), &[(&creator, 1)]);
    wrapped_by_no_holder.push(wrap(1, &t.one, (&made_up, 1), (&me, 1)));

    for objects in [&by_made_up, &by_no_holder, &wrapped_by_no_holder] {
        let mut team = book(&me, None).founded_by(t.named());
        insert_all(&mut team, objects);
        let progress = team.advance(&mut t.facts).await.unwrap();

        assert!(team.row().is_none());
        assert!(
            progress
                .refused
                .iter()
                .any(|refused| refused.error == KeysError::NotHolder)
        );
        assert_eq!(team.joining(&mut t.facts).await.unwrap(), Joining::Unfounded);
    }
    // A team without vaults still takes the version it was confirmed with.
    let (_, joining) = t.read(Founders::Anyone, &by_made_up).await;
    assert!(matches!(joining, Joining::Takes(..)));
}

#[tokio::test]
async fn once_the_creator_is_gone_only_a_version_of_the_owner_counts() {
    let mut t = vault();
    let (creator, owner, me) = (t.creator.clone(), t.owner.clone(), t.me.clone());
    let mut objects = t.first((&creator, 1), &[(&creator, 1), (&owner, 1), (&me, 1)]);

    let (_, joining) = t.read(t.owner_alone(), &objects).await;
    assert_eq!(joining, Joining::Unfounded);

    objects.extend(version(
        2,
        Start::Next,
        &key(),
        Some(&t.one),
        (&owner, 1),
        &[(&owner, 1), (&me, 1)],
    ));
    let (team, _) = t.read(t.owner_alone(), &objects).await;
    assert_eq!(team.row().map(|row| row.version), Some(v(2)));
}

// The server shows a key of its own as the creator's at `av` 1 and the creator's real one at `av` 2. The real key pins,
// and what the other one signed goes nowhere. An endorsement the server adds doesn't help it: anyone can say that a key
// comes after theirs.
#[tokio::test]
async fn a_key_from_before_the_pinned_one_founds_no_vault() {
    for endorsed in [false, true] {
        let mut t = vault();
        let mut creator = t.creator.clone();
        creator.change_ik(2, endorsed);
        let me = t.me.clone();
        t.met_after_a_change(&creator);

        let objects = t.first((&creator, 1), &[(&creator, 1), (&me, 1)]);
        let (_, joining) = t.read(t.named(), &objects).await;
        assert_eq!(joining, Joining::Unfounded, "endorsed {endorsed}");

        let mut objects = objects;
        objects.extend(version(
            2,
            Start::Next,
            &key(),
            Some(&t.one),
            (&creator, 2),
            &[(&creator, 2), (&me, 1)],
        ));
        let (team, _) = t.read(t.named(), &objects).await;
        assert_eq!(team.row().map(|row| row.version), Some(v(2)), "endorsed {endorsed}");
    }
}

// The new key's own signature covers that its certificate replaces another, not which one, so the server can put its own
// endorsement on a real replace.
#[tokio::test]
async fn an_endorsement_can_be_swapped_for_another_key_s() {
    let mut creator = Account::generated(1, 1);
    creator.change_ik(2, true);
    let theirs = Ed25519Seed::generate().unwrap();
    let real = creator.certificates[&2].clone();
    let message = tablepro_keys::cert::replace_message(&origin(), creator.id, v(2), &real.ik).unwrap();
    let swapped = AccountCertificate {
        replace_sig: Some(theirs.sign(&message).unwrap()),
        ..real
    };

    assert!(swapped.ik_change(&origin(), &theirs.public().unwrap()).is_ok());
}

#[tokio::test]
async fn a_vault_waits_for_its_maker_and_for_the_person_who_has_a_key_change_to_accept() {
    let mut t = vault();
    let (creator, me) = (t.creator.clone(), t.me.clone());
    let objects = t.first((&creator, 1), &[(&creator, 1), (&me, 1)]);

    let (_, joining) = t.read(Founders::Unread, &objects).await;
    assert_eq!(joining, Joining::Waits);

    t.facts.alert(&creator, 1);
    let (_, joining) = t.read(t.named(), &objects).await;
    assert_eq!(joining, Joining::Alert(creator.id));

    let (_, joining) = t.read(t.named(), &t.first((&creator, 1), &[(&creator, 1)])).await;
    assert_eq!(joining, Joining::Unwrapped);
}

// Only the Owner may take a key on words they compared, and only from one of the vault's people now. A creator who was
// given the key changes nothing: their app may refuse it as the Owner's does.
#[tokio::test]
async fn the_owner_alone_takes_a_version_of_someone_they_compared() {
    let mut t = vault();
    let (creator, admin, owner, me) = (t.creator.clone(), t.admin.clone(), t.owner.clone(), t.me.clone());
    let mut objects = t.first((&admin, 1), &[(&admin, 1), (&owner, 1), (&me, 1)]);
    let (gone, named) = (t.owner_alone(), t.named());
    let without_admin = Founders::Named {
        creator: None,
        owner: owner.id,
        people: BTreeSet::from([owner.id, me.id]),
    };
    t.compare(&admin);
    assert_eq!(t.read(gone.clone(), &objects).await.1, Joining::Unfounded);

    t.me = owner.clone();
    assert_eq!(t.read(without_admin, &objects).await.1, Joining::Unfounded);
    let (team, _) = t.read(gone, &objects).await;
    assert_eq!(team.row().map(|row| row.version), Some(v(1)));
    assert_eq!(team.newcomers(&mut t.facts).await.unwrap(), Newcomers::Closed);

    objects.push(wrap(1, &t.one, (&admin, 1), (&creator, 1)));
    let (team, _) = t.read(named, &objects).await;
    assert_eq!(team.row().map(|row| row.version), Some(v(1)));
}

// Whoever only received the key signed nothing to compare, nor did someone under a key they left.
#[tokio::test]
async fn only_a_signer_under_the_pinned_key_can_be_compared() {
    let mut t = vault();
    let (creator, admin, owner) = (t.creator.clone(), t.admin.clone(), t.owner.clone());
    let objects = t.first((&creator, 1), &[(&creator, 1), (&admin, 1), (&owner, 1)]);
    t.me = owner.clone();
    let (team, _) = t.read(t.owner_alone(), &objects).await;

    let left = BTreeSet::from([admin.id, owner.id]);
    let among = |people: &BTreeSet<AccountId>| {
        let people = people.clone();
        move |account: &AccountId| people.contains(account)
    };
    assert_eq!(team.comparable(among(&left), &mut t.facts).await.unwrap(), None);
    let everyone = t.people();
    assert_eq!(
        team.comparable(among(&everyone), &mut t.facts).await.unwrap(),
        Some(creator.id)
    );

    let mut replaced = creator.clone();
    replaced.change_ik(2, true);
    t.met_after_a_change(&replaced);
    assert_eq!(team.comparable(among(&everyone), &mut t.facts).await.unwrap(), None);
}

// An alert is this person's to settle, and closes nothing: only a key nobody new could check is changed for it.
#[tokio::test]
async fn a_founder_s_open_alert_waits_for_the_person_and_closes_nothing() {
    let mut t = vault();
    let (creator, me) = (t.creator.clone(), t.me.clone());
    let objects = t.first((&creator, 1), &[(&creator, 1), (&me, 1)]);
    let (team, _) = t.read(t.named(), &objects).await;
    assert_eq!(team.newcomers(&mut t.facts).await.unwrap(), Newcomers::Open);

    t.facts.alert(&creator, 1);

    assert_eq!(
        team.newcomers(&mut t.facts).await.unwrap(),
        Newcomers::Alert(creator.id)
    );
}

// The other founder's version opens the vault whatever this person has yet to settle.
#[tokio::test]
async fn an_alert_on_one_founder_leaves_the_other_s_version_open() {
    let mut t = vault();
    let (creator, owner, me) = (t.creator.clone(), t.owner.clone(), t.me.clone());
    let mut objects = t.first((&creator, 1), &[(&creator, 1), (&owner, 1), (&me, 1)]);
    objects.extend(version(
        2,
        Start::Next,
        &key(),
        Some(&t.one),
        (&owner, 1),
        &[(&creator, 1), (&owner, 1), (&me, 1)],
    ));
    let (team, _) = t.read(t.named(), &objects).await;

    t.facts.alert(&creator, 1);
    assert_eq!(team.newcomers(&mut t.facts).await.unwrap(), Newcomers::Open);
    t.facts.alert(&owner, 1);
    assert!(matches!(
        team.newcomers(&mut t.facts).await.unwrap(),
        Newcomers::Alert(_)
    ));
}

// Someone who reset their keys holds the version no more, and the Owner still takes it from whoever they compared.
#[tokio::test]
async fn whoever_reset_their_keys_no_longer_counts_as_a_holder() {
    let mut t = vault();
    let (creator, admin, owner) = (t.creator.clone(), t.admin.clone(), t.owner.clone());
    let objects = t.first((&admin, 1), &[(&admin, 1), (&creator, 1), (&owner, 1)]);
    t.me = owner.clone();
    t.compare(&admin);
    let (team, joining) = t.read(t.named(), &objects).await;
    assert!(team.row().is_some(), "{joining:?}");
    let holders = team.may_have_newest(&mut t.facts).await.unwrap().unwrap();
    assert_eq!(holders, BTreeSet::from([creator.id, admin.id, owner.id]));

    let mut reset = creator.clone();
    reset.change_ik(2, false);
    t.met_after_a_change(&reset);

    let (team, joining) = t.read(t.named(), &objects).await;
    assert!(team.row().is_some(), "{joining:?}");
    let holders = team.may_have_newest(&mut t.facts).await.unwrap().unwrap();
    assert_eq!(holders, BTreeSet::from([admin.id, owner.id]));
}
