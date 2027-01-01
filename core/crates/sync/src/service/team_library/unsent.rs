// The edits still on this device, read as a push would build them but without sending or writing anything: the diff
// of each library kind, the server's refusals, the open conflicts and 0.88's edits still to apply. A discard puts the
// store back at the team's copy, so the diff holds nothing more.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use tablepro_records::Kind;
use tablepro_records::record_id::library_ids_match;
use tablepro_storage::TeamLibraryKind;

use super::super::library_seal::{deletes_held, holds_back, is_sealed_body};
use super::super::push::{fingerprint, going_up, waits_since};
use super::super::{ServiceSync, Session, begin};
use super::send::Opened;
use super::settling::UnsentPassword;
use super::{library_kind, listed, team_of};
use crate::adapters::approval;
use crate::adapters::fields::with_members_of;
use crate::api::adapter::LocalChange;
use crate::api::control::conflict_digest;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::state::{BaseRow, HeldReason, HeldRow, Row, RowKey, RowRange, Table};
use crate::api::team_library::{TeamItemRef, TeamLibraryError, UnsentState, UnsentTeamEdit};
use crate::api::transport::PulledRecord;
use crate::engine::{PendingOp, diff};

// One record of a team that differs from what the team holds.
pub(in crate::service) struct Unsent {
    pub(super) key: RecordKey,
    pub(super) kind: TeamLibraryKind,
    pub(in crate::service) state: UnsentState,
    pub(super) deletion: bool,
    pub(super) fields: Option<Value>,
    pub(super) base: Option<BaseRow>,
    // A conflict's, as the conflict sheet shows it, which its answer names.
    pub(super) digest: Option<[u8; 32]>,
}

pub(super) fn name_of(fields: Option<&Value>) -> Option<String> {
    fields
        .and_then(|fields| fields.get("name"))
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

impl ServiceSync {
    // The pending diff and the conflicts of one team scope. A record held back by a pull still lists the edit the store
    // holds of it, which waits for the hold: only a copy missing because the whole record waits is not an edit.
    pub(in crate::service) async fn team_diff(&self, scope: ScopeName) -> Result<Vec<Unsent>, SyncError> {
        let mut skip: HashMap<KindName, HashSet<String>> = HashMap::new();
        let mut held_back: HashSet<RecordKey> = HashSet::new();
        let mut deletions: HashSet<RecordKey> = HashSet::new();
        for row in begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?
        {
            if let Row::Conflict(row) = row {
                skip.entry(row.key.kind).or_default().insert(row.key.record_id);
            }
        }
        {
            let mut txn = begin(&self.state).await?;
            for row in txn.scan(&RowRange::Scope(Table::Held, scope)).await? {
                if let Row::Held(row) = row
                    && holds_back(txn.as_mut(), &row).await?
                {
                    if deletes_held(txn.as_mut(), &row).await? {
                        deletions.insert(row.key.clone());
                    }
                    held_back.insert(row.key);
                }
            }
        }
        let mut refused = self.refused_in(scope).await?;
        refused.retain(|_, refusal| !waits_since(refusal));
        let held = approval::held_members(begin(&self.state).await?.as_mut(), scope).await?;
        let mut out = Vec::new();
        for (kind, adapter) in self.library_adapters(scope) {
            let record_kind = adapter.kind();
            let none: HashSet<String> = HashSet::new();
            let skipped = skip.get(&KindName::of(record_kind)).unwrap_or(&none);
            let mut items = self.item_diff(scope, &adapter, &held, skipped).await?;
            for pending in std::mem::take(&mut items.diffed.pending) {
                let waits = held_back.contains(&pending.key);
                if waits && matches!(pending.op, PendingOp::Delete) && !deletions.contains(&pending.key) {
                    continue;
                }
                let print = fingerprint(&items.sent(&pending).change());
                let state = match refused.get(&pending.key) {
                    Some(row) if row.digest == print => UnsentState::Refused { code: row.code.clone() },
                    _ if waits => UnsentState::Waiting,
                    _ => UnsentState::Pending,
                };
                let (deletion, fields) = match &pending.op {
                    PendingOp::Write { fields, .. } => (false, Some(fields.clone())),
                    PendingOp::Delete => (true, None),
                };
                out.push(Unsent {
                    digest: None,
                    key: pending.key,
                    kind,
                    state,
                    deletion,
                    fields,
                    base: pending.base,
                });
            }
            for (key, code) in std::mem::take(&mut items.diffed.refused) {
                let fields = items
                    .local
                    .records
                    .iter()
                    .find(|record| record.record_id == key.record_id)
                    .map(|record| record.fields.clone());
                let base = items.bases.iter().find(|base| base.key == key).cloned();
                out.push(Unsent {
                    digest: None,
                    key,
                    kind,
                    state: UnsentState::Refused { code: code.to_owned() },
                    deletion: false,
                    fields,
                    base,
                });
            }
        }
        out.extend(self.team_conflicts(scope).await?);
        Ok(out)
    }

    // The unsent passwords whose connection has nothing else unsent.
    pub(in crate::service) async fn passwords_alone(
        &self,
        scope: ScopeName,
        unsent: &[Unsent],
    ) -> Result<Vec<UnsentPassword>, SyncError> {
        let mut passwords = self.unsent_passwords(scope).await?;
        passwords.retain(|password| {
            !unsent.iter().any(|unsent| {
                unsent.kind == TeamLibraryKind::Connection
                    && library_ids_match(&unsent.key.record_id, &password.connection)
            })
        });
        Ok(passwords)
    }

    // The envelopes the push would send as the server refused them.
    async fn refused_passwords(&self, scope: ScopeName) -> Result<HashMap<String, String>, SyncError> {
        let kind = Kind::SecretEnvelope;
        let mut refused = self.refused_in(scope).await?;
        refused.retain(|key, refusal| key.kind.known() == Some(kind) && !waits_since(refusal));
        let adapters = self.adapters.in_scope(scope);
        let Some(adapter) = adapters.iter().find(|adapter| adapter.kind() == kind) else {
            return Ok(HashMap::new());
        };
        if refused.is_empty() {
            return Ok(HashMap::new());
        }
        let (records, bases) = (adapter.records(scope).await?, self.bases_in(scope, kind).await?);
        let held = approval::held_members(begin(&self.state).await?.as_mut(), scope).await?;
        let local = going_up(kind, scope, records, &bases, &held);
        let diffed = diff(scope, kind, &local, &bases, &HashSet::new());
        Ok(diffed
            .pending
            .into_iter()
            .filter_map(|pending| {
                let refusal = refused.remove(&pending.key)?;
                (refusal.digest == fingerprint(&pending.change())).then_some((pending.key.record_id, refusal.code))
            })
            .collect())
    }

    // The edits that wait because the team's copy of their item is under a key this device can't reach, while the key it
    // seals under works: no pass ends that wait, only a new copy of the item or the older keys. A copy that opens only
    // waits for its place, which the next pass finds.
    pub(in crate::service) async fn edits_on_unreadable(
        &self,
        scope: ScopeName,
    ) -> Result<HashSet<RecordKey>, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Held, scope))
            .await?;
        let mut held: HashMap<RecordKey, PulledRecord> = rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row)
                    if row.reason == HeldReason::AwaitingDeviceApproval
                        && row.record.fields.as_ref().is_some_and(is_sealed_body) =>
                {
                    Some((row.key, row.record))
                }
                _ => None,
            })
            .collect();
        if held.is_empty() {
            return Ok(HashSet::new());
        }
        let ScopeName::Team(team) = scope else {
            return Ok(HashSet::new());
        };
        let (keys, records): (Vec<RecordKey>, Vec<PulledRecord>) = self
            .team_diff(scope)
            .await?
            .into_iter()
            .filter(|unsent| unsent.state == UnsentState::Waiting)
            .filter_map(|unsent| held.remove_entry(&unsent.key))
            .unzip();
        let opened = self.open_rows(team, &records.iter().collect::<Vec<_>>()).await?;
        Ok(keys
            .into_iter()
            .zip(opened)
            .filter(|(_, opened)| !matches!(opened, Opened::Record(_)))
            .map(|(key, _)| key)
            .collect())
    }

    // Each as an edit of its connection.
    async fn password_edits(
        &self,
        scope: ScopeName,
        unsent: &[Unsent],
        hidden: bool,
    ) -> Result<Vec<(TeamItemRef, Option<String>, UnsentState)>, SyncError> {
        let passwords = self.passwords_alone(scope, unsent).await?;
        if passwords.is_empty() {
            return Ok(Vec::new());
        }
        let connections = self.team_items(scope).await?;
        let refused = self.refused_passwords(scope).await?;
        Ok(passwords
            .into_iter()
            .map(|password| {
                let code = password.envelopes.iter().find_map(|id| refused.get(id));
                let connection = connections.iter().find(|item| {
                    item.kind == TeamLibraryKind::Connection && library_ids_match(&item.id, &password.connection)
                });
                let item = TeamItemRef {
                    kind: TeamLibraryKind::Connection,
                    id: connection.map_or(password.connection, |item| item.id.clone()),
                };
                let name = name_of(connection.map(|item| &item.fields).filter(|_| !hidden));
                let state = code.map_or(UnsentState::Pending, |code| UnsentState::Refused { code: code.clone() });
                (item, name, state)
            })
            .collect())
    }

    pub(super) async fn team_conflicts(&self, scope: ScopeName) -> Result<Vec<Unsent>, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let Row::Conflict(row) = row else { return None };
                let kind = library_kind(row.key.kind.known()?)?;
                let digest = conflict_digest(row.base.as_ref(), row.mine.as_ref(), row.theirs.as_ref());
                Some(Unsent {
                    kind,
                    digest: Some(digest),
                    state: UnsentState::Conflict,
                    deletion: row.mine.is_none(),
                    fields: row.mine.or(row.theirs),
                    base: None,
                    key: row.key,
                })
            })
            .collect())
    }

    pub(super) async fn team_unsent(&self, session: &Session) -> Result<Vec<UnsentTeamEdit>, SyncError> {
        let mut out = Vec::new();
        for scope in self.known_teams(session).await? {
            let Some(team) = team_of(scope) else { continue };
            let reached = match &session.body {
                Some(_) => session.info(scope).is_some(),
                None => self.scope_row(scope).await?.is_none_or(|row| listed(&row)),
            };
            // A lost team has no row either, so only the server's answer says the account is back.
            let back = session.info(scope).is_some();
            // The team's own copy names nothing to someone who may not open it, and a deletion has no other.
            let hidden = self.team_hidden(scope).await?;
            let local = self.team_local(scope).await?;
            // Its items are gone and its rows not yet, which reads as deletions.
            let diff = if local.leaving {
                Vec::new()
            } else {
                self.team_diff(scope).await?
            };
            let unreadable = if self.problem(scope).as_deref() == Some(TeamLibraryError::ItemUnreadable.code()) {
                self.edits_on_unreadable(scope).await?
            } else {
                HashSet::new()
            };
            let passwords = self.password_edits(scope, &diff, hidden).await?;
            let sending: Vec<String> = passwords.iter().map(|(item, _, _)| item.id.clone()).collect();
            for (item, name, state) in passwords {
                out.push(UnsentTeamEdit {
                    team,
                    item,
                    name,
                    deletion: false,
                    state: if reached { state } else { unreached() },
                });
            }
            for password in &local.left_passwords {
                let connection =
                    |kind, id: &str| kind == TeamLibraryKind::Connection && library_ids_match(id, &password.connection);
                if diff.iter().any(|unsent| connection(unsent.kind, &unsent.key.record_id))
                    || local.imports.iter().any(|edit| connection(edit.kind, &edit.id))
                    || sending.iter().any(|id| connection(TeamLibraryKind::Connection, id))
                {
                    continue;
                }
                out.push(UnsentTeamEdit {
                    team,
                    item: TeamItemRef {
                        kind: TeamLibraryKind::Connection,
                        id: password.connection.clone(),
                    },
                    name: password.name.clone(),
                    deletion: false,
                    state: left_state(password.refused.clone(), reached, back),
                });
            }
            for unsent in diff {
                let mine = unsent.fields.as_ref().filter(|_| !(hidden && unsent.deletion));
                let team_s = unsent.base.as_ref().and_then(|base| base.fields.as_ref());
                let name = name_of(mine).or_else(|| name_of(team_s.filter(|_| !hidden)));
                let state = if unreadable.contains(&unsent.key) {
                    UnsentState::Refused {
                        code: TeamLibraryError::ItemUnreadable.code().to_owned(),
                    }
                } else {
                    unsent.state
                };
                out.push(UnsentTeamEdit {
                    team,
                    item: TeamItemRef {
                        kind: unsent.kind,
                        id: unsent.key.record_id,
                    },
                    name,
                    deletion: unsent.deletion,
                    state: if reached { state } else { unreached() },
                });
            }
            for imported in local.imports {
                out.push(UnsentTeamEdit {
                    team,
                    name: name_of(imported.fields.as_ref())
                        .or_else(|| name_of(imported.base_fields.as_ref().filter(|_| !hidden))),
                    deletion: imported.fields.is_none(),
                    state: left_state(imported.refused, reached, back),
                    item: TeamItemRef {
                        kind: imported.kind,
                        id: imported.id,
                    },
                });
            }
        }
        Ok(out)
    }

    // Every unsent edit of `only`, or of every team, goes: the store takes the team's copy back, a conflict keeps
    // theirs, a refusal is forgotten and 0.88's edits still waiting are dropped. Nothing is sent.
    pub(super) async fn discard(&self, session: &Session, only: Option<ScopeName>) -> Result<(), SyncError> {
        // The rows of a team on its way out would bring its items back below (0167).
        self.finish_leaving().await?;
        let scopes = match only {
            Some(scope) => vec![scope],
            None => self.known_teams(session).await?,
        };
        self.finish_saves().await?;
        for scope in scopes {
            // Before the conflicts go, which hold back this device's envelopes of their connections.
            self.revert_envelopes(scope, None, None).await?;
            // The team keeps its copy of each, so none becomes this device's.
            let mut reverted = Vec::new();
            for row in self.team_conflicts(scope).await? {
                self.conflict_table()
                    .discard(&row.key, row.digest.unwrap_or_default())
                    .await?;
                reverted.push((row.kind, row.key.record_id));
            }
            self.drop_restores(scope).await?;
            reverted.extend(self.revert(scope).await?);
            self.forget_refusals(scope).await?;
            // The team never took these, and each source is still where it was.
            self.forget_moves_into(&scope.wire(), &reverted).await?;
            self.update_local(scope, move |local| {
                local.imports.clear();
                local.left_passwords.clear();
                local.kept_envelopes.clear();
                local.agreed_envelopes.clear();
                local.set_envelopes.clear();
                local.claims.retain(|claim| {
                    !reverted
                        .iter()
                        .any(|key| claim.kind == key.0 && library_ids_match(&claim.id, &key.1))
                });
            })
            .await?;
        }
        self.refresh_counts().await;
        Ok(())
    }

    // A library record's refusal goes with what it refused, here and after a restart (0066, `refused`).
    pub(super) async fn forget_refusals(&self, scope: ScopeName) -> Result<(), SyncError> {
        let rows = self.refused_in(scope).await?;
        let keys: Vec<RecordKey> = rows
            .into_keys()
            .filter(|key| key.kind.known().and_then(library_kind).is_some())
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        for key in keys {
            txn.delete(&RowKey::Refused(key)).await?;
        }
        txn.commit().await?;
        Ok(())
    }

    // The store's copy of each pending record back at its base, with each member that waits for the person at the value
    // its row held back, so a discard approves nothing and the review still asks.
    async fn revert(&self, scope: ScopeName) -> Result<Vec<(TeamLibraryKind, String)>, SyncError> {
        let held = approval::held_members(begin(&self.state).await?.as_mut(), scope).await?;
        let pending = self.team_diff(scope).await?;
        let mut reverted = Vec::new();
        for (kind, adapter) in self.library_adapters(scope) {
            let records = adapter.records(scope).await?.records;
            let mut changes = Vec::new();
            for unsent in pending.iter().filter(|unsent| unsent.kind == kind) {
                if unsent.state == UnsentState::Conflict {
                    continue;
                }
                let id = unsent.key.record_id.clone();
                let stored = records
                    .iter()
                    .find(|record| record.record_id == id)
                    .map(|record| &record.fields);
                let live = unsent.base.as_ref().filter(|base| base.deleted.is_none());
                let members = held.asked(&unsent.key.kind, &id);
                reverted.push((kind, id.clone()));
                let Some(base) = live.and_then(|live| live.fields.as_ref().map(|fields| (live, fields))) else {
                    changes.push(LocalChange::Delete { record_id: id });
                    continue;
                };
                if let Some(stored) = stored {
                    let held_back = held.as_held_back(&unsent.key.kind, &id, stored);
                    changes.push(LocalChange::Put {
                        record_id: id,
                        fields: with_members_of(adapter.kind(), scope, base.1, Some(&held_back), &members),
                    });
                    continue;
                }
                // Nothing here holds the approved values, so the team's copy comes back through the approval queue
                // and a member still waiting keeps the whole record out of the store.
                if let Some(fields) = self
                    .restore_waiting(adapter.kind(), &unsent.key, base.0, base.1)
                    .await?
                {
                    changes.push(LocalChange::Put { record_id: id, fields });
                }
            }
            if !changes.is_empty() {
                self.check_stop()?;
                adapter.apply(scope, changes).await?;
            }
        }
        Ok(reverted)
    }
}

impl ServiceSync {
    async fn restore_waiting(
        &self,
        kind: tablepro_records::Kind,
        key: &RecordKey,
        base: &BaseRow,
        fields: &Value,
    ) -> Result<Option<Value>, SyncError> {
        let mut txn = begin(&self.state).await?;
        let rows = approval::rows_of(txn.as_mut(), key).await?;
        let split = approval::split(kind, key, None, fields, &rows);
        approval::write(txn.as_mut(), key, &split).await?;
        if split.hold {
            txn.put(Row::Held(HeldRow {
                key: key.clone(),
                reason: HeldReason::AwaitingApproval,
                record: PulledRecord {
                    kind: key.kind.clone(),
                    record_id: key.record_id.clone(),
                    tag: base.tag.clone(),
                    fields: Some(fields.clone()),
                    fields_json: None,
                    deleted: None,
                    service: None,
                },
            }))
            .await?;
        }
        self.check_stop()?;
        txn.commit().await?;
        Ok((!split.hold).then_some(split.fields))
    }
}

// A team this sign-in no longer reaches takes nothing: its edits stay listed until they are discarded.
fn unreached() -> UnsentState {
    UnsentState::Refused {
        code: TeamLibraryError::UnknownTeam.code().to_owned(),
    }
}

// The stored loss outlives the return to the team until a pass gets through.
fn left_state(refused: Option<String>, reached: bool, back: bool) -> UnsentState {
    match refused.filter(|code| !back || code != TeamLibraryError::UnknownTeam.code()) {
        Some(code) => UnsentState::Refused { code },
        None if reached => UnsentState::Waiting,
        None => unreached(),
    }
}

// Whether a team's record has nothing left to send: neither in its diff nor waiting in a conflict.
pub(super) fn settled(unsent: &[Unsent], kind: TeamLibraryKind, id: &str) -> bool {
    !unsent
        .iter()
        .any(|unsent| unsent.kind == kind && tablepro_records::record_id::library_ids_match(&unsent.key.record_id, id))
}
