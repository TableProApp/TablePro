// A team's keys as the app shows them: the version held, whether this account holds it, each member's standing from
// the roster, and the stop reports, each with whether this account's rotation would confirm that device again.

use tablepro_keys::encoding::{AccountId, TeamId, Version};
use tablepro_keys::scope_key::Start;
use tablepro_keys::wrap::Recipient;

use super::book::{TeamBook, account_holds};
use super::facts::{Certificate, TeamFacts};
use super::service_facts::{FactsCache, ServiceFacts};
use super::{roster, secrets};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{MemberKeyStatus, MemberKeys, NextVersionWait, Roster, StoppedDevice, TeamKeys};
use crate::api::scopes::{Role, StopReport};
use crate::api::state::{Holder, KeyVersionState, StateTxn};
use crate::keys::KeyService;

impl KeyService {
    pub(super) async fn team_status(&self, team: TeamId) -> Result<TeamKeys, SyncError> {
        let scope = ScopeName::Team(team);
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, team).await?;
        let rotation_due =
            self.scope_row(&mut *txn, scope).await?.rotation_due || self.owes_rotation(&mut *txn, team).await?;
        let roster = self.current_roster(&mut *txn, team).await?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope,
            cache: &mut cache,
        };
        let past = self.members_past_this_suite(&mut *facts.txn, team).await?;
        let holders = book.row().map(|row| row.holders.clone()).unwrap_or_default();
        let working = book.row().is_some_and(|row| row.state == KeyVersionState::Ok);
        let holds = working && book.own_holds(&mut facts).await?;
        let lost = secrets::out_of_reach(self, &book, &mut facts).await?;
        let manages = roster
            .as_ref()
            .and_then(|roster| roster.role)
            .is_some_and(Role::manages_keys);
        let own_av = self.own_account(&mut *facts.txn).await?.map(|own| own.av);
        let mut stopped = Vec::new();
        // This device's own report of a version it cannot open is for another owner or admin: a rotation from here
        // cannot answer it.
        for report in roster
            .iter()
            .flat_map(|roster| &roster.stopped)
            .filter(|report| !(working && report.device == *self.device_row()))
        {
            let confirmed_again = confirmed_again(&book, &mut facts, self.account(), own_av, report).await?;
            // A rotation opens the version in force first.
            let can_reconfirm = manages
                && !confirmed_again
                && !lost
                && held_version(self.origin(), &book, &mut facts, self.account(), report.version).await?;
            stopped.push(StoppedDevice {
                account: report.account,
                device: report.device.clone(),
                version: report.version,
                can_reconfirm,
                confirmed_again: manages && confirmed_again,
            });
        }
        let unproven = match &roster {
            Some(roster) if holds => roster::unproven_members(self.origin(), &mut facts, roster, &book, &[]).await?,
            _ => Vec::new(),
        };
        let mut members = Vec::new();
        for member in roster.iter().flat_map(|roster| &roster.members) {
            let judged = roster::member_status(self.origin(), &mut facts, &holders, member.account).await?;
            let status = if past.contains(&member.account) && judged != MemberKeyStatus::Alert {
                MemberKeyStatus::UpdateNeeded
            } else {
                judged
            };
            let status =
                if status == MemberKeyStatus::Alert && self.words_differed(&mut *facts.txn, member.account).await? {
                    MemberKeyStatus::WordsDiffer
                } else {
                    status
                };
            members.push(MemberKeys {
                account: member.account,
                role: member.role,
                status,
                // One this device can't prove holds the version all the same, so a rotation waits for them (0108).
                holder: judged == MemberKeyStatus::Holder || unproven.contains(&member.account),
            });
        }
        let next_waits_for = match book.held_behind_key_change(&mut facts).await? {
            Some((account, _)) => Some(NextVersionWait {
                account,
                words_differ: self.words_differed(&mut *facts.txn, account).await?,
            }),
            None => None,
        };
        let needs_update = self.needs_newer_suite(&mut *facts.txn, team).await?;
        Ok(TeamKeys {
            team,
            version: book.row().map(|row| row.version),
            state: book.row().map_or(KeyVersionState::Ok, |row| row.state),
            stopped_cause: book.row().and_then(|row| row.stopped_cause),
            rotation_due: rotation_due
                || !unproven.is_empty()
                || roster.as_ref().is_some_and(|roster| roster.rotation_due),
            // A computer with no key that opens the version waits as one not confirmed does (0100).
            holder: holds && !lost,
            // Who holds a version always takes in its signer once read, so none names a version an approval brought
            // whose key objects the device has not judged yet.
            holders_known: book.row().is_some_and(|row| !row.holders.is_empty()),
            roster_known: roster.is_some(),
            members,
            stopped,
            needs_update,
            next_waits_for,
        })
    }
}

impl KeyService {
    // The members a rotation keeps and this build cannot wrap to, as it does not read their newest certificate.
    pub(super) async fn holders_past_this_suite(
        &self,
        facts: &mut ServiceFacts<'_>,
        team: TeamId,
        roster: &Roster,
        holders: &[Holder],
    ) -> Result<Vec<AccountId>, SyncError> {
        let mut held = Vec::new();
        for account in self.members_past_this_suite(&mut *facts.txn, team).await? {
            if account != self.account()
                && !held.contains(&account)
                && roster.members.iter().any(|member| member.account == account)
                && roster::member_status(self.origin(), facts, holders, account).await? == MemberKeyStatus::Holder
            {
                held.push(account);
            }
        }
        Ok(held)
    }

    // The team is due a rotation that waits for such a member.
    pub(super) async fn rotation_needs_update(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<bool, SyncError> {
        let scope = ScopeName::Team(team);
        if !self.scope_row(&mut *txn, scope).await?.rotation_due {
            return Ok(false);
        }
        let Some(roster) = self.current_roster(&mut *txn, team).await? else {
            return Ok(false);
        };
        let Some(holders) = self
            .load_team(&mut *txn, team)
            .await?
            .row()
            .map(|row| row.holders.clone())
        else {
            return Ok(false);
        };
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn,
            scope,
            cache: &mut cache,
        };
        let waits_for = self
            .holders_past_this_suite(&mut facts, team, &roster, &holders)
            .await?;
        Ok(!waits_for.is_empty())
    }
}

// Whether this account already wrote a version past the reported one that the device would take: signed under the `av` it
// stands at, which is what the device refuses if it follows another certificate there, and wrapped to the member's
// newest keys.
pub(super) async fn confirmed_again(
    book: &TeamBook,
    facts: &mut dyn TeamFacts,
    me: AccountId,
    own_av: Option<Version>,
    report: &StopReport,
) -> Result<bool, SyncError> {
    let member = roster::current_certificate(facts, report.account)
        .await?
        .map(|newest| newest.av);
    Ok(book.versions().any(|record| {
        record.key.version > report.version
            && record.start == Start::Next
            && record.signer == me
            && Some(record.signer_av) == own_av
            && book.wraps_of(record.key.version).any(|wrap| {
                wrap.target.recipient == Recipient::Account(report.account)
                    && Some(wrap.target.recipient_version) == member
            })
    }))
}

// Whether this account held `version`: it signed the version's record, or a wrap of it to this account verifies under
// its wrapper's certificate, under an IK this account still holds. A stopped device takes a re-confirming rotation only
// from such a holder, so the app offers it only to an owner or admin that is one (0056, Teams, A stopped device).
async fn held_version(
    origin: &tablepro_keys::encoding::Origin,
    book: &TeamBook,
    facts: &mut dyn TeamFacts,
    me: AccountId,
    version: Version,
) -> Result<bool, SyncError> {
    let mut pairs = Vec::new();
    if let Some(record) = book.version_record(version).filter(|record| record.signer == me)
        && let Some(own) = verified(facts, me, record.signer_av).await?
        && record.verify(origin, &own.ask).is_ok()
    {
        pairs.push(Holder {
            account: me,
            ik: own.ik,
        });
    }
    let wraps: Vec<_> = book
        .wraps_of(version)
        .filter(|wrap| wrap.target.recipient == Recipient::Account(me))
        .cloned()
        .collect();
    for wrap in wraps {
        if let Some(own) = verified(facts, me, wrap.target.recipient_version).await?
            && let Some(wrapper) = verified(facts, wrap.wrapper.account, wrap.wrapper.av).await?
            && wrap.verify(origin, &own.aek, &wrapper.ask).is_ok()
        {
            pairs.push(Holder {
                account: me,
                ik: own.ik,
            });
        }
    }
    account_holds(origin, facts, &pairs, me).await
}

async fn verified(
    facts: &mut dyn TeamFacts,
    account: AccountId,
    av: Version,
) -> Result<Option<tablepro_keys::cert::AccountCertificate>, SyncError> {
    Ok(facts
        .certificate(account, av)
        .await?
        .as_ref()
        .and_then(Certificate::verifying)
        .cloned())
}
