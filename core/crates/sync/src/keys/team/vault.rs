// The first key of a vault besides its team's first one (0163): who may start it, which device does, what it waits for,
// and what the vault's row says meanwhile.

use std::collections::BTreeSet;

use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version};
use tablepro_keys::keys::ScopeKey;
use tablepro_keys::scope_key::Start;
use tablepro_keys::trust::PinHow;

use super::book::{Founders, Joining, Newcomers, TeamBook};
use super::build::{self, NewVersion};
use super::facts::TeamFacts;
use super::service_facts::{FactsCache, ServiceFacts};
use super::write::{holders_of, rejected, team_row};
use super::{roster, secrets};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{Roster, ShownAs, VaultKey, VaultKeyElse, VaultKeyEnd, VaultKeyWait, VaultMaker};
use crate::api::scopes::{Role, TeamMember};
use crate::api::state::{KeyVersionState, Row, RowKey, StateTxn, VaultRequestRow};
use crate::api::transport::RejectedCode;
use crate::keys::KeyService;

// Whose version 1 the server takes: the maker's while they manage the vault, the Owner's otherwise. None until the
// device read both.
fn starter(roster: &Roster) -> Option<AccountId> {
    if matches!(roster.vault()?, VaultMaker::Unread) {
        return None;
    }
    match roster.creator() {
        Some(creator) => Some(creator.account),
        None => roster.owner(),
    }
}

fn founders(roster: &Roster) -> BTreeSet<AccountId> {
    roster
        .creator()
        .map(|creator| creator.account)
        .into_iter()
        .chain(roster.owner())
        .collect()
}

fn people_of(roster: &Roster) -> BTreeSet<AccountId> {
    roster.members.iter().map(|member| member.account).collect()
}

impl KeyService {
    // The vault's key goes back to no key of its creator or Owner that someone new would pin (0163). When this account
    // is one of the two, it changes the key once, and its own signature ends the wait for everyone. An Admin does it when
    // nobody in the vault signed a version it follows from, which leaves the Owner someone to compare. A member who may
    // hold the key without a proof keeps it waiting, since a rotation would leave them out, and so does an open alert the
    // answer hangs on.
    pub(super) async fn founds_anew(&self, vault: TeamId, roster: &Roster) -> Result<bool, SyncError> {
        let founds = founders(roster).contains(&self.account());
        if !founds && !roster.role.is_some_and(Role::manages_keys) {
            return Ok(false);
        }
        {
            let mut txn = self.begin().await?;
            let book = self.load_team(&mut *txn, vault).await?;
            let mut cache = FactsCache::default();
            let mut facts = ServiceFacts {
                service: self,
                txn: &mut *txn,
                scope: ScopeName::Team(vault),
                cache: &mut cache,
            };
            if book.newcomers(&mut facts).await? != Newcomers::Closed {
                return Ok(false);
            }
            let people = people_of(roster);
            if !founds
                && book
                    .comparable(|account| people.contains(account), &mut facts)
                    .await?
                    .is_some()
            {
                return Ok(false);
            }
        }
        Ok(!self.awaits_proof(vault, &[]).await?)
    }

    // What a scope is, as a scopes body said it. One no body listed yet, as after an older app wrote the file, is unknown.
    async fn what_is(&self, txn: &mut dyn StateTxn, scope: TeamId) -> Result<ScopeIs, SyncError> {
        let row = match txn.get(&RowKey::TeamScope(ScopeName::Team(scope))).await? {
            Some(Row::TeamScope(row)) => Some(row),
            _ => None,
        };
        let roster = self.rosters().get(scope);
        Ok(match (row, roster) {
            (Some(row), _) if row.is_vault() => ScopeIs::Vault,
            (_, Some(roster)) if roster.vault().is_some() => ScopeIs::Vault,
            (None, None) => ScopeIs::Unknown,
            _ => ScopeIs::First,
        })
    }

    pub(super) async fn founders_of(&self, txn: &mut dyn StateTxn, vault: TeamId) -> Result<Founders, SyncError> {
        match self.what_is(&mut *txn, vault).await? {
            ScopeIs::Vault => {}
            ScopeIs::First => return Ok(Founders::Anyone),
            ScopeIs::Unknown => return Ok(Founders::Unread),
        }
        // One no longer listed keeps the roster of when it was.
        let left = matches!(
            txn.get(&RowKey::Scope(ScopeName::Team(vault))).await?,
            Some(Row::Scope(row)) if row.role.is_none()
        );
        let Some(roster) = self.current_roster(txn, vault).await?.filter(|_| !left) else {
            return Ok(Founders::Unread);
        };
        let (Some(VaultMaker::Gone | VaultMaker::Account(_)), Some(owner)) = (roster.vault(), roster.owner()) else {
            return Ok(Founders::Unread);
        };
        Ok(Founders::Named {
            creator: roster.creator().map(|creator| creator.account),
            owner,
            people: people_of(&roster),
        })
    }

    // Until this device holds a version it asks again each pass: a maker who left leaves only the Owner's version. Once
    // it holds one, the row still says whether someone new could open the vault.
    pub(super) async fn needs_maker(&self, vault: TeamId) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        let key = RowKey::KeyVersion(ScopeName::Team(vault), KeyPurpose::Team);
        let joined = txn.get(&key).await?.is_some();
        let read = self
            .current_roster(&mut *txn, vault)
            .await?
            .is_some_and(|roster| roster.vault() != Some(VaultMaker::Unread));
        Ok(!joined || !read)
    }

    async fn requested(&self, txn: &mut dyn StateTxn, vault: TeamId) -> Result<Option<VaultRequestRow>, SyncError> {
        Ok(match txn.get(&RowKey::VaultRequest(vault)).await? {
            Some(Row::VaultRequest(row)) => Some(row),
            _ => None,
        })
    }

    // Also before a pass read the vault, whose row then says no more than `Reading`.
    pub(super) async fn key_requested(&self, vault: TeamId) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        Ok(self.requested(&mut *txn, vault).await?.is_some())
    }

    async fn drop_request(&self, mut txn: Box<dyn StateTxn>, vault: TeamId) -> Result<(), SyncError> {
        txn.delete(&RowKey::VaultRequest(vault)).await?;
        txn.commit().await?;
        self.owners_shown().remove(&vault);
        Ok(())
    }

    pub(super) async fn request_key(&self, vault: TeamId, owner: Option<ShownAs>) -> Result<VaultKey, SyncError> {
        let mut txn = self.begin().await?;
        self.acting(&mut *txn).await?;
        let book = self.load_team(&mut *txn, vault).await?;
        if book.row().is_some() || book.versions().next().is_some() {
            return Err(SyncError::NotAllowed {
                what: "start the key of a vault that has one",
            });
        }
        if let Some(roster) = self.current_roster(&mut *txn, vault).await? {
            if roster.vault().is_none() {
                return Err(SyncError::NotAllowed {
                    what: "ask for the key of a team's first vault",
                });
            }
            if starter(&roster).is_some_and(|account| account != self.account()) {
                // The creator may have left since, which makes it the Owner's to start.
                self.hooks().pass_soon();
                return Err(rejected(RejectedCode::Role));
            }
        }
        // The vault's own scope may not be read yet, just after it was made; every scope is in the account's epoch.
        let epoch = self
            .scope_row(&mut *txn, ScopeName::Personal)
            .await?
            .epoch
            .ok_or(SyncError::TeamNotRead { what: "epoch" })?;
        txn.put(Row::VaultRequest(VaultRequestRow { vault, epoch })).await?;
        txn.commit().await?;
        match owner {
            Some(shown) => self.owners_shown().insert(vault, shown),
            None => self.owners_shown().remove(&vault),
        };
        self.start_requested(vault).await?;
        self.hooks().pass_soon();
        Ok(self.vault_status(vault).await?.unwrap_or(VaultKey::Reading))
    }

    // Whether the vault's Owner takes the key too. Only words the person compared let it go to a key the server showed
    // (0163), and only under the name the app showed for the Owner, since the server says who that is (0160).
    async fn owner_key(
        &self,
        facts: &mut ServiceFacts<'_>,
        vault: TeamId,
        roster: &Roster,
    ) -> Result<OwnerKey, SyncError> {
        let Some(owner) = roster.owner() else {
            return Ok(OwnerKey::Waits(VaultKeyWait::OwnerUnknown));
        };
        if owner == self.account() {
            return Ok(OwnerKey::Nobody);
        }
        let pin = self.pin(&mut *facts.txn, owner).await?;
        if facts.chain_newest(owner).await?.is_none() {
            // A pin says they have keys, whatever the server left out.
            return Ok(match pin {
                Some(_) => OwnerKey::Waits(VaultKeyWait::OwnerKeys { owner }),
                None => OwnerKey::Nobody,
            });
        }
        if pin.as_ref().is_some_and(|pin| pin.alert) {
            return Ok(OwnerKey::Waits(if self.words_differed(&mut *facts.txn, owner).await? {
                VaultKeyWait::OwnerWordsDiffer { owner }
            } else {
                VaultKeyWait::OwnerKeysChanged { owner }
            }));
        }
        let shown = self.owners_shown().get(&vault).cloned();
        if shown.as_ref().is_some_and(|shown| !shown.names_someone()) {
            return Ok(OwnerKey::Waits(VaultKeyWait::OwnerUnknown));
        }
        let Some(shown) = shown.filter(|_| pin.is_some_and(|pin| pin.how == PinHow::Compared)) else {
            return Ok(OwnerKey::Waits(VaultKeyWait::CompareOwner { owner }));
        };
        Ok(
            if self.compared_under_another_name(&mut *facts.txn, owner, &shown).await? {
                OwnerKey::Waits(VaultKeyWait::CompareOwner { owner })
            } else {
                OwnerKey::Goes(owner)
            },
        )
    }

    // Version 1 of a vault this device was asked for, once the person compared its Owner's words. The server says when
    // the Owner has keys the vault lacks a certificate of, and the set goes up again in a later pass.
    pub(super) async fn start_requested(&self, vault: TeamId) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        let Some(request) = self.requested(&mut *txn, vault).await? else {
            return Ok(());
        };
        let Some(roster) = self.current_roster(&mut *txn, vault).await? else {
            return Ok(());
        };
        let book = self.load_team(&mut *txn, vault).await?;
        let Some(starter) = starter(&roster) else {
            return Ok(());
        };
        if roster.epoch() != Some(request.epoch)
            || starter != self.account()
            || book.row().is_some()
            || book.versions().next().is_some()
        {
            return self.drop_request(txn, vault).await;
        }
        let own = self.acting(&mut *txn).await?;
        self.check_team_suite(&mut *txn, vault, &[]).await?;
        let certificate = self
            .certificate_at(&mut *txn, ScopeName::Personal, self.account(), own.av)
            .await?
            .ok_or(SyncError::NotAllowed {
                what: "start a vault's key before this account's certificate is held",
            })?;
        let mut recipients = vec![certificate];
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(vault),
            cache: &mut cache,
        };
        if let Some(owner) = roster.owner().filter(|owner| *owner != self.account())
            && let Some(newest) = facts.chain_newest(owner).await?
        {
            facts.offer(&newest).await?;
        }
        match self.owner_key(&mut facts, vault, &roster).await? {
            OwnerKey::Goes(owner) => {
                let certificate =
                    roster::current_certificate(&mut facts, owner)
                        .await?
                        .ok_or(SyncError::NotAllowed {
                            what: "wrap a vault's key to an Owner whose newest certificate is not in it",
                        })?;
                recipients.push(certificate);
            }
            OwnerKey::Nobody => {}
            OwnerKey::Waits(_) => {
                // The offer may have pinned the Owner or opened the alert the person answers.
                txn.commit().await?;
                return Ok(());
            }
        }
        txn.commit().await?;
        // The server takes key objects after the plan ended too. The request stays for when it is back.
        if !roster.writable() {
            return Ok(());
        }
        let key = ScopeKey::generate()?;
        let plan = NewVersion {
            team: vault,
            version: Version::FIRST,
            start: Start::Over,
            scope_key: &key,
            previous: None,
            recipients: &recipients,
        };
        let (record, objects) = build::version_objects(self.origin(), &plan, &self.signer(&own))?;
        match self.push_team_set(vault, &objects).await {
            Ok(mut txn) => {
                let row = team_row(
                    vault,
                    Version::FIRST,
                    record.digest(self.origin())?,
                    holders_of(&recipients),
                );
                self.put_team_row(&mut *txn, None, &row).await?;
                self.drop_request(txn, vault).await
            }
            Err(SyncError::Rejected {
                code: RejectedCode::KeyDependency,
            }) => Ok(()),
            // Someone else's to start, or started: this device waits to be confirmed like anyone else.
            Err(SyncError::Rejected {
                code: RejectedCode::Role | RejectedCode::CreateOnly,
            }) => self.drop_request(self.begin().await?, vault).await,
            Err(other) => Err(other),
        }
    }

    // The key objects came before the device knew whether this is a vault and who made it, so its join is judged once the
    // roster says.
    pub(super) async fn judge_unjoined(&self, vault: TeamId) -> Result<(), SyncError> {
        if self.is_rebuilding() {
            return Ok(());
        }
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, vault).await?;
        if book.row().is_some()
            || book.versions().next().is_none()
            || self.founders_of(&mut *txn, vault).await? == Founders::Unread
        {
            return Ok(());
        }
        let judged = self.judge_team(&mut *txn, vault).await?;
        txn.commit().await?;
        // What the pull held back until then opens in the next pass.
        if judged.joined() {
            self.hooks().pass_soon();
        }
        self.tell_judged(&judged).await
    }

    // Whether this device wraps the key to someone put in this vault once it reads them there. What it stored about who
    // has the key doesn't count: another Admin may have taken them out and changed it since.
    // The name counts here, where the person picked them: the pass that hands the key on has none.
    pub(super) async fn note_added(
        &self,
        vault: TeamId,
        account: AccountId,
        shown_as: &ShownAs,
    ) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        let renamed = self
            .compared_under_another_name(txn.as_mut(), account, shown_as)
            .await?;
        drop(txn);
        if renamed {
            self.added().remove(&(vault, account));
        }
        let follows = !renamed && self.hands_on(vault).await? && self.wraps_unasked(vault, account).await?;
        if follows {
            self.added().insert((vault, account));
        }
        Ok(follows)
    }

    // Whether this device has the key to give, or starts it, and someone new would take it from here.
    async fn hands_on(&self, vault: TeamId) -> Result<bool, SyncError> {
        if self.key_requested(vault).await? {
            return Ok(true);
        }
        match self.vault_status(vault).await? {
            Some(VaultKey::Held { newcomers_wait: None }) => return Ok(true),
            // This device's next pass changes the key, for them too.
            Some(VaultKey::Held {
                newcomers_wait: Some(VaultKeyEnd::Opens { people }),
            }) => return Ok(people.contains(&self.account())),
            Some(_) => return Ok(false),
            None => {}
        }
        // A team's first vault, which has no such row.
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, vault).await?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(vault),
            cache: &mut cache,
        };
        Ok(book.row().is_some_and(|row| row.state == KeyVersionState::Ok)
            && book.held_behind_key_change(&mut facts).await?.is_none()
            && book.own_holds(&mut facts).await?
            && !secrets::out_of_reach(self, &book, &mut facts).await?)
    }

    // Only on a comparison that still stands. While members are unproven a confirmation says the person knows them, so it
    // has to be the person's own (0108).
    async fn wraps_unasked(&self, vault: TeamId, account: AccountId) -> Result<bool, SyncError> {
        if self.awaits_proof(vault, &[]).await? {
            return Ok(false);
        }
        let mut txn = self.begin().await?;
        if self.owes_rotation(&mut *txn, vault).await? {
            return Ok(false);
        }
        Ok(self
            .pin(&mut *txn, account)
            .await?
            .is_some_and(|pin| pin.how == PinHow::Compared && !pin.alert))
    }

    // Each person put in this vault since the last roster gets its key, if their comparison still stands. A failure
    // leaves them to the row's Confirm, but for one the next pass can get past.
    pub(super) async fn confirm_added(&self, vault: TeamId, roster: &Roster) -> Result<(), SyncError> {
        let added: Vec<AccountId> = self
            .added()
            .iter()
            .filter(|(team, account)| *team == vault && roster.members.iter().any(|member| member.account == *account))
            .map(|(_, account)| *account)
            .collect();
        if added.is_empty() || self.team_version(vault).await?.is_none() {
            return Ok(());
        }
        // They get the next version once the person took it.
        if self.held_behind_key_change(vault).await?.is_some() {
            return Ok(());
        }
        for account in added {
            let confirmed = if self.wraps_unasked(vault, account).await? {
                self.confirm(vault, account).await.map(|_| ())
            } else {
                Ok(())
            };
            match &confirmed {
                Err(SyncError::Transport(_)) => return confirmed,
                // This pass changes the key, and the next one wraps that.
                Err(SyncError::TeamKeyChangeFirst) => continue,
                _ => {}
            }
            self.added().remove(&(vault, account));
            if let Err(error) = confirmed {
                tracing::debug!(code = error.code(), "someone put in a vault waits to be confirmed");
            }
        }
        Ok(())
    }

    pub(super) async fn vault_status(&self, vault: TeamId) -> Result<Option<VaultKey>, SyncError> {
        let mut txn = self.begin().await?;
        let requested = self.requested(&mut *txn, vault).await?.is_some();
        let book = self.load_team(&mut *txn, vault).await?;
        if !requested {
            let left = matches!(
                txn.get(&RowKey::Scope(ScopeName::Team(vault))).await?,
                Some(Row::Scope(row)) if row.role.is_none()
            );
            match self.what_is(&mut *txn, vault).await? {
                ScopeIs::Vault if !left => {}
                ScopeIs::Unknown if !left && book.row().is_none() && book.versions().next().is_some() => {
                    return Ok(Some(VaultKey::Reading));
                }
                _ => return Ok(None),
            }
        }
        let roster = self.current_roster(&mut *txn, vault).await?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(vault),
            cache: &mut cache,
        };
        if let Some(row) = book.row() {
            if row.state != KeyVersionState::Ok {
                return Ok(Some(VaultKey::Stopped));
            }
            if row.holders.is_empty() {
                return Ok(Some(VaultKey::Reading));
            }
            // The next version is there, and an honest server takes nothing under this one any more.
            if let Some((account, _)) = book.held_behind_key_change(&mut facts).await? {
                return Ok(Some(self.on_alert(&mut *facts.txn, account).await?));
            }
            let holds = book.own_holds(&mut facts).await? && !secrets::out_of_reach(self, &book, &mut facts).await?;
            let Some(roster) = roster else {
                return Ok(Some(if holds {
                    VaultKey::Held { newcomers_wait: None }
                } else {
                    VaultKey::Reading
                }));
            };
            if !holds {
                return Ok(Some(unconfirmed(&book, &roster, &mut facts).await?));
            }
            let newcomers_wait = match book.newcomers(&mut facts).await? {
                Newcomers::Open => None,
                Newcomers::Alert(account) => Some(VaultKeyEnd::SettleAlert { account }),
                Newcomers::Closed => how_it_ends(&book, &roster, &mut facts).await?,
            };
            return Ok(Some(VaultKey::Held { newcomers_wait }));
        }
        let Some((roster, starter)) = roster.and_then(|roster| {
            let starter = starter(&roster)?;
            Some((roster, starter))
        }) else {
            return Ok(Some(VaultKey::Reading));
        };
        if book.versions().next().is_none() {
            if !requested || starter != self.account() {
                return Ok(Some(VaultKey::NoKey { by: starter }));
            }
            return Ok(Some(VaultKey::Starting {
                wait: match self.owner_key(&mut facts, vault, &roster).await? {
                    OwnerKey::Waits(wait) => wait,
                    OwnerKey::Goes(_) | OwnerKey::Nobody => VaultKeyWait::Pass,
                },
            }));
        }
        let status = match book.joining(&mut facts).await? {
            Joining::Unwrapped => unconfirmed(&book, &roster, &mut facts).await?,
            Joining::Alert(account) => self.on_alert(&mut *facts.txn, account).await?,
            Joining::Unfounded => match how_it_ends(&book, &roster, &mut facts).await? {
                Some(ends) => VaultKey::Refused { ends },
                None => VaultKey::Reading,
            },
            Joining::Waits | Joining::Takes(..) => VaultKey::Reading,
        };
        Ok(Some(status))
    }

    async fn on_alert(&self, txn: &mut dyn StateTxn, account: AccountId) -> Result<VaultKey, SyncError> {
        Ok(if self.words_differed(txn, account).await? {
            VaultKey::WordsDiffer { account }
        } else {
            VaultKey::KeysChanged { account }
        })
    }
}

enum OwnerKey {
    Goes(AccountId),
    // This account is the Owner, or the Owner never had keys.
    Nobody,
    Waits(VaultKeyWait),
}

enum ScopeIs {
    Vault,
    // A team's first vault, and any team of a server without vaults.
    First,
    Unknown,
}

// The vault's people who may have its newest key as far as this device can tell, itself only once it holds the key here:
// until then its app can change nothing.
struct Holding {
    everyone: BTreeSet<AccountId>,
    // Those of the vault's people who may confirm someone and sign the next version at any time.
    managers: Vec<AccountId>,
    // The others among its people.
    rest: Vec<AccountId>,
    // Those of `everyone` who used the key, who come first in the lists above.
    used: BTreeSet<AccountId>,
}

impl Holding {
    // None while a certificate is missing.
    async fn read(book: &TeamBook, roster: &Roster, facts: &mut dyn TeamFacts) -> Result<Option<Self>, SyncError> {
        let Some(everyone) = book.may_have_newest(facts).await? else {
            return Ok(None);
        };
        let mut used = BTreeSet::new();
        for account in &everyone {
            if *account == book.me() && book.row().is_some() || book.has_used(*account, facts).await? {
                used.insert(*account);
            }
        }
        let (managers, rest): (Vec<_>, Vec<_>) = roster
            .members
            .iter()
            .filter(|member| everyone.contains(&member.account))
            .filter(|member| member.account != book.me() || book.row().is_some())
            .partition(|member| member.role.manages_keys());
        let accounts = |members: Vec<&TeamMember>| {
            let mut accounts: Vec<AccountId> = members.into_iter().map(|member| member.account).collect();
            accounts.sort_by_key(|account| !used.contains(account));
            accounts
        };
        Ok(Some(Self {
            managers: accounts(managers),
            rest: accounts(rest),
            everyone,
            used,
        }))
    }
}

async fn unconfirmed(book: &TeamBook, roster: &Roster, facts: &mut dyn TeamFacts) -> Result<VaultKey, SyncError> {
    let Some(mut holding) = Holding::read(book, roster, facts).await? else {
        return Ok(VaultKey::Reading);
    };
    // The version's record may still count this account, whose keys no longer open it.
    holding.managers.retain(|account| *account != book.me());
    holding.rest.retain(|account| *account != book.me());
    let ends = if holding.managers.is_empty() {
        nobody_can(book, roster, &holding, facts).await?
    } else {
        VaultKeyEnd::Confirm {
            account: book.me(),
            by: holding.managers,
        }
    };
    Ok(VaultKey::Unconfirmed { ends })
}

// Who changes the key so that anyone can check it, or what the Owner does before their app can. None while a certificate
// is missing.
async fn how_it_ends(
    book: &TeamBook,
    roster: &Roster,
    facts: &mut dyn TeamFacts,
) -> Result<Option<VaultKeyEnd>, SyncError> {
    let (Some(owner), Some(holding)) = (roster.owner(), Holding::read(book, roster, facts).await?) else {
        return Ok(None);
    };
    let me = book.me();
    let others = people_of(roster);
    let compare = match book
        .comparable(|account| *account != owner && others.contains(account), facts)
        .await?
    {
        Some(with) if facts.pin(with).await?.is_some_and(|pin| pin.alert) => {
            Some(VaultKeyEnd::SettleAlert { account: with })
        }
        with => with.map(|with| VaultKeyEnd::Compare { with }),
    };
    // Another founder may have been given the key and refuse it too, so the Owner doesn't wait for their app.
    if me == owner && book.row().is_none() && compare.is_some() {
        return Ok(compare);
    }
    let mut people: Vec<AccountId> = Vec::new();
    for account in founders(roster) {
        // The Owner's own row says how they go on, and this device's app holds the key.
        if holding.managers.contains(&account) && (account == owner || holding.used.contains(&account)) {
            people.push(account);
        }
    }
    if people.contains(&me) {
        let unproven = roster::unproven_members(book.origin(), facts, roster, book, &[]).await?;
        if !unproven.is_empty() {
            people.retain(|account| *account != me);
            if people.is_empty() {
                return Ok(Some(VaultKeyEnd::ConfirmFirst { people: unproven }));
            }
        }
    }
    if !people.is_empty() {
        return Ok(Some(VaultKeyEnd::Opens { people }));
    }
    if !holding.everyone.contains(&owner) {
        let by = holding.managers.clone();
        return Ok(Some(if by.is_empty() {
            nobody_can(book, roster, &holding, facts).await?
        } else if owner != me && facts.chain(owner).await?.is_empty() {
            VaultKeyEnd::OwnerSetsUpKeys { owner, by }
        } else {
            VaultKeyEnd::Confirm { account: owner, by }
        }));
    }
    if compare.is_some() {
        return Ok(compare);
    }
    let mut people = holding.managers.clone();
    if roster.rotation_due {
        people.extend(&holding.rest);
    }
    people.retain(|account| *account != owner);
    if people.is_empty() {
        return Ok(Some(nobody_can(book, roster, &holding, facts).await?));
    }
    let otherwise = otherwise(book, roster, &holding, &people, facts).await?;
    Ok(Some(VaultKeyEnd::HolderSigns { people, otherwise }))
}

// Nobody in the vault who holds the key may confirm someone or sign the next one.
async fn nobody_can(
    book: &TeamBook,
    roster: &Roster,
    holding: &Holding,
    facts: &mut dyn TeamFacts,
) -> Result<VaultKeyEnd, SyncError> {
    if !holding.rest.is_empty() {
        let people = holding.rest.clone();
        let otherwise = otherwise(book, roster, holding, &people, facts).await?;
        return Ok(VaultKeyEnd::MakeAdmin { people, otherwise });
    }
    Ok(match holds_outside(book, roster, holding, facts).await? {
        Some(account) => VaultKeyEnd::AddBack { account },
        // Another computer of this account may have it.
        None if holding.everyone.contains(&book.me()) => VaultKeyEnd::HolderSigns {
            people: vec![book.me()],
            otherwise: if holding.used.contains(&book.me()) {
                VaultKeyElse::DeleteOnceRefused
            } else {
                VaultKeyElse::Delete
            },
        },
        None => VaultKeyEnd::KeyLost,
    })
}

// Someone out of the vault who may have its key. Whoever signed it comes first, since they can be compared at once, then
// whoever used it.
async fn holds_outside(
    book: &TeamBook,
    roster: &Roster,
    holding: &Holding,
    facts: &mut dyn TeamFacts,
) -> Result<Option<AccountId>, SyncError> {
    let inside = people_of(roster);
    let signed = book.comparable(|account| !inside.contains(account), facts).await?;
    let outside = |people: &BTreeSet<AccountId>| people.iter().copied().find(|account| !inside.contains(account));
    Ok(signed
        .filter(|account| holding.everyone.contains(account))
        .or_else(|| outside(&holding.used))
        .or_else(|| outside(&holding.everyone)))
}

// What the Owner does when nothing comes of `people`: their apps may refuse the key they were given, and so may one on a
// new computer.
async fn otherwise(
    book: &TeamBook,
    roster: &Roster,
    holding: &Holding,
    people: &[AccountId],
    facts: &mut dyn TeamFacts,
) -> Result<VaultKeyElse, SyncError> {
    Ok(match holds_outside(book, roster, holding, facts).await? {
        Some(account) => VaultKeyElse::AddBack { account },
        None if people
            .iter()
            .chain([&book.me()])
            .any(|account| holding.used.contains(account)) =>
        {
            VaultKeyElse::DeleteOnceRefused
        }
        None => VaultKeyElse::Delete,
    })
}
