// 0152: a team's library items go up sealed whole under the team key once the team's marker says so. Record ids stay as
// the team stores them. The marker's floor is this device's pin: with it the device sends the team no unsealed item and
// takes none, whatever the server says of the team.

#![expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "record fields compare as JSON values, as Postgres jsonb does, so member order carries nothing"
)]

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::PoisonError;

use serde_json::{Map, Value};
use tablepro_keys::encoding::{KeyPurpose, TeamId, Version};
use tablepro_keys::scope_key::Start;
use tablepro_records::Kind;
use tablepro_records::record_id::LIBRARY_STATE_ID;

use super::sealed::{self, Place, same_body, vouches};
use super::team_library::{library_kind, writes};
use super::{PassCtx, ServiceSync, begin};
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use crate::api::key_flows::{OpenedRecord, RecordBody};
use crate::api::scopes::{LibraryState, Role, ScopeInfo};
use crate::api::state::{
    BaseRow, FloorCopy, HeldReason, HeldRow, KeyVersionState, Row, RowKey, RowRange, SealedFloorRow, StateTxn,
    StoppedCause, Table,
};
use crate::api::team_library::TeamLibraryError;
use crate::api::transport::RejectedCode;

pub(super) const CAPABILITY: &str = "sealed_library";

// What a pinned team on a server from before sealed libraries reports.
pub(super) const SERVER_TOO_OLD: &str = "sync.server_too_old";

pub(super) const ROTATION_DUE: &str = "sync.team_library.rotation_due";

// A record a sealed team holds sealed: every kind but the key objects and envelopes, the marker included.
pub(crate) fn is_team_data(scope: ScopeName, kind: &KindName) -> bool {
    matches!(scope, ScopeName::Team(_)) && tablepro_records::kind::is_team_data(kind.as_str())
}

pub(super) fn is_marker(scope: ScopeName, kind: &KindName) -> bool {
    matches!(scope, ScopeName::Team(_)) && kind.known() == Some(Kind::LibraryState)
}

pub(super) fn marker_key(team: TeamId) -> RecordKey {
    RecordKey::new(ScopeName::Team(team), Kind::LibraryState, LIBRARY_STATE_ID)
}

pub(super) fn marker_fields() -> Value {
    Value::Object(Map::from_iter([(
        "state".to_owned(),
        Value::String("sealed".to_owned()),
    )]))
}

// By its members alone, so a body of a suite this build does not know is never read as an unsealed item.
pub(super) fn is_sealed_body(fields: &Value) -> bool {
    fields.as_object().is_some_and(|members| {
        members.len() == 4
            && ["suite", "kv", "nonce", "ct"]
                .iter()
                .all(|name| members.contains_key(*name))
    })
}

// Whether the device ever took or sent anything sealed of the team: any floor row says so, one that waits for its answer
// or holds no copy too, and each outlives every other row of the team.
pub(super) async fn pinned(txn: &mut dyn StateTxn, scope: ScopeName) -> Result<bool, SyncError> {
    if !matches!(scope, ScopeName::Team(_)) {
        return Ok(false);
    }
    Ok(!txn.scan(&RowRange::Scope(Table::SealedFloors, scope)).await?.is_empty())
}

// A floor row that says only that the team is sealed.
pub(super) fn bare_pin(key: RecordKey) -> SealedFloorRow {
    SealedFloorRow {
        key,
        copy: None,
        sent: None,
    }
}

// Which copy is too old, and nothing an item said: a write in flight goes too, since its digest is of the plaintext.
pub(super) fn bare_floor(floor: &SealedFloorRow) -> SealedFloorRow {
    SealedFloorRow {
        key: floor.key.clone(),
        copy: floor.copy.as_ref().map(|copy| FloorCopy {
            wrote: false,
            fields: None,
            ..copy.clone()
        }),
        sent: None,
    }
}

fn did_not_count(row: &HeldRow) -> bool {
    row.reason == HeldReason::Unreadable
        && is_team_data(row.key.scope, &row.key.kind)
        && row.record.fields.as_ref().is_some_and(is_sealed_body)
}

// A held copy keeps the record out of the push, but for a sealed one that did not count and whose tag the base already
// took: the device kept its own copy of that record, and the person's next change goes up over the held one. Every other
// reason can mean that the store never got the record, whose absence would read as a deletion.
pub(super) async fn holds_back(txn: &mut dyn StateTxn, row: &HeldRow) -> Result<bool, SyncError> {
    if !did_not_count(row) {
        return Ok(true);
    }
    let own = sealed::floor(txn, &row.key).await?.and_then(|floor| floor.copy);
    if !own.as_ref().is_some_and(has_copy) {
        return Ok(true);
    }
    Ok(match txn.get(&RowKey::Base(row.key.clone())).await? {
        Some(Row::Base(base)) => base.tag != row.record.tag,
        _ => true,
    })
}

// Whether the store had the item before the team's copy of it was held for its key: one missing there now is a deletion
// the person made. A hold that kept the item out of the store leaves no fields in the floor.
pub(super) async fn deletes_held(txn: &mut dyn StateTxn, row: &HeldRow) -> Result<bool, SyncError> {
    if row.reason != HeldReason::AwaitingDeviceApproval || !row.record.fields.as_ref().is_some_and(is_sealed_body) {
        return Ok(false);
    }
    let own = sealed::floor(txn, &row.key).await?.and_then(|floor| floor.copy);
    Ok(own.is_some_and(|copy| !copy.deleted && copy.fields.is_some()))
}

// How a team's items go up this pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TeamPush {
    // The team is not encrypted: as before sealing.
    Plain,
    // Every item is sealed under this version.
    Sealed(Version),
    // Nothing of the library goes up until the keys, the roster or the owner allow it, and why.
    Waits(&'static str),
    // As `Waits`, for a team this device knows to be encrypted while its server says otherwise.
    Undone(&'static str),
}

// What the floor makes of a team copy that opened (0152, Reading).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Verdict {
    Take { floor: FloorCopy },
    Same,
    // Two writes at one revision, one of them this device's: each differing member waits for the person.
    Contest { floor: FloorCopy },
    // Under a version past the one in force at its place: a teammate's newer copy this device can't place yet. Held as one
    // that waits for its key, so the next snapshot judges it and no edit goes up over what the person never saw.
    Wait,
    // Held by id. The device keeps its own copy, and writes it back when it vouches for it and its role writes.
    Keep { write_back: bool },
}

// A floor left when the team went away keeps no copy to compare or write back, but a deletion says all it has to.
pub(super) fn has_copy(copy: &FloorCopy) -> bool {
    copy.deleted || copy.fields.is_some()
}

pub(super) fn writes_back(copy: &FloorCopy, newest: Version, role: Option<Role>) -> bool {
    has_copy(copy) && vouches(copy, newest) && writes(role)
}

pub(super) fn judge(
    opened: &OpenedRecord,
    floor: Option<&SealedFloorRow>,
    newest: Version,
    place: Place,
    role: Option<Role>,
) -> Verdict {
    let copy = floor.and_then(|floor| floor.copy.as_ref());
    let by_sent = floor
        .and_then(|floor| floor.sent)
        .is_some_and(|sent| sent.kv == opened.kv && sent.rv == opened.rv && sent.digest == opened.digest);
    let order = copy.map(|copy| (opened.kv, opened.rv).cmp(&(copy.kv, copy.rv)));
    let same = order == Some(Ordering::Equal) && copy.is_some_and(|copy| same_body(copy, &opened.body));
    // Unlike 0114's, with a floor too: the person who writes and the one who rotates differ, so an edit written before a
    // rotation this device already has still counts at its place.
    let counts = by_sent
        || same
        || match place {
            Place::Snapshot => opened.kv <= newest,
            Place::Delta(in_force) => in_force == Some(opened.kv),
        };
    if !counts && matches!(place, Place::Delta(in_force) if Some(opened.kv) > in_force) {
        return Verdict::Wait;
    }
    if !counts {
        return Verdict::Keep { write_back: false };
    }
    let next = FloorCopy {
        kv: opened.kv,
        rv: opened.rv,
        wrote: by_sent,
        deleted: opened.body == RecordBody::Deleted,
        fields: match &opened.body {
            RecordBody::Fields(fields) => Some(fields.clone()),
            RecordBody::Deleted => copy.and_then(|copy| copy.fields.clone()),
        },
    };
    let (Some(copy), Some(order)) = (copy, order) else {
        return Verdict::Take { floor: next };
    };
    match order {
        Ordering::Greater => Verdict::Take { floor: next },
        Ordering::Equal if same => Verdict::Same,
        Ordering::Equal if copy.wrote && has_copy(copy) && !by_sent => Verdict::Contest { floor: next },
        Ordering::Equal => Verdict::Take { floor: next },
        Ordering::Less => Verdict::Keep {
            write_back: writes_back(copy, newest, role),
        },
    }
}

// The common copy of two writes neither of which saw the other: what both hold, and in each member they differ on a value
// neither does, so the merge contests it.
pub(super) fn no_common_copy(key: &RecordKey, copies: [Option<&Value>; 2]) -> BaseRow {
    let member = |copy: Option<&Value>, name: &str| copy.and_then(|copy| copy.get(name)).cloned();
    let mut fields = Map::new();
    for name in copies
        .iter()
        .flatten()
        .filter_map(|copy| copy.as_object())
        .flat_map(Map::keys)
    {
        let sides = [member(copies[0], name), member(copies[1], name)];
        let value = match &sides {
            [Some(left), Some(right)] if left == right => left.clone(),
            _ => [Value::Null, Value::Bool(false), Value::Bool(true)]
                .into_iter()
                .find(|value| !sides.iter().flatten().any(|side| side == value))
                .unwrap_or(Value::Null),
        };
        fields.insert(name.clone(), value);
    }
    BaseRow {
        key: key.clone(),
        tag: ChangeTag::Service(String::new()),
        version: None,
        revision: None,
        epoch: None,
        deleted: None,
        fields: Some(Value::Object(fields)),
        created_ms: None,
    }
}

impl ServiceSync {
    pub(super) async fn team_push(&self, ctx: &PassCtx, info: &ScopeInfo) -> Result<TeamPush, SyncError> {
        let ScopeName::Team(team) = info.scope else {
            return Ok(TeamPush::Plain);
        };
        let pinned = pinned(begin(&self.state).await?.as_mut(), info.scope).await?;
        let listed = ctx.body.lists(CAPABILITY);
        let state = info.library.as_ref().map(|library| library.state);
        // An edit from before the account's role was taken away.
        let not_writable = TeamPush::Waits(TeamLibraryError::NotWritable.code());
        let plain = if writes(info.role) {
            TeamPush::Plain
        } else {
            not_writable
        };
        if !listed {
            return Ok(if pinned {
                TeamPush::Undone(SERVER_TOO_OLD)
            } else {
                plain
            });
        }
        match state {
            Some(LibraryState::Sealing | LibraryState::Sealed) => {}
            None | Some(LibraryState::Off) if pinned => {
                return Ok(TeamPush::Undone(TeamLibraryError::SealingUndone.code()));
            }
            Some(LibraryState::Off) if self.library_empty(info.scope).await? => {
                return Ok(TeamPush::Waits(TeamLibraryError::EncryptionOff.code()));
            }
            None | Some(LibraryState::Off) => return Ok(plain),
        }
        if !writes(info.role) {
            return Ok(not_writable);
        }
        if self.keys.team_needs_update(team).await? {
            return Ok(TeamPush::Waits(self.no_key_error(team).await?.code()));
        }
        if !ctx.keys_ready || !ctx.approved {
            return Ok(TeamPush::Waits(TeamLibraryError::NotConfirmed.code()));
        }
        match self.keys.team_writing_version(team).await {
            Ok(version) => Ok(TeamPush::Sealed(version)),
            Err(SyncError::Rejected {
                code: RejectedCode::RotationDue,
            }) => Ok(TeamPush::Waits(ROTATION_DUE)),
            Err(
                error @ (SyncError::Rejected { .. }
                | SyncError::NotAllowed { .. }
                | SyncError::Locked { .. }
                | SyncError::Keys(_)
                | SyncError::Unimplemented { .. }),
            ) => {
                tracing::debug!(code = error.code(), "a team's items wait for its key");
                Ok(TeamPush::Waits(self.no_key_error(team).await?.code()))
            }
            Err(error) => Err(error),
        }
    }

    // Why this device writes nothing under a team key it holds; None while the key is in order.
    pub(super) async fn team_key_wait(&self, team: TeamId) -> Result<Option<TeamLibraryError>, SyncError> {
        let row = begin(&self.state)
            .await?
            .get(&RowKey::KeyVersion(ScopeName::Team(team), KeyPurpose::Team))
            .await?;
        let Some(Row::KeyVersion(row)) = row else {
            return Ok(None);
        };
        Ok(match (row.state, row.stopped_cause) {
            (KeyVersionState::Ok, _) => None,
            (KeyVersionState::Ended, _) => Some(TeamLibraryError::KeyEnded),
            (KeyVersionState::Stopped, Some(StoppedCause::RestartHeld)) => Some(TeamLibraryError::NotConfirmed),
            (KeyVersionState::Stopped, _) => Some(TeamLibraryError::KeyStopped),
        })
    }

    // An alarm about the team's key says more than the update it also waits for (0051, Key suites).
    pub(super) async fn waits_only_for_update(&self, team: TeamId) -> Result<bool, SyncError> {
        Ok(self.keys.team_needs_update(team).await?
            && self.team_key_wait(team).await?.is_none()
            && self.keys.version_behind_key_change(team).await?.is_none())
    }

    pub(super) async fn no_key_error(&self, team: TeamId) -> Result<TeamLibraryError, SyncError> {
        if self.waits_only_for_update(team).await? {
            return Ok(TeamLibraryError::UpdateNeeded);
        }
        if self.team_has_no_key(team).await? {
            return Ok(TeamLibraryError::NoTeamKey);
        }
        if let Some(wait) = self.team_key_wait(team).await? {
            return Ok(wait);
        }
        Ok(match self.keys.version_behind_key_change(team).await? {
            Some(Start::Next) => TeamLibraryError::KeyStopped,
            Some(Start::Over) | None => TeamLibraryError::NotConfirmed,
        })
    }

    // Whether the team is sealed and this account opens none of its items now, so no list, review or conflict shows one
    // (0152, Keys over time). Before the first scopes body the state file says what it saw.
    pub(super) async fn team_hidden(&self, scope: ScopeName) -> Result<bool, SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(false);
        };
        let said = self
            .scopes_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|info| info.scope == scope)
            .filter_map(|info| info.library.as_ref())
            .any(|library| library.state != LibraryState::Off);
        if !said && !self.saw_sealed(scope).await? {
            return Ok(false);
        }
        Ok(!self.keys.team_opens(team).await?)
    }

    pub(super) async fn hidden_teams(
        &self,
        scopes: impl IntoIterator<Item = ScopeName>,
    ) -> Result<HashSet<ScopeName>, SyncError> {
        let mut hidden = HashSet::new();
        for scope in scopes.into_iter().collect::<HashSet<_>>() {
            if self.team_hidden(scope).await? {
                hidden.insert(scope);
            }
        }
        Ok(hidden)
    }

    pub(super) async fn saw_sealed(&self, scope: ScopeName) -> Result<bool, SyncError> {
        let mut txn = begin(&self.state).await?;
        if pinned(txn.as_mut(), scope).await? {
            return Ok(true);
        }
        Ok(txn
            .scan(&RowRange::Scope(Table::Held, scope))
            .await?
            .iter()
            .any(|row| match row {
                Row::Held(row) => {
                    is_team_data(scope, &row.key.kind) && row.record.fields.as_ref().is_some_and(is_sealed_body)
                }
                _ => false,
            }))
    }

    // Why a hidden team shows nothing, unless the last pass met something the person has to know first.
    pub(super) async fn hidden_problem(&self, team: TeamId, met: Option<String>) -> Result<String, SyncError> {
        if let Some(met) = met.filter(|code| *code == SERVER_TOO_OLD || *code == TeamLibraryError::SealingUndone.code())
        {
            return Ok(met);
        }
        Ok(if self.waits_only_for_update(team).await? {
            TeamLibraryError::UpdateNeeded.code()
        } else if self.team_has_no_key(team).await? {
            TeamLibraryError::NoTeamKey.code()
        } else {
            TeamLibraryError::NotConfirmed.code()
        }
        .to_owned())
    }

    // No version record in what the team's pull left, as before its owner created its keys.
    pub(super) async fn team_has_no_key(&self, team: TeamId) -> Result<bool, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::KeyObjects, ScopeName::Team(team)))
            .await?;
        Ok(!rows
            .iter()
            .any(|row| matches!(row, Row::KeyObject(object) if object.kind.known() == Some(Kind::KeyVersion))))
    }

    // No live item in what the team's pull left.
    pub(super) async fn library_empty(&self, scope: ScopeName) -> Result<bool, SyncError> {
        for adapter in self.adapters.in_scope(scope) {
            if library_kind(adapter.kind()).is_some()
                && self
                    .bases_in(scope, adapter.kind())
                    .await?
                    .iter()
                    .any(|base| base.deleted.is_none())
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::api::ids::ChangeTag;
    use crate::api::state::SentRecord;
    use crate::api::transport::PulledRecord;

    fn v(value: u32) -> Version {
        Version::new(value).unwrap()
    }

    fn key() -> RecordKey {
        RecordKey::new(ScopeName::Team(TeamId(Uuid::from_u128(1))), Kind::LibraryQuery, "a")
    }

    fn opened(kv: u32, rv: u32, name: &str) -> OpenedRecord {
        OpenedRecord {
            kv: v(kv),
            rv: v(rv),
            local_id: "a".to_owned(),
            body: RecordBody::Fields(json!({"name": name})),
            digest: [7; 32],
        }
    }

    fn floor(kv: u32, rv: u32, wrote: bool, name: Option<&str>) -> SealedFloorRow {
        SealedFloorRow {
            key: key(),
            copy: Some(FloorCopy {
                kv: v(kv),
                rv: v(rv),
                wrote,
                deleted: false,
                fields: name.map(|name| json!({"name": name})),
            }),
            sent: None,
        }
    }

    // Any other reason can stand over a store that never got the item.
    #[test]
    fn only_a_sealed_copy_that_did_not_count_may_let_the_next_edit_go_up() {
        let sealed = json!({"suite": "tp1", "kv": 1, "nonce": "AAAAAAAAAAAAAAAA", "ct": "A".repeat(200)});
        let row = |reason, fields: serde_json::Value| HeldRow {
            key: key(),
            reason,
            record: PulledRecord {
                kind: key().kind,
                record_id: key().record_id,
                tag: ChangeTag::Service("t".to_owned()),
                fields: Some(fields),
                fields_json: None,
                deleted: None,
                service: None,
            },
        };
        assert!(is_sealed_body(&sealed));

        assert!(did_not_count(&row(HeldReason::Unreadable, sealed.clone())));
        assert!(!did_not_count(&row(HeldReason::Unreadable, json!({"name": "n"}))));
        for reason in [
            HeldReason::UnknownKind,
            HeldReason::AwaitingApproval,
            HeldReason::AwaitingDeviceApproval,
            HeldReason::RefusedInRefill,
            HeldReason::Collides,
            HeldReason::AwaitingStore,
        ] {
            assert!(!did_not_count(&row(reason, sealed.clone())), "{reason:?}");
        }
    }

    fn taken(verdict: &Verdict) -> bool {
        matches!(verdict, Verdict::Take { .. })
    }

    const WRITER: Option<Role> = Some(Role::Editor);

    #[test]
    fn a_delta_takes_a_copy_only_under_the_version_in_force_at_its_place_with_a_floor_too() {
        let held = floor(1, 3, false, Some("a"));
        let edit = opened(1, 4, "b");

        assert!(taken(&judge(
            &edit,
            Some(&held),
            v(2),
            Place::Delta(Some(v(1))),
            WRITER
        )));
        assert_eq!(
            judge(&edit, Some(&held), v(2), Place::Delta(Some(v(2))), WRITER),
            Verdict::Keep { write_back: false }
        );
    }

    #[test]
    fn a_copy_past_the_version_in_force_at_its_place_waits_for_a_snapshot() {
        let held = floor(1, 3, false, Some("a"));
        let newer = opened(2, 1, "b");

        for in_force in [None, Some(v(1))] {
            assert_eq!(
                judge(&newer, Some(&held), v(2), Place::Delta(in_force), WRITER),
                Verdict::Wait
            );
        }
        assert!(taken(&judge(&newer, Some(&held), v(2), Place::Snapshot, WRITER)));
        assert_eq!(
            judge(&newer, Some(&held), v(1), Place::Snapshot, WRITER),
            Verdict::Keep { write_back: false }
        );
    }

    #[test]
    fn a_snapshot_takes_older_versions_and_nothing_below_a_floor() {
        let held = floor(2, 1, false, Some("a"));

        assert!(taken(&judge(&opened(1, 9, "b"), None, v(2), Place::Snapshot, WRITER)));
        assert_eq!(
            judge(&opened(1, 9, "b"), Some(&held), v(2), Place::Snapshot, WRITER),
            Verdict::Keep { write_back: true }
        );
        assert!(!taken(&judge(&opened(3, 1, "b"), None, v(2), Place::Snapshot, WRITER)));
    }

    #[test]
    fn a_write_back_needs_a_copy_a_role_that_writes_and_vouching() {
        let older = opened(1, 1, "b");
        let refused = |held: &SealedFloorRow, newest: u32, role: Option<Role>| {
            judge(&older, Some(held), v(newest), Place::Snapshot, role)
        };

        let taken_now = floor(1, 5, false, Some("a"));
        assert_eq!(refused(&taken_now, 1, WRITER), Verdict::Keep { write_back: true });
        assert_eq!(refused(&taken_now, 2, WRITER), Verdict::Keep { write_back: false });
        assert_eq!(
            refused(&floor(1, 5, true, Some("a")), 2, WRITER),
            Verdict::Keep { write_back: true }
        );
        assert_eq!(
            refused(&taken_now, 1, Some(Role::Member)),
            Verdict::Keep { write_back: false }
        );
        assert_eq!(refused(&taken_now, 1, None), Verdict::Keep { write_back: false });
        assert_eq!(
            refused(&floor(1, 5, false, None), 1, WRITER),
            Verdict::Keep { write_back: false }
        );
    }

    #[test]
    fn two_copies_at_one_revision_are_contested_only_by_the_device_that_wrote_its_own() {
        let sibling = opened(1, 2, "b");
        let mut sent = floor(1, 1, true, Some("a"));
        sent.sent = Some(SentRecord {
            kv: v(1),
            rv: v(2),
            digest: [7; 32],
        });

        assert!(matches!(
            judge(
                &sibling,
                Some(&floor(1, 2, true, Some("a"))),
                v(1),
                Place::Snapshot,
                WRITER
            ),
            Verdict::Contest { .. }
        ));
        assert!(taken(&judge(
            &sibling,
            Some(&floor(1, 2, false, Some("a"))),
            v(1),
            Place::Snapshot,
            WRITER
        )));
        assert!(taken(&judge(
            &sibling,
            Some(&floor(1, 2, false, None)),
            v(1),
            Place::Snapshot,
            WRITER
        )));
        assert_eq!(
            judge(
                &sibling,
                Some(&floor(1, 2, true, Some("b"))),
                v(1),
                Place::Snapshot,
                WRITER
            ),
            Verdict::Same
        );
        assert!(
            matches!(judge(&sibling, Some(&sent), v(1), Place::Snapshot, WRITER), Verdict::Take { floor } if floor.wrote)
        );
    }

    #[test]
    fn the_common_copy_of_two_strangers_differs_from_both_in_each_member_they_disagree_on() {
        let ours = json!({"name": "a", "sort": null, "gone": true});
        let theirs = json!({"name": "a", "sort": false, "new": 1});

        let common = no_common_copy(&key(), [Some(&ours), Some(&theirs)]).fields.unwrap();

        assert_eq!(common["name"], "a");
        for member in ["sort", "gone", "new"] {
            assert_ne!(common.get(member), ours.get(member), "{member}");
            assert_ne!(common.get(member), theirs.get(member), "{member}");
        }
    }
}
