// A team connection's envelopes live as long as the connection does (0152, Writing). Two things delete one: the person's
// clear of a secret of a connection that is here, which is an envelope missing in the store while the team has it, and
// the connection's own deletion once the team took it, which the bases alone say. Any device that writes the library
// sends the second, and the store keeps the envelope until the team let go of it, so neither is ever read as the other.
// A device never ends a deletion another one left half sent while its own person is bringing that connection back.

use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

use tablepro_records::Kind;
use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{TeamLibraryEnvelope, TeamLibraryKind};

use super::super::{ServiceSync, begin};
use super::TeamLibrarySlot;
use super::secrets::{EnvelopeWrites, InPlace, connection_of};
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::state::{BaseRow, HeldRow, Row, RowRange, Table};
use crate::api::team_library::TeamConnection;
use crate::api::transport::{DeletedReason, PulledRecord};
use crate::engine::{Pending, PendingOp, base_of};

// The ids of a team's connections, without case as an envelope names one.
#[derive(Debug, Default)]
pub(in crate::service) struct TeamConnections {
    here: HashSet<String>,
    live: HashSet<String>,
    deleted: HashSet<String>,
    // Held or contested: what the server has of it is not what the base says.
    open: HashSet<String>,
    // In a publish under way, which asks the person once it has read the team.
    publishing: HashSet<String>,
}

// Names a publish's connections until it ends or is dropped.
pub(super) struct Publishing<'a> {
    slot: &'a TeamLibrarySlot,
    named: Vec<(ScopeName, String)>,
}

impl Drop for Publishing<'_> {
    fn drop(&mut self) {
        let mut publishing = self.slot.publishing.lock().unwrap_or_else(PoisonError::into_inner);
        for named in &self.named {
            if let Some(at) = publishing.iter().position(|held| held == named) {
                publishing.swap_remove(at);
            }
        }
    }
}

impl TeamConnections {
    fn ended(&self, id: &str) -> bool {
        self.deleted.contains(id) && !self.live.contains(id) && !self.here.contains(id)
    }

    fn removed(&self, id: &str) -> bool {
        self.ended(id) && !self.open.contains(id)
    }

    // Whether a held copy or an open question stands between the base and what the team has.
    pub(super) fn is_open(&self, id: &str) -> bool {
        self.open.contains(&id.to_lowercase())
    }

    pub(super) fn is_here(&self, id: &str) -> bool {
        self.here.contains(&id.to_lowercase())
    }

    // Here again over the deletion the team took, which another device may still delete the envelopes for. Its id in any
    // case.
    pub(in crate::service) fn comes_back(&self, id: &str) -> bool {
        let id = &id.to_lowercase();
        self.here.contains(id) && self.deleted.contains(id) && !self.live.contains(id) && !self.open.contains(id)
    }

    // By the last copy pulled, whatever is asked about it.
    pub(super) fn team_has(&self, id: &str) -> bool {
        self.live.contains(&id.to_lowercase())
    }

    pub(super) fn in_team(&self, id: &str) -> bool {
        self.team_has(id) && !self.open.contains(&id.to_lowercase())
    }

    fn takes_envelope(&self, envelope: &str) -> bool {
        parent(envelope).is_some_and(|id| self.removed(&id) && !self.publishing.contains(&id))
    }

    pub(in crate::service) fn brings_envelope_back(&self, envelope: &str) -> bool {
        parent(envelope).is_some_and(|id| self.comes_back(&id))
    }

    // Whether a change the diff found of an envelope goes up now: a clear while the connection is here, a write once the
    // team has the connection, and what is left of a removed one.
    pub(in crate::service) fn lets(&self, pending: &Pending) -> bool {
        if pending.key.kind.known() != Some(Kind::SecretEnvelope) {
            return true;
        }
        let Some(id) = parent(&pending.key.record_id) else {
            return true;
        };
        match pending.op {
            PendingOp::Delete => self.here.contains(&id) || self.removed(&id),
            PendingOp::Write { .. } => self.live.contains(&id) || !self.deleted.contains(&id),
        }
    }
}

// The last of what a snapshot or a page brought of one record.
pub(super) fn last_of<'a>(records: &'a [PulledRecord], kind: Kind, id: &str) -> Option<&'a PulledRecord> {
    records
        .iter()
        .rev()
        .find(|record| record.kind.known() == Some(kind) && library_ids_match(&record.record_id, id))
}

fn base_of_connection<'a>(bases: &'a [BaseRow], connection: &str) -> Option<&'a BaseRow> {
    bases
        .iter()
        .find(|base| library_ids_match(&base.key.record_id, connection))
}

// The revision of a person's removal of the connection once `records` land, None while the team has it.
pub(super) fn removed_at(bases: &[BaseRow], records: &[PulledRecord], connection: &str) -> Option<u64> {
    let (deleted, revision) = match last_of(records, Kind::LibraryConnection, connection) {
        Some(record) => (record.deleted, record.service.as_ref().map(|service| service.revision)),
        None => {
            let base = base_of_connection(bases, connection)?;
            (base.deleted, base.revision)
        }
    };
    revision.filter(|_| deleted == Some(DeletedReason::User))
}

// Whether `record` is the deletion of an envelope from before the removal at `revision`, which left the team with none.
pub(super) fn cleared_before(record: &PulledRecord, revision: u64) -> bool {
    record.deleted == Some(DeletedReason::User)
        && record
            .service
            .as_ref()
            .is_some_and(|service| service.revision < revision)
}

// A restore sends deletions up again under a new epoch, which says nothing of a second one.
fn removed_again(bases: &[BaseRow], records: &[PulledRecord], connection: &str) -> bool {
    let removal = last_of(records, Kind::LibraryConnection, connection)
        .filter(|record| record.deleted == Some(DeletedReason::User));
    let (Some(removal), Some(base)) = (removal, base_of_connection(bases, connection)) else {
        return false;
    };
    base.deleted.is_none()
        || removal
            .service
            .as_ref()
            .is_some_and(|service| base.epoch == Some(service.epoch) && base.revision < Some(service.revision))
}

// The first removal's deletion of `held` never came here, and `deletion` is a later one: the team wrote the envelope
// again in between, by its version, or had none left at the second removal.
fn outlived(held: &BaseRow, deletion: &PulledRecord, removed: u64) -> bool {
    let written_since = deletion.service.as_ref().is_some_and(|service| {
        held.epoch == Some(service.epoch) && held.version.is_some_and(|version| service.version > version + 1)
    });
    written_since || cleared_before(deletion, removed)
}

fn parent(envelope: &str) -> Option<String> {
    connection_of(envelope).map(|(connection, _)| connection.to_lowercase())
}

impl ServiceSync {
    pub(super) fn publishing(&self, scope: ScopeName, connections: &[TeamConnection]) -> Publishing<'_> {
        let slot = &self.team_library;
        let named: Vec<(ScopeName, String)> = connections
            .iter()
            .map(|connection| (scope, connection.id.hyphenated().to_string()))
            .collect();
        slot.publishing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(named.iter().cloned());
        Publishing { slot, named }
    }

    pub(in crate::service) fn in_publish(&self, scope: ScopeName) -> HashSet<String> {
        self.team_library
            .publishing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(of, _)| *of == scope)
            .map(|(_, id)| id.clone())
            .collect()
    }

    // The connections a publish under way names that the team deleted, which the person is asked about next.
    pub(super) async fn about_to_ask(&self, scope: ScopeName) -> Result<Vec<String>, SyncError> {
        let publishing = self.in_publish(scope);
        if publishing.is_empty() {
            return Ok(Vec::new());
        }
        let connections = self.team_connections(scope).await?;
        Ok(publishing.into_iter().filter(|id| connections.ended(id)).collect())
    }

    pub(in crate::service) async fn team_connections(&self, scope: ScopeName) -> Result<TeamConnections, SyncError> {
        let mut out = TeamConnections {
            publishing: self.in_publish(scope),
            ..TeamConnections::default()
        };
        for base in self.bases_in(scope, Kind::LibraryConnection).await? {
            let id = base.key.record_id.to_lowercase();
            match base.deleted {
                None => out.live.insert(id),
                Some(DeletedReason::User) => out.deleted.insert(id),
                Some(DeletedReason::Policy) => false,
            };
        }
        for (kind, adapter) in self.library_adapters(scope) {
            if kind == TeamLibraryKind::Connection {
                let local = adapter.records(scope).await?;
                let ids = local.records.into_iter().map(|record| record.record_id);
                out.here.extend(ids.chain(local.unreadable).map(|id| id.to_lowercase()));
            }
        }
        let connection = KindName::of(Kind::LibraryConnection);
        let mut txn = begin(&self.state).await?;
        for table in [Table::Held, Table::Conflicts] {
            for row in txn.scan(&RowRange::ScopeKind(table, scope, connection.clone())).await? {
                match row {
                    Row::Held(row) => out.open.insert(row.key.record_id.to_lowercase()),
                    Row::Conflict(row) => out.open.insert(row.key.record_id.to_lowercase()),
                    _ => false,
                };
            }
        }
        Ok(out)
    }

    // The envelopes the store still has of connections that ended, once the team has them no more: sent, each would bring
    // back a secret the team deleted. `back` names those a page is about to bring back; None is every one.
    async fn drop_ended_envelopes(&self, scope: ScopeName, back: Option<&HashSet<String>>) -> Result<(), SyncError> {
        if self.readable().is_err() {
            return Ok(());
        }
        let held = self.team_envelopes(scope).await?;
        if held.is_empty() {
            return Ok(());
        }
        let connections = self.team_connections(scope).await?;
        let live: HashSet<String> = self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .into_iter()
            .filter(|base| base.deleted.is_none())
            .map(|base| base.key.record_id)
            .collect();
        let ended = |envelope: &str| {
            parent(envelope).is_some_and(|id| match back {
                // One the person is asked about has this device's own envelopes, which `give_way` settles.
                Some(back) => back.contains(&id) && connections.removed(&id),
                None => connections.removed(&id) && !connections.publishing.contains(&id),
            })
        };
        let removes: Vec<String> = held
            .into_iter()
            .map(|envelope| envelope.id)
            .filter(|id| !live.contains(id) && ended(id))
            .collect();
        let writes = EnvelopeWrites {
            removes,
            ..EnvelopeWrites::default()
        };
        self.write_envelopes(scope, &writes, None).await
    }

    pub(in crate::service) async fn drop_removed_envelopes(&self, scope: ScopeName) -> Result<(), SyncError> {
        self.drop_ended_envelopes(scope, None).await
    }

    // Before a page settles, so what it brings of a connection meets no copy from before the connection's deletion. `lost`
    // names the envelopes a restore of the server took back, whose older copy here changes nothing.
    pub(in crate::service) async fn drop_envelopes_before(
        &self,
        scope: ScopeName,
        records: &[PulledRecord],
        lost: &HashSet<String>,
    ) -> Result<(), SyncError> {
        let back: HashSet<String> = records
            .iter()
            .filter(|record| record.deleted.is_none())
            .filter_map(|record| match record.kind.known() {
                Some(Kind::LibraryConnection) => Some(record.record_id.to_lowercase()),
                Some(Kind::SecretEnvelope) => parent(&record.record_id),
                _ => None,
            })
            .collect();
        let touches = |record: &PulledRecord| {
            matches!(
                record.kind.known(),
                Some(Kind::LibraryConnection | Kind::SecretEnvelope)
            )
        };
        if !matches!(scope, ScopeName::Team(_)) || !records.iter().any(touches) {
            return Ok(());
        }
        self.keep_places(scope, records).await?;
        self.drop_older_copies(scope, records, lost).await?;
        if !back.is_empty() {
            self.drop_ended_envelopes(scope, Some(&back)).await?;
            self.give_way(scope, records).await?;
        }
        self.give_up_untyped(scope, records, lost).await?;
        self.keep_agreed(scope, records, lost).await
    }

    // A connection is removed once more, whether this device saw it come back or only its later deletion: what it kept of
    // the first removal is no longer the team's last password, which goes with this one or was never set. An envelope here
    // that is only such a copy goes too. A newer one the team still has is `give_way`'s.
    async fn drop_older_copies(
        &self,
        scope: ScopeName,
        records: &[PulledRecord],
        lost: &HashSet<String>,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        if self.readable().is_err() {
            return Ok(());
        }
        let mut older = self.team_local(scope).await?.kept_envelopes;
        if older.is_empty() {
            return Ok(());
        }
        let bases = self.bases_in(scope, Kind::LibraryConnection).await?;
        let mut live = self.bases_in(scope, Kind::SecretEnvelope).await?;
        live.retain(|base| base.deleted.is_none());
        older.retain(|copy| {
            let Some((connection, _)) = connection_of(&copy.id) else {
                return false;
            };
            match live.iter().find(|base| base.key.record_id == copy.id) {
                Some(held) => {
                    let deletion = last_of(records, Kind::SecretEnvelope, &copy.id)
                        .filter(|record| record.deleted.is_some() && !lost.contains(&copy.id));
                    let removed_here =
                        base_of_connection(&bases, connection).is_some_and(|base| base.deleted.is_some());
                    removed_here
                        && deletion
                            .zip(removed_at(&bases, records, connection))
                            .is_some_and(|(deletion, removed)| outlived(held, deletion, removed))
                }
                None => removed_again(&bases, records, connection),
            }
        });
        if older.is_empty() {
            return Ok(());
        }
        let mut writes = EnvelopeWrites::default();
        for held in self.team_envelopes(scope).await? {
            if let Some(copy) = older.iter().find(|copy| copy.id == held.id)
                && self.is_same_secret(team, copy, &held).await?
            {
                writes.removes.push(held.id);
            }
        }
        self.write_envelopes(scope, &writes, None).await?;
        self.update_local(scope, move |local| {
            local
                .kept_envelopes
                .retain(|copy| !older.iter().any(|older| older.id == copy.id));
        })
        .await
    }

    // An envelope that holds no more than the team's password from before a removal, brought back by Keep Mine or sealed
    // again by a save, gives way to one the team got after that removal. One the person set stays.
    async fn give_way(&self, scope: ScopeName, records: &[PulledRecord]) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        if self.readable().is_err() {
            return Ok(());
        }
        let kept = self.team_local(scope).await?.kept_envelopes;
        if kept.is_empty() {
            return Ok(());
        }
        let held = self.team_envelopes(scope).await?;
        let known = self.team_connections(scope).await?;
        let removals = self.bases_in(scope, Kind::LibraryConnection).await?;
        let bases = self.bases_in(scope, Kind::SecretEnvelope).await?;
        let mut writes = EnvelopeWrites::default();
        let mut copies = Vec::new();
        for record in records
            .iter()
            .filter(|record| record.kind.known() == Some(Kind::SecretEnvelope) && record.deleted.is_none())
        {
            let id = &record.record_id;
            let here = held.iter().find(|held| held.id == *id);
            let (Some(copy), Some(service), Some((connection, _))) = (
                kept.iter().find(|kept| kept.id == *id),
                record.service.as_ref(),
                connection_of(id),
            ) else {
                continue;
            };
            // With no removal to answer, `settle_unsent_envelopes` decides once the connection's place is settled too.
            if known.in_team(connection) {
                continue;
            }
            // A save that changed neither the place nor the password wrote no envelope: the kept copy is what it has.
            let mine = here.unwrap_or(copy);
            let since_the_removal = removals.iter().any(|base| {
                library_ids_match(&base.key.record_id, connection) && Some(service.revision) > base.revision
            });
            let Some(theirs) = record
                .fields
                .as_ref()
                .filter(|fields| since_the_removal && **fields != mine.fields)
                .map(|fields| TeamLibraryEnvelope {
                    id: id.clone(),
                    fields: fields.clone(),
                })
            else {
                continue;
            };
            match self.in_place_of(team, copy, mine, &theirs).await? {
                None => {}
                Some(InPlace::Theirs) if here.is_none() => {}
                Some(InPlace::Sealed(fields)) => {
                    writes.puts.push(TeamLibraryEnvelope { id: id.clone(), fields });
                    copies.push(theirs);
                }
                // Against a base still live, the store without it would read as the person's clear.
                Some(InPlace::Theirs) => match bases
                    .iter()
                    .find(|base| base.key.record_id == *id && base.deleted.is_none())
                    .and_then(|base| base.fields.clone())
                {
                    Some(fields) => writes.puts.push(TeamLibraryEnvelope { id: id.clone(), fields }),
                    None => writes.removes.push(id.clone()),
                },
            }
        }
        self.write_envelopes(scope, &writes, None).await?;
        self.keep_against_deletion(scope, copies).await
    }

    // The deletions of every envelope the team still has of a connection it removed. One this device could not take goes
    // under the tag the server serves.
    pub(in crate::service) async fn envelopes_of_removed(
        &self,
        scope: ScopeName,
        connections: &TeamConnections,
    ) -> Result<Vec<Pending>, SyncError> {
        let mut bases: HashMap<RecordKey, BaseRow> = self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .into_iter()
            .filter(|base| base.deleted.is_none())
            .map(|base| (base.key.clone(), base))
            .collect();
        let envelope = KindName::of(Kind::SecretEnvelope);
        for row in begin(&self.state)
            .await?
            .scan(&RowRange::ScopeKind(Table::Held, scope, envelope))
            .await?
        {
            if let Row::Held(HeldRow { key, record, .. }) = row
                && record.deleted.is_none()
            {
                bases.insert(key.clone(), base_of(&key, false, &record));
            }
        }
        let mut out: Vec<Pending> = bases
            .into_values()
            .filter(|base| connections.takes_envelope(&base.key.record_id))
            .map(|base| Pending {
                key: base.key.clone(),
                base: Some(base),
                op: PendingOp::Delete,
                wire_id: None,
            })
            .collect();
        out.sort_by(|a, b| a.key.record_id.cmp(&b.key.record_id));
        Ok(out)
    }

    // Whether the team still has an envelope of a connection whose deletion goes up now.
    pub(in crate::service) async fn leaves_envelopes(
        &self,
        scope: ScopeName,
        pending: &[Pending],
    ) -> Result<bool, SyncError> {
        let going: HashSet<String> = pending
            .iter()
            .filter(|pending| {
                pending.op == PendingOp::Delete && pending.key.kind.known() == Some(Kind::LibraryConnection)
            })
            .map(|pending| pending.key.record_id.to_lowercase())
            .collect();
        if going.is_empty() {
            return Ok(false);
        }
        Ok(self
            .bases_in(scope, Kind::SecretEnvelope)
            .await?
            .iter()
            .any(|base| base.deleted.is_none() && parent(&base.key.record_id).is_some_and(|id| going.contains(&id))))
    }
}
