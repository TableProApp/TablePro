// Who a change of the key keeps when nobody is waited for (0163): the people whose place in the vault goes back to this
// account, to whoever started the key or to a signer compared here, through signatures none of whose keys changed since.
// A lost computer may have signed the rest, and someone confirms those again.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use tablepro_keys::cert::CertKind;
use tablepro_keys::encoding::{AccountId, TeamId, Version};
use tablepro_keys::scope_key::Start;
use tablepro_keys::wrap::Recipient;

use super::book::{TeamBook, record_signed, verified_wrap};
use super::facts::{Certificate, TeamFacts};
use super::roster::holder_accounts;
use super::service_facts::{FactsCache, ServiceFacts};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::Roster;
use crate::api::state::StateTxn;
use crate::keys::KeyService;

// Someone's unbroken time with the key. Whoever was taken out and added again starts another one.
struct Stay {
    account: AccountId,
    vouched: Vec<Vouch>,
}

#[derive(Clone, Copy)]
struct Vouch {
    by: AccountId,
    av: Version,
    // The stay `by` signed in, None when no record shows them with the key then.
    stay: Option<usize>,
}

// A version `by` signed at `av`, in this stay of theirs.
struct Signed {
    by: AccountId,
    av: Version,
    stay: usize,
}

#[derive(Default)]
struct Stays {
    stays: Vec<Stay>,
    signed: Vec<Signed>,
}

impl Stays {
    fn start(&mut self, account: AccountId) -> usize {
        self.stays.push(Stay {
            account,
            vouched: Vec::new(),
        });
        self.stays.len() - 1
    }

    // The stays at the newest version, and what vouches for each. A rotation passes the key on to whoever had it and
    // vouches for nobody. When the version below is missing, its signer's wraps can't be told from that.
    async fn read(
        &mut self,
        book: &TeamBook,
        facts: &mut dyn TeamFacts,
    ) -> Result<BTreeMap<AccountId, usize>, SyncError> {
        let mut now: BTreeMap<AccountId, usize> = BTreeMap::new();
        let mut below = None;
        let newest = book.row().map(|row| row.version);
        for record in book.versions().filter(|record| Some(record.key.version) <= newest) {
            let version = record.key.version;
            if !record_signed(book.origin(), facts, record).await? {
                now.clear();
                below = None;
                continue;
            }
            let over = record.start == Start::Over;
            let follows = !over && below.is_some() && below == version.previous();
            let before = if follows {
                std::mem::take(&mut now)
            } else {
                BTreeMap::new()
            };
            now = BTreeMap::new();
            below = Some(version);

            let mut wraps = Vec::new();
            for wrap in book.wraps_of(version) {
                let Recipient::Account(to) = wrap.target.recipient else {
                    continue;
                };
                if to != wrap.wrapper.account && verified_wrap(book.origin(), facts, wrap).await?.is_some() {
                    wraps.push((wrap.wrapper.account, wrap.wrapper.av, to));
                }
            }
            // Whoever the signer left out and someone else added again starts over.
            let given = wraps
                .iter()
                .filter(|(by, ..)| *by == record.signer)
                .map(|(_, _, to)| *to);
            let kept: BTreeSet<AccountId> = given.chain([record.signer]).collect();
            for account in wraps.iter().map(|(_, _, to)| *to).chain([record.signer]) {
                now.entry(account).or_insert_with(|| {
                    let held = before.get(&account).filter(|_| kept.contains(&account));
                    held.copied().unwrap_or_else(|| self.start(account))
                });
            }

            let signer = now.get(&record.signer).copied();
            if let Some(stay) = signer {
                self.signed.push(Signed {
                    by: record.signer,
                    av: record.signer_av,
                    stay,
                });
            }
            let own = |stay| Vouch {
                by: record.signer,
                av: record.signer_av,
                stay,
            };
            if follows {
                // Whoever signs with new keys was asked whom of the people they let in to leave out (0108).
                for (_, stay) in now.iter().filter(|(account, _)| before.contains_key(account)) {
                    let vouched = &mut self.stays[*stay].vouched;
                    if vouched.iter().any(|vouch| vouch.by == record.signer) {
                        vouched.push(own(signer));
                    }
                }
            } else if over && let Some(stay) = signer {
                self.stays[stay].vouched.push(own(signer));
            }
            for (by, av, to) in wraps {
                let lets_in = by != record.signer || over || (follows && !before.contains_key(&to));
                if lets_in && let Some(stay) = now.get(&to) {
                    let vouch = Vouch {
                        by,
                        av,
                        stay: now.get(&by).copied(),
                    };
                    self.stays[*stay].vouched.push(vouch);
                }
            }
        }
        Ok(now)
    }
}

// The members on the roster with the version in force whom nothing this device holds vouches for any more. It works
// outward from this account, whoever started the key, and whoever signed a version and was compared here, so two people
// let in by a lost computer can't vouch for each other.
pub(crate) async fn no_longer_vouched(
    book: &TeamBook,
    facts: &mut dyn TeamFacts,
    roster: &Roster,
) -> Result<Vec<AccountId>, SyncError> {
    let mut stays = Stays::default();
    let now = stays.read(book, facts).await?;
    let mut moved: BTreeMap<(AccountId, Version), bool> = BTreeMap::new();
    for vouch in stays.stays.iter().flat_map(|stay| &stay.vouched) {
        if let Entry::Vacant(entry) = moved.entry((vouch.by, vouch.av)) {
            entry.insert(keys_changed_after(facts, vouch.by, vouch.av).await?);
        }
    }

    let mut next: Vec<usize> = Vec::new();
    for signed in &stays.signed {
        if signed_as_compared(facts, signed).await? {
            next.push(signed.stay);
        }
    }
    let mut let_in: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (at, stay) in stays.stays.iter().enumerate() {
        if stay.account == book.me() {
            next.push(at);
        }
        for vouch in &stay.vouched {
            if moved.get(&(vouch.by, vouch.av)) != Some(&false) {
                continue;
            }
            if vouch.by == stay.account {
                next.push(at);
            } else if let Some(from) = vouch.stay {
                let_in.entry(from).or_default().push(at);
            }
        }
    }
    let mut good: BTreeSet<usize> = BTreeSet::new();
    while let Some(at) = next.pop() {
        if good.insert(at) {
            next.extend(let_in.get(&at).into_iter().flatten());
        }
    }
    let Some(row) = book.row() else {
        return Ok(Vec::new());
    };
    let holders = holder_accounts(&row.holders);
    Ok(roster
        .members
        .iter()
        .map(|member| member.account)
        .filter(|account| *account != book.me() && holders.contains(account))
        .filter(|account| !now.get(account).is_some_and(|stay| good.contains(stay)))
        .collect())
}

// Whether this person compared the key the version was signed under. One that key replaced doesn't count, endorsed or not:
// a server can make up what came before a key (0163). Removing a computer leaves that key as it was, so the signer stays,
// and each person they let in is checked by itself.
async fn signed_as_compared(facts: &mut dyn TeamFacts, signed: &Signed) -> Result<bool, SyncError> {
    let Some(pin) = facts.pin(signed.by).await?.filter(|pin| pin.compared && !pin.alert) else {
        return Ok(false);
    };
    Ok(matches!(
        facts.certificate(signed.by, signed.av).await?,
        Some(Certificate::Usable(certificate)) if certificate.ik == pin.ik
    ))
}

// Whether the account removed a computer or recovered after `av`. A reset is neither: most vaults would lose everyone
// with their creator's (0163). One under a recovery key it replaced since counts too.
async fn keys_changed_after(facts: &mut dyn TeamFacts, account: AccountId, av: Version) -> Result<bool, SyncError> {
    let later: Vec<Version> = facts
        .chain(account)
        .await?
        .iter()
        .filter(|certificate| certificate.av > av && certificate.kind == CertKind::GenesisOrRotation)
        .map(|certificate| certificate.av)
        .collect();
    for av in later {
        if matches!(
            facts.certificate(account, av).await?,
            Some(Certificate::Usable(_) | Certificate::Retired(_))
        ) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl KeyService {
    pub(super) async fn left_out_anew(&self, team: TeamId, roster: &Roster) -> Result<Vec<AccountId>, SyncError> {
        let mut txn = self.begin().await?;
        let txn: &mut dyn StateTxn = &mut *txn;
        let book = self.load_team(&mut *txn, team).await?;
        let Some(row) = book.row() else {
            return Ok(Vec::new());
        };
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        let mut left_out = no_longer_vouched(&book, &mut facts, roster).await?;
        // The rotation says the app needs an update for these, and only the person leaves them out.
        let unread = self
            .holders_past_this_suite(&mut facts, team, roster, &row.holders)
            .await?;
        left_out.retain(|account| !unread.contains(account));
        Ok(left_out)
    }
}
