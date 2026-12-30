// What an applied personal change set causes on the server, in the push's own transaction (0051, Lifecycle and audit;
// 0056, Reset).

use std::collections::HashSet;

use serde_json::Value;
use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_keys::record_id::{KeyKind, KeyRecordId};
use tablepro_keys::wrap::Recipient;
use tablepro_sync::api::ids::DeviceRowId;
use tablepro_sync::api::transport::{Change, ChangeOp, DeletedReason};

use super::push::{current_version, text};
use super::{ScopeOwner, State, StoredRecord};

const RESET_KEEPING: u64 = 2;
const RESET_EMPTY: u64 = 3;

pub(crate) fn personal_set(state: &mut State, account: AccountId, caller: &DeviceRowId, changes: &[Change]) {
    let owner = ScopeOwner::Personal(account);
    for change in changes.iter().filter(|change| change.kind.as_str() == "key.cancel") {
        state.end_record(
            owner,
            &("key.reset".to_owned(), change.record_id.clone()),
            DeletedReason::User,
        );
    }
    let Some((av, kind)) = changes.iter().find_map(certificate) else {
        return;
    };
    delete_older_blobs(state, owner, av);
    if av > 1 {
        end_resets(state, owner, av);
        mark_teams_held(state, account, av - 1);
    }
    if kind == RESET_KEEPING || kind == RESET_EMPTY {
        remove_other_rows(state, account, caller);
    }
    if kind == RESET_EMPTY {
        start_empty(state, account, changes);
    }
}

fn certificate(change: &Change) -> Option<(u32, u64)> {
    let ChangeOp::Write { patch, .. } = &change.op else {
        return None;
    };
    let (KeyRecordId::Account { av, .. }, "key.account") = (
        KeyRecordId::parse(KeyKind::Account, &change.record_id).ok()?,
        change.kind.as_str(),
    ) else {
        return None;
    };
    Some((av.get(), patch.get("kind").and_then(Value::as_u64).unwrap_or_default()))
}

fn delete_older_blobs(state: &mut State, owner: ScopeOwner, newest: u32) {
    let Some(data) = state.scopes.get_mut(&owner) else {
        return;
    };
    data.records.retain(|(kind, id), _| {
        kind != "key.recovery"
            || !matches!(
                KeyRecordId::parse(KeyKind::Recovery, id),
                Ok(KeyRecordId::Recovery { av, .. }) if av.get() < newest
            )
    });
}

// Whoever changed the keys holds R, so a reset that proposed this `av` or a lower one can't apply any more. An
// activation ends its own the same way.
fn end_resets(state: &mut State, owner: ScopeOwner, av: u32) {
    let ended: Vec<(String, String)> = records(state, owner)
        .filter(|record| record.kind.as_str() == "key.reset")
        .filter(|record| number(record, "av").is_some_and(|proposed| proposed <= u64::from(av)))
        .map(|record| (record.kind.as_str().to_owned(), record.record_id.clone()))
        .collect();
    for key in ended {
        state.end_record(owner, &key, DeletedReason::User);
    }
}

// Each team where the account held the current key at the `av` it just left.
fn mark_teams_held(state: &mut State, account: AccountId, av: u32) {
    let held: Vec<TeamId> = state
        .teams
        .iter()
        .filter(|(_, data)| data.members.contains_key(&account))
        .map(|(team, _)| *team)
        .filter(|team| held_at(state, *team, account, av))
        .collect();
    for team in held {
        if let Some(data) = state.teams.get_mut(&team) {
            data.rotation_due = true;
        }
    }
}

// An account at one of its `av`s.
type Named = (AccountId, u32);

// The version's signer holds it, and so does each account a holder wrapped it to, from the `av` named there on for as
// long as it keeps its identity key.
fn held_at(state: &State, team: TeamId, account: AccountId, av: u32) -> bool {
    let owner = ScopeOwner::Team(team);
    let Some(current) = current_version(state, owner, "team") else {
        return false;
    };
    let mut named: HashSet<Named> = records(state, owner)
        .filter(|record| record.kind.as_str() == "key.version")
        .filter(|record| record.record_id.rsplit('/').next() == Some(current.to_string().as_str()))
        .filter_map(|record| named_in(record, "signer", "signer_av"))
        .collect();
    let mut wraps: Vec<(Named, Named)> = records(state, owner)
        .filter_map(|record| Some((named_in(record, "wrapper", "wrapper_av")?, wrapped_to(record, current)?)))
        .collect();
    loop {
        let open = wraps.len();
        wraps.retain(|(wrapper, recipient)| {
            let counts = holds(state, &named, *wrapper);
            if counts {
                named.insert(*recipient);
            }
            !counts
        });
        if wraps.len() == open {
            return holds(state, &named, (account, av));
        }
    }
}

fn named_in(record: &StoredRecord, account: &str, av: &str) -> Option<Named> {
    let account = AccountId::from_wire(text(record, account)?).ok()?;
    Some((account, u32::try_from(number(record, av)?).ok()?))
}

fn wrapped_to(record: &StoredRecord, version: u32) -> Option<Named> {
    if record.kind.as_str() != "key.wrap" {
        return None;
    }
    let Ok(KeyRecordId::Wrap(target)) = KeyRecordId::parse(KeyKind::Wrap, &record.record_id) else {
        return None;
    };
    match target.recipient {
        Recipient::Account(account) if target.version.get() == version => {
            Some((account, target.recipient_version.get()))
        }
        _ => None,
    }
}

fn holds(state: &State, named: &HashSet<Named>, (account, av): Named) -> bool {
    named
        .iter()
        .any(|(holder, at)| *holder == account && *at <= av && kept_identity(state, account, *at, av))
}

// Every certificate after `from` up to `to` is stored and none is a reset's. A missing one may have been.
fn kept_identity(state: &State, account: AccountId, from: u32, to: u32) -> bool {
    let kept = records(state, ScopeOwner::Personal(account))
        .filter_map(|record| match KeyRecordId::parse(KeyKind::Account, &record.record_id) {
            Ok(KeyRecordId::Account { av, .. }) if record.kind.as_str() == "key.account" => Some((av.get(), record)),
            _ => None,
        })
        .filter(|(av, _)| (from + 1..=to).contains(av))
        .filter(|(_, record)| !matches!(number(record, "kind"), Some(RESET_KEEPING | RESET_EMPTY)))
        .count();
    u32::try_from(kept) == Ok(to - from)
}

fn remove_other_rows(state: &mut State, account: AccountId, caller: &DeviceRowId) {
    let others: Vec<DeviceRowId> = state
        .rows
        .iter()
        .filter(|(row, owner)| **owner == account && *row != caller)
        .map(|(row, _)| row.clone())
        .collect();
    for row in others {
        state.remove_row(&row);
    }
}

// An activation that starts empty keeps the account's certificates and version records, and what it wrote itself.
fn start_empty(state: &mut State, account: AccountId, changes: &[Change]) {
    let written: HashSet<(&str, &str)> = changes
        .iter()
        .map(|change| (change.kind.as_str(), change.record_id.as_str()))
        .collect();
    if let Some(data) = state.scopes.get_mut(&ScopeOwner::Personal(account)) {
        data.records.retain(|(kind, id), _| {
            matches!(kind.as_str(), "key.account" | "key.version") || written.contains(&(kind.as_str(), id.as_str()))
        });
    }
    if let Some(data) = state.scopes.get_mut(&ScopeOwner::History(account)) {
        data.records.clear();
    }
}

fn records(state: &State, owner: ScopeOwner) -> impl Iterator<Item = &StoredRecord> {
    state
        .scopes
        .get(&owner)
        .into_iter()
        .flat_map(|data| data.records.values())
        .filter(|record| record.deleted.is_none())
}

fn number(record: &StoredRecord, member: &str) -> Option<u64> {
    record.fields.as_ref()?.get(member)?.as_u64()
}
