// What a device decides on a team's `members` roster, each only after its pull of the team caught up: who a rotation
// wraps to, how each member shows, and whether a stopped team ends. The roster is the server's assertion, so it narrows
// what the holder rules allow and never makes a holder (0051, `members`).

use std::collections::BTreeSet;

use tablepro_keys::cert::{AccountCertificate, CertKind};
use tablepro_keys::encoding::{AccountId, Origin, Version};

use super::book::{TeamBook, account_holds};
use super::facts::{Certificate, TeamFacts, known_pin};
use crate::api::error::SyncError;
use crate::api::key_flows::{MemberKeyStatus, Roster};
use crate::api::scopes::ServerLimits;
use crate::api::state::Holder;
use crate::api::transport::RejectedCode;

// At most 5,000 members hold a team's key, so a rotation fits one push (0051, Limits).
pub(crate) fn holder_limit() -> usize {
    usize::try_from(ServerLimits::ADR_0051.team_key_holders).unwrap_or(usize::MAX)
}

pub(crate) fn holder_accounts(holders: &[Holder]) -> BTreeSet<AccountId> {
    holders.iter().map(|holder| holder.account).collect()
}

// A confirmation gives an account that does not hold the version its key, which past 5,000 members holding it is
// `team_full`: admins split the team (0056, Teams, Size; 0051, Confirming). A holder no longer on the roster is no
// member.
pub(crate) fn check_room(roster: &Roster, holders: &[Holder], account: AccountId) -> Result<(), SyncError> {
    let on_roster: BTreeSet<AccountId> = roster.members.iter().map(|member| member.account).collect();
    let accounts: BTreeSet<AccountId> = holder_accounts(holders).intersection(&on_roster).copied().collect();
    if accounts.contains(&account) || accounts.len() < holder_limit() {
        Ok(())
    } else {
        Err(SyncError::Rejected {
            code: RejectedCode::TeamFull,
        })
    }
}

// A rotation or restart wraps to every recipient in one change set, which holds at most 5,000 of them.
pub(crate) fn check_fits(recipients: usize) -> Result<(), SyncError> {
    if recipients <= holder_limit() {
        Ok(())
    } else {
        Err(SyncError::Rejected {
            code: RejectedCode::TeamFull,
        })
    }
}

// A stopped team ends on the device only when no owner or admin on the roster held its version. An end is final, so
// what the device cannot judge yet keeps the team waiting: an account under an open alert, which may still be the one
// that held it, and one whose certificate at the `av` it is pinned at has not reached this team, as when the pin moved
// in another team first.
pub(crate) async fn someone_can_reconfirm(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    roster: &Roster,
    holders: &[Holder],
) -> Result<bool, SyncError> {
    for member in roster.members.iter().filter(|member| member.role.manages_keys()) {
        if !holders.iter().any(|holder| holder.account == member.account) {
            continue;
        }
        match known_pin(facts, member.account).await? {
            None => return Ok(true),
            Some(pin) if pin.alert => return Ok(true),
            Some(pin) => {
                if facts.certificate(member.account, pin.av).await?.is_none()
                    || account_holds(origin, facts, holders, member.account).await?
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

pub(crate) async fn member_status(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    holders: &[Holder],
    account: AccountId,
) -> Result<MemberKeyStatus, SyncError> {
    if facts.chain(account).await?.is_empty() {
        return Ok(MemberKeyStatus::NoKeys);
    }
    Ok(match known_pin(facts, account).await? {
        Some(pin) if pin.alert => MemberKeyStatus::Alert,
        _ if account_holds(origin, facts, holders, account).await? => MemberKeyStatus::Holder,
        _ => MemberKeyStatus::AwaitingConfirmation,
    })
}

// An account's certificate at the newest `av` the device knows, which a wrap to it names.
pub(crate) async fn current_certificate(
    facts: &mut dyn TeamFacts,
    account: AccountId,
) -> Result<Option<AccountCertificate>, SyncError> {
    let Some(pin) = known_pin(facts, account).await? else {
        return Ok(None);
    };
    Ok(match facts.certificate(account, pin.av).await? {
        Some(Certificate::Usable(certificate)) if certificate.ik == pin.ik => Some(certificate),
        _ => None,
    })
}

// A rotation's recipients: every holder of the version held on the roster whose pin has no open alert, less those a
// removal review marked, each at its current `av` (0056, Teams, Rotating a team key). This account is always one. A
// holder whose newest certificate is not in the team yet fails the rotation, as the server would, until its app copies
// the certificate in.
pub(crate) async fn rotation_recipients(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    roster: &Roster,
    holders: &[Holder],
    me: AccountId,
    remove: &[AccountId],
) -> Result<Vec<AccountCertificate>, SyncError> {
    let mut accounts: BTreeSet<AccountId> = roster
        .members
        .iter()
        .map(|member| member.account)
        .filter(|account| !remove.contains(account))
        .collect();
    accounts.insert(me);
    let mut recipients = Vec::new();
    for account in accounts {
        if known_pin(facts, account).await?.is_some_and(|pin| pin.alert)
            || !account_holds(origin, facts, holders, account).await?
        {
            continue;
        }
        let certificate = current_certificate(facts, account)
            .await?
            .ok_or(SyncError::NotAllowed {
                what: "rotate before every holder's newest certificate is in the team",
            })?;
        recipients.push(certificate);
    }
    Ok(recipients)
}

// The members on the roster a rotation would drop for want of proof: they may hold the version, no holder this device
// can count confirmed them, and `remove` does not name them (0108).
pub(crate) async fn unproven_members(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    roster: &Roster,
    book: &TeamBook,
    remove: &[AccountId],
) -> Result<Vec<AccountId>, SyncError> {
    let unproven = book.unproven();
    let Some(row) = book.row().filter(|_| !unproven.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut members = Vec::new();
    for member in &roster.members {
        let account = member.account;
        if !remove.contains(&account)
            && !known_pin(facts, account).await?.is_some_and(|pin| pin.alert)
            && account_holds(origin, facts, &unproven, account).await?
            && !account_holds(origin, facts, &row.holders, account).await?
        {
            members.push(account);
        }
    }
    Ok(members)
}

// A team due a rotation because a member's account rotated after a device removal or a recovery is rotated by the
// device of that member that ran the review of whom to leave out, through its own pending flow; any other holder,
// another device of the same account included, would keep them. A replace, a reset or a member's removal leaves it to
// any holder (0056, Teams, Removing a member; A member's account keys rotate), and so does a member whose device
// reported that it cannot open the version in force or reach it from an older one (0100). Only certificates the pins
// accept count, so one a server makes up for a member under a suite this build reads cannot hold the rotation back. One
// of a suite it does not read can, until an owner or admin rotates without that member (0051, Key suites). A copy the
// member made for their own new keys ends nothing: their device still waits for the person (0108).
// `anew` is for a version nobody new can check (0163): the device of a member who recovered refuses it too, so their
// rotation never comes. It skips only a member with nobody to leave out: their account gave the version to no one.
pub(crate) async fn rotation_left_to_a_member(
    book: &TeamBook,
    facts: &mut dyn TeamFacts,
    roster: &Roster,
    anew: bool,
) -> Result<bool, SyncError> {
    let Some(row) = book.row() else { return Ok(false) };
    let given_up = |account: AccountId| {
        roster
            .stopped
            .iter()
            .any(|report| report.account == account && report.version <= row.version)
    };
    for member in roster.members.iter().filter(|member| !given_up(member.account)) {
        if anew && !gave_out(book, roster, row.version, member.account) {
            continue;
        }
        if keys_moved_since(book, facts, row.version, member.account).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

// Whether `account` signed `version`, or a wrap of it to someone else on the roster.
fn gave_out(book: &TeamBook, roster: &Roster, version: Version, account: AccountId) -> bool {
    let on_roster = |to: AccountId| to != account && roster.members.iter().any(|member| member.account == to);
    book.version_record(version)
        .is_some_and(|record| record.signer == account)
        || book.wraps_of(version).any(|wrap| {
            wrap.wrapper.account == account
                && matches!(wrap.target.recipient, tablepro_keys::wrap::Recipient::Account(to) if on_roster(to))
        })
}

// Whether the account rotated its keys after a removal or a recovery since it signed `version` or was given it.
pub(crate) async fn keys_moved_since(
    book: &TeamBook,
    facts: &mut dyn TeamFacts,
    version: Version,
    account: AccountId,
) -> Result<bool, SyncError> {
    let signed = book
        .version_record(version)
        .filter(|record| record.signer == account)
        .map(|record| record.signer_av);
    let wrapped = book
        .wraps_of(version)
        .filter(|wrap| {
            wrap.target.recipient == tablepro_keys::wrap::Recipient::Account(account) && wrap.wrapper.account != account
        })
        .map(|wrap| wrap.target.recipient_version)
        .max();
    let Some(held_at) = signed.max(wrapped) else {
        return Ok(false);
    };
    let later: Vec<Version> = facts
        .chain(account)
        .await?
        .iter()
        .filter(|certificate| certificate.av > held_at && certificate.kind == CertKind::GenesisOrRotation)
        .map(|certificate| certificate.av)
        .collect();
    for av in later {
        if matches!(facts.certificate(account, av).await?, Some(Certificate::Usable(_))) {
            return Ok(true);
        }
    }
    Ok(false)
}
