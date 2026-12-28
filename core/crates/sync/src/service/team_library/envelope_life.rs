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
use super::secrets::{EnvelopeWrites, InPlace, connection_of};
use super::{TeamLibrarySlot, library_kind, over_removal};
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

    // Here again over the deletion the team took, which another device may still delete the envelopes for. Its id in any
    // case.
    pub(in crate::service) fn comes_back(&self, id: &str) -> bool {
        let id = &id.to_lowercase();
        self.here.contains(id) && self.deleted.contains(id) && !self.live.contains(id) && !self.open.contains(id)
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

    // Before a page settles, so what it brings of a connection meets no copy from before the connection's deletion.
    pub(in crate::service) async fn drop_envelopes_before(
        &self,
        scope: ScopeName,
        records: &[PulledRecord],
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
        let cleared = records
            .iter()
            .any(|record| record.kind.known() == Some(Kind::SecretEnvelope) && record.deleted.is_some());
        if !matches!(scope, ScopeName::Team(_)) || (back.is_empty() && !cleared) {
            return Ok(());
        }
        if !back.is_empty() {
            self.drop_ended_envelopes(scope, Some(&back)).await?;
        }
        self.give_way(scope, records).await
    }

    // An envelope that holds no more than the team's password from before a removal, brought back by Keep Mine or sealed
    // again by a save, gives way to one the team got after that removal. One the person set stays.
    #[expect(
        clippy::too_many_lines,
        reason = "handles newer envelopes, post-revival clears, and empty revivals together"
    )]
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
        let removals = self.bases_in(scope, Kind::LibraryConnection).await?;
        let bases = self.bases_in(scope, Kind::SecretEnvelope).await?;
        let mut writes = EnvelopeWrites::default();
        let mut copies = Vec::new();
        let mut dropped_kept = Vec::new();
        let mut handled = HashSet::new();
        for record in records
            .iter()
            .filter(|record| record.kind.known() == Some(Kind::SecretEnvelope) && record.deleted.is_none())
        {
            let id = &record.record_id;
            handled.insert(id.clone());
            let here = held.iter().find(|held| held.id == *id);
            let (Some(copy), Some(service), Some((connection, _))) = (
                kept.iter().find(|kept| kept.id == *id),
                record.service.as_ref(),
                connection_of(id),
            ) else {
                continue;
            };
            // A save that changed neither the place nor the password wrote no envelope: the kept copy is what it has.
            let mine = here.unwrap_or(copy);
            let connection_base = removals
                .iter()
                .find(|base| library_ids_match(&base.key.record_id, connection));
            let envelope_base = bases.iter().find(|base| base.key.record_id == *id);
            let since_the_removal = match connection_base {
                Some(base) if base.deleted.is_some() => Some(service.revision) > base.revision,
                Some(base) => {
                    Some(service.revision) > base.revision
                        || envelope_base.is_some_and(|env| Some(service.revision) > env.revision)
                }
                None => false,
            };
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
                Some(InPlace::Theirs | InPlace::Sealed(_)) if here.is_none() => copies.push(theirs),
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
                    Some(fields) => {
                        writes.puts.push(TeamLibraryEnvelope { id: id.clone(), fields });
                        copies.push(theirs);
                    }
                    None => writes.removes.push(id.clone()),
                },
            }
        }
        // An explicit clear after the connection came back drops the kept copy, and any store copy matching it.
        for record in records
            .iter()
            .filter(|record| record.kind.known() == Some(Kind::SecretEnvelope) && record.deleted.is_some())
        {
            let id = &record.record_id;
            let (Some(copy), Some(service), Some((connection, _))) = (
                kept.iter().find(|kept| kept.id == *id),
                record.service.as_ref(),
                connection_of(id),
            ) else {
                continue;
            };
            let revived_here = records
                .iter()
                .find(|other| {
                    other.kind.known() == Some(Kind::LibraryConnection)
                        && other.deleted.is_none()
                        && library_ids_match(&other.record_id, connection)
                })
                .and_then(|other| other.service.as_ref().map(|stamp| stamp.revision));
            let connection_base = removals
                .iter()
                .find(|base| library_ids_match(&base.key.record_id, connection));
            let after_revival = match (revived_here, connection_base) {
                (Some(revived_at), _) => service.revision > revived_at,
                (None, Some(base)) if base.deleted.is_none() => Some(service.revision) > base.revision,
                _ => false,
            };
            if !after_revival {
                continue;
            }
            handled.insert(id.clone());
            match held.iter().find(|held| held.id == *id) {
                Some(here) if self.is_same_secret(team, copy, here).await? => writes.removes.push(id.clone()),
                Some(_) => {}
                None => dropped_kept.push(id.clone()),
            }
        }
        // When a connection returns without a live envelope over an open conflict, clear a store copy that only
        // repeats the pre-removal secret, but keep `kept_envelopes` in case the teammate's new password arrives on a
        // later page or pass.
        let open_over_removal: HashSet<String> = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(row)
                    if row.key.kind.known().and_then(library_kind) == Some(TeamLibraryKind::Connection)
                        && over_removal(&row) =>
                {
                    Some(row.key.record_id.to_lowercase())
                }
                _ => None,
            })
            .collect();
        let mut store_only_removes = Vec::new();
        for record in records
            .iter()
            .filter(|record| record.kind.known() == Some(Kind::LibraryConnection) && record.deleted.is_none())
        {
            if !open_over_removal.contains(&record.record_id.to_lowercase()) {
                continue;
            }
            for copy in kept
                .iter()
                .filter(|copy| connection_of(&copy.id).is_some_and(|(id, _)| library_ids_match(id, &record.record_id)))
            {
                if handled.contains(&copy.id)
                    || bases
                        .iter()
                        .any(|base| base.key.record_id == copy.id && base.deleted.is_none())
                {
                    continue;
                }
                if let Some(here) = held.iter().find(|held| held.id == copy.id)
                    && self.is_same_secret(team, copy, here).await?
                {
                    store_only_removes.push(copy.id.clone());
                }
            }
        }
        self.write_envelopes(scope, &writes, None).await?;
        if !store_only_removes.is_empty() {
            let team_wire = scope.wire();
            self.team_commit_check()?;
            self.store_write_holding(None, move |store| {
                store.remove_envelopes_blocking(&team_wire, &store_only_removes)
            })
            .await?;
        }
        if !dropped_kept.is_empty() {
            self.update_local(scope, move |local| {
                local
                    .kept_envelopes
                    .retain(|envelope| !dropped_kept.contains(&envelope.id));
            })
            .await?;
        }
        self.keep_against_deletion(scope, copies).await
    }

    // A newer removal that arrives while no live envelope stands drops kept copies from an earlier removal, and any
    // store copy that only repeats one of them.
    pub(in crate::service) async fn drop_stale_kept_on_removal(
        &self,
        scope: ScopeName,
        new_removals: &[String],
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = scope else {
            return Ok(());
        };
        if new_removals.is_empty() || self.readable().is_err() {
            return Ok(());
        }
        let kept = self.team_local(scope).await?.kept_envelopes;
        if kept.is_empty() {
            return Ok(());
        }
        let held = self.team_envelopes(scope).await?;
        let mut drop_ids = Vec::new();
        let mut remove_store = Vec::new();
        for copy in &kept {
            let Some((connection, _)) = connection_of(&copy.id) else {
                continue;
            };
            if !new_removals.iter().any(|id| library_ids_match(id, connection)) {
                continue;
            }
            drop_ids.push(copy.id.clone());
            if let Some(here) = held.iter().find(|held| held.id == copy.id)
                && self.is_same_secret(team, copy, here).await?
            {
                remove_store.push(copy.id.clone());
            }
        }
        if !remove_store.is_empty() {
            let team_wire = scope.wire();
            self.team_commit_check()?;
            self.store_write_holding(None, move |store| {
                store.remove_envelopes_blocking(&team_wire, &remove_store)
            })
            .await?;
        }
        if !drop_ids.is_empty() {
            self.update_local(scope, move |local| {
                local.kept_envelopes.retain(|envelope| !drop_ids.contains(&envelope.id));
            })
            .await?;
        }
        Ok(())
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
