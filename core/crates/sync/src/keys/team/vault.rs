// The first key of a vault besides its team's first one (0163): who may start it, which device does, what it waits for,
// and what the vault's row says meanwhile.

use std::collections::BTreeSet;

use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version};
use tablepro_keys::keys::ScopeKey;
use tablepro_keys::scope_key::Start;
use tablepro_keys::trust::PinHow;

use super::book::{Founders, Joining, TeamBook};
use super::build::{self, NewVersion};
use super::facts::TeamFacts;
use super::roster;
use super::service_facts::{FactsCache, ServiceFacts};
use super::write::{holders_of, rejected, team_row};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{Roster, VaultKey, VaultKeyEnd, VaultKeyWait, VaultMaker};
use crate::api::scopes::Role;
use crate::api::state::{Row, RowKey, StateTxn, VaultRequestRow};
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
    // hold the key without a proof keeps it waiting, since a rotation would leave them out.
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
            if book.opens_to_newcomers(&mut facts).await?
                || !founds && book.comparable(&people_of(roster), &mut facts).await?.is_some()
            {
                return Ok(false);
            }
        }
        Ok(!self.awaits_proof(vault, &[]).await?)
    }

    async fn is_vault(&self, txn: &mut dyn StateTxn, vault: TeamId) -> Result<bool, SyncError> {
        let scope = ScopeName::Team(vault);
        Ok(matches!(
            txn.get(&RowKey::TeamScope(scope)).await?,
            Some(Row::TeamScope(row)) if row.team.is_some_and(|team| team != vault)
        ))
    }

    // With neither the scopes row nor a roster, as after an older app wrote the file, it may be a vault: nothing is
    // joined before the server said.
    pub(super) async fn founders_of(&self, txn: &mut dyn StateTxn, vault: TeamId) -> Result<Founders, SyncError> {
        if !self.is_vault(&mut *txn, vault).await? {
            let told = txn.get(&RowKey::TeamScope(ScopeName::Team(vault))).await?.is_some()
                || self.rosters().get(vault).is_some();
            return Ok(if told { Founders::Anyone } else { Founders::Unread });
        }
        let Some(roster) = self.current_roster(txn, vault).await? else {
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

    async fn drop_request(&self, mut txn: Box<dyn StateTxn>, vault: TeamId) -> Result<(), SyncError> {
        txn.delete(&RowKey::VaultRequest(vault)).await?;
        txn.commit().await?;
        Ok(())
    }

    pub(super) async fn request_key(&self, vault: TeamId) -> Result<VaultKey, SyncError> {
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
        self.start_requested(vault).await?;
        self.hooks().pass_soon();
        Ok(self.vault_status(vault).await?.unwrap_or(VaultKey::Reading))
    }

    // What the key waits for before it is wrapped to the vault's Owner. Only words the person compared let it go to a
    // key the server showed (0163).
    async fn owner_wait(
        &self,
        facts: &mut ServiceFacts<'_>,
        owner: AccountId,
    ) -> Result<Option<VaultKeyWait>, SyncError> {
        if facts.chain_newest(owner).await?.is_none() {
            return Ok(Some(VaultKeyWait::OwnerKeys { owner }));
        }
        Ok(match self.pin(&mut *facts.txn, owner).await? {
            Some(pin) if pin.alert => Some(if self.words_differed(&mut *facts.txn, owner).await? {
                VaultKeyWait::OwnerWordsDiffer { owner }
            } else {
                VaultKeyWait::OwnerKeysChanged { owner }
            }),
            Some(pin) if pin.how == PinHow::Compared => None,
            _ => Some(VaultKeyWait::CompareOwner { owner }),
        })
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
        if let Some(owner) = roster.owner().filter(|owner| *owner != self.account()) {
            let mut cache = FactsCache::default();
            let mut facts = ServiceFacts {
                service: self,
                txn: &mut *txn,
                scope: ScopeName::Team(vault),
                cache: &mut cache,
            };
            if let Some(newest) = facts.chain_newest(owner).await? {
                facts.offer(&newest).await?;
            }
            match self.owner_wait(&mut facts, owner).await? {
                None => {
                    let certificate =
                        roster::current_certificate(&mut facts, owner)
                            .await?
                            .ok_or(SyncError::NotAllowed {
                                what: "wrap a vault's key to an Owner whose newest certificate is not in it",
                            })?;
                    recipients.push(certificate);
                }
                Some(VaultKeyWait::OwnerKeys { .. }) => {}
                Some(_) => {
                    // The offer may have pinned the Owner or opened the alert the person answers.
                    txn.commit().await?;
                    return Ok(());
                }
            }
        }
        txn.commit().await?;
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
        self.tell_judged(&judged).await
    }

    pub(super) async fn vault_status(&self, vault: TeamId) -> Result<Option<VaultKey>, SyncError> {
        let mut txn = self.begin().await?;
        let requested = self.requested(&mut *txn, vault).await?.is_some();
        if !requested && !self.is_vault(&mut *txn, vault).await? {
            return Ok(None);
        }
        let book = self.load_team(&mut *txn, vault).await?;
        let roster = self.current_roster(&mut *txn, vault).await?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(vault),
            cache: &mut cache,
        };
        if book.row().is_some() {
            let newcomers_wait = match (book.opens_to_newcomers(&mut facts).await?, &roster) {
                (false, Some(roster)) => how_it_ends(&book, roster, &mut facts).await?,
                _ => None,
            };
            return Ok(Some(VaultKey::Held { newcomers_wait }));
        }
        let Some((roster, starter)) = roster.and_then(|roster| {
            let starter = starter(&roster)?;
            Some((roster, starter))
        }) else {
            return Ok(Some(if requested {
                VaultKey::Starting {
                    wait: VaultKeyWait::Pass,
                }
            } else {
                VaultKey::Reading
            }));
        };
        if book.versions().next().is_none() {
            if !requested || starter != self.account() {
                return Ok(Some(VaultKey::NoKey { by: starter }));
            }
            let owner = roster.owner().filter(|owner| *owner != self.account());
            let wait = match owner {
                Some(owner) => self.owner_wait(&mut facts, owner).await?,
                None => None,
            };
            return Ok(Some(VaultKey::Starting {
                wait: wait.unwrap_or(VaultKeyWait::Pass),
            }));
        }
        let status = joining_status(&book, &roster, &mut facts).await?;
        Ok(Some(match status {
            VaultKey::KeysChanged { account } if self.words_differed(&mut *facts.txn, account).await? => {
                VaultKey::WordsDiffer { account }
            }
            status => status,
        }))
    }
}

// Who changes the key so that anyone can check it, or what the Owner does before their app can.
async fn how_it_ends(
    book: &TeamBook,
    roster: &Roster,
    facts: &mut dyn TeamFacts,
) -> Result<Option<VaultKeyEnd>, SyncError> {
    let (Some(owner), Some(newest)) = (roster.owner(), book.versions().last()) else {
        return Ok(None);
    };
    let me = book.me();
    let holders = book.newest_holders(facts).await?;
    // This account only once it holds the key here: until then its app can change nothing.
    let people: Vec<AccountId> = founders(roster)
        .into_iter()
        .filter(|account| holders.contains(account) && (*account != me || book.row().is_some()))
        .collect();
    if !people.is_empty() {
        return Ok(Some(VaultKeyEnd::Opens { people }));
    }
    if owner != me && facts.chain(owner).await?.is_empty() {
        return Ok(Some(VaultKeyEnd::OwnerSetsUpKeys { owner }));
    }
    if !holders.contains(&owner) {
        return Ok(Some(VaultKeyEnd::OwnerConfirmed { owner }));
    }
    let mut others = people_of(roster);
    others.remove(&owner);
    if let Some(with) = book.comparable(&others, facts).await? {
        return Ok(Some(VaultKeyEnd::Compare { with }));
    }
    let people: Vec<AccountId> = others.intersection(&holders).copied().collect();
    Ok(Some(if people.is_empty() {
        VaultKeyEnd::NobodyLeft { signer: newest.signer }
    } else {
        VaultKeyEnd::HolderSigns { people }
    }))
}

async fn joining_status(book: &TeamBook, roster: &Roster, facts: &mut dyn TeamFacts) -> Result<VaultKey, SyncError> {
    Ok(match book.joining(facts).await? {
        Joining::Unwrapped => VaultKey::Unconfirmed,
        Joining::Alert(account) => VaultKey::KeysChanged { account },
        Joining::Unfounded => match how_it_ends(book, roster, facts).await? {
            Some(ends) => VaultKey::Refused { ends },
            None => VaultKey::Reading,
        },
        Joining::Waits | Joining::Takes(..) => VaultKey::Reading,
    })
}
