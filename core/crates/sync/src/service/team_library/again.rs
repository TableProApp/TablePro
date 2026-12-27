// What a restore or a key restart leaves for the person (0152, Restarting a team key; Servers without it, and restores):
// items this device holds that the server lost or serves older and that nothing sends on its own, what a restart keeps
// and loses, and the rows no key opens after one.

use std::collections::HashSet;

use tablepro_keys::encoding::{TeamId, Version};

use super::super::library_seal::{ROTATION_DUE, has_copy, is_marker, is_sealed_body, is_team_data, writes_back};
use super::super::push::next_rv;
use super::super::sealed;
use super::super::{ServiceSync, Session, begin};
use super::plan::kind_of;
use super::send::{Opened, Outgoing, Rows, SEND_ITEMS, Sent, envelopes_of, row_key, sealed_version};
use super::unsent::name_of;
use super::{LIBRARY_KINDS, library_kind};
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::key_flows::RecordBody;
use crate::api::scopes::{LibraryState, Role, ScopeInfo, ScopesBody};
use crate::api::state::{HeldRow, Row, RowKey, RowRange, SealedFloorRow, Table};
use crate::api::team_encryption::{TeamNamedItem, TeamRestartPreview};
use crate::api::team_library::{TeamItemRef, TeamLibraryError, TeamPublish};
use crate::api::transport::{ChangeOutcome, PulledRecord, RejectedCode};

struct Lost {
    item: TeamNamedItem,
    write: Outgoing,
}

fn count(items: usize) -> u32 {
    u32::try_from(items).unwrap_or(u32::MAX)
}

fn served<'a>(rows: &'a Rows, key: &RecordKey) -> Option<&'a PulledRecord> {
    rows.get(&(key.kind.as_str().to_owned(), key.record_id.clone()))
}

fn live_sealed(scope: ScopeName, record: &PulledRecord) -> bool {
    record.deleted.is_none()
        && is_team_data(scope, &record.kind)
        && !is_marker(scope, &record.kind)
        && record.fields.as_ref().is_some_and(is_sealed_body)
}

impl ServiceSync {
    async fn item_floors(&self, scope: ScopeName) -> Result<Vec<SealedFloorRow>, SyncError> {
        let mut txn = begin(&self.state).await?;
        let mut floors = Vec::new();
        for kind in LIBRARY_KINDS {
            floors.extend(
                sealed::floors(txn.as_mut(), scope, &KindName::of(kind_of(kind)))
                    .await?
                    .into_values(),
            );
        }
        floors.sort_by(|a, b| (a.key.kind.as_str(), &a.key.record_id).cmp(&(b.key.kind.as_str(), &b.key.record_id)));
        Ok(floors)
    }

    fn encrypted_team(&self, session: &Session, scope: ScopeName) -> Result<(ScopesBody, ScopeInfo), SyncError> {
        let body = session.body.clone().ok_or(TeamLibraryError::UnknownTeam)?;
        let info = body
            .scopes
            .iter()
            .find(|info| info.scope == scope)
            .cloned()
            .ok_or(TeamLibraryError::UnknownTeam)?;
        Ok((body, info))
    }

    async fn lost(&self, session: &Session, team: TeamId) -> Result<Vec<Lost>, SyncError> {
        let scope = ScopeName::Team(team);
        let (body, info) = self.encrypted_team(session, scope)?;
        let state = info.library.as_ref().map(|library| library.state);
        if !matches!(info.role, Some(Role::Owner | Role::Admin))
            || !matches!(state, Some(LibraryState::Sealing | LibraryState::Sealed))
            || !self.team_pulled(scope).await?
        {
            return Ok(Vec::new());
        }
        let Ok(kv) = self.keys.team_writing_version(team).await else {
            return Ok(Vec::new());
        };
        let contested = self.contested_items(scope).await?;
        let floors = self.item_floors(scope).await?;
        if floors.is_empty() {
            return Ok(Vec::new());
        }
        let rows = self.served_rows(scope, &body.limits).await?;
        let mut out = Vec::new();
        for floor in floors {
            let Some(copy) = floor.copy.as_ref().filter(|copy| !copy.deleted) else {
                continue;
            };
            let Some(fields) = &copy.fields else { continue };
            if contested.contains(&floor.key) || writes_back(copy, kv, info.role) {
                continue;
            }
            let row = served(&rows, &floor.key);
            let lost = match row {
                None => true,
                Some(row) if row.deleted.is_some() => true,
                Some(row) if !row.fields.as_ref().is_some_and(is_sealed_body) => state == Some(LibraryState::Sealed),
                Some(row) => match self.open_rows(team, &[row]).await?.pop() {
                    Some(Opened::Record(opened)) => (opened.kv, opened.rv) < (copy.kv, copy.rv),
                    Some(Opened::Broken) => true,
                    Some(Opened::NoKey) | None => false,
                },
            };
            let (true, Some(rv), Some(kind)) = (
                lost,
                next_rv(Some(copy), kv),
                floor.key.kind.known().and_then(library_kind),
            ) else {
                continue;
            };
            out.push(Lost {
                item: TeamNamedItem {
                    item: TeamItemRef {
                        kind,
                        id: floor.key.record_id.clone(),
                    },
                    name: name_of(Some(fields)),
                },
                write: Outgoing {
                    key: floor.key.clone(),
                    tag: row.map(|row| row.tag.clone()),
                    rv,
                    body: RecordBody::Fields(fields.clone()),
                    convert: false,
                    envelopes: Vec::new(),
                },
            });
        }
        Ok(out)
    }

    async fn contested_items(&self, scope: ScopeName) -> Result<HashSet<RecordKey>, SyncError> {
        Ok(begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(row) => Some(row.key),
                _ => None,
            })
            .collect())
    }

    pub(super) async fn items_to_send_again(&self, team: TeamId) -> Result<Vec<TeamNamedItem>, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let lost = self.lost(&session, team).await?;
        self.signed_in()?;
        Ok(lost.into_iter().map(|lost| lost.item).collect())
    }

    // As the person's own edit, at the next revision.
    pub(super) async fn send_items_again(
        &self,
        team: TeamId,
        items: Vec<TeamItemRef>,
    ) -> Result<TeamPublish, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let (body, info) = self.encrypted_team(&session, ScopeName::Team(team))?;
        if !matches!(info.role, Some(Role::Owner | Role::Admin)) {
            return Err(TeamLibraryError::NotWritable.into());
        }
        let writes: Vec<Outgoing> = self
            .lost(&session, team)
            .await?
            .into_iter()
            .filter(|lost| items.contains(&lost.item.item))
            .map(|lost| lost.write)
            .collect();
        if writes.is_empty() {
            return Ok(TeamPublish::default());
        }
        drop(self.policy_read().await?);
        let kv = self.keys.team_writing_version(team).await?;
        let mut publish = TeamPublish {
            edits: count(writes.len()),
            unsent: count(writes.len()),
            ..TeamPublish::default()
        };
        for batch in writes.chunks(SEND_ITEMS) {
            let Sent::Answered(outcomes) = self.send_sealed(team, body.epoch, kv, &body.limits, batch).await? else {
                break;
            };
            for outcome in outcomes {
                match outcome {
                    ChangeOutcome::Applied { .. } => publish.unsent = publish.unsent.saturating_sub(1),
                    ChangeOutcome::Rejected {
                        code: RejectedCode::RotationDue,
                    } => publish.problem = Some(ROTATION_DUE.to_owned()),
                    ChangeOutcome::Rejected { code } => {
                        publish.problem = Some(SyncError::Rejected { code }.code().to_owned());
                    }
                    _ => {}
                }
            }
        }
        drop(session);
        let after = self.run_pass(PassReason::Person).await;
        if publish.unsent > 0 && publish.problem.is_none() {
            publish.problem = after.err().map(|error| error.code().to_owned());
        }
        Ok(publish)
    }

    // An `off` team keeps its items through a restart, since nobody needs a key to read them.
    pub(super) async fn restart_preview(&self, team: TeamId) -> Result<TeamRestartPreview, SyncError> {
        let scope = ScopeName::Team(team);
        self.signed_in()?;
        let session = self.session.lock().await;
        let (body, info) = self.owned_team(&session, scope)?;
        if !matches!(
            info.library.as_ref().map(|library| library.state),
            Some(LibraryState::Sealing | LibraryState::Sealed)
        ) {
            let bases = self.team_bases(scope).await?;
            return Ok(TeamRestartPreview {
                local_items: count(bases.iter().filter(|(_, base)| base.deleted.is_none()).count()),
                ..TeamRestartPreview::default()
            });
        }
        let floors = self.item_floors(scope).await?;
        let rows = self.served_rows(scope, &body.limits).await?;
        let mut preview = TeamRestartPreview::default();
        let mut here = HashSet::new();
        let mut txn = begin(&self.state).await?;
        for floor in &floors {
            let Some(copy) = floor.copy.as_ref().filter(|copy| has_copy(copy)) else {
                continue;
            };
            here.insert(floor.key.clone());
            if copy.deleted {
                continue;
            }
            preview.local_items = preview.local_items.saturating_add(1);
            let base = match txn.get(&RowKey::Base(floor.key.clone())).await? {
                Some(Row::Base(base)) => Some(base.tag),
                _ => None,
            };
            let moved =
                served(&rows, &floor.key).is_some_and(|row| row.deleted.is_none() && base.as_ref() != Some(&row.tag));
            if moved {
                preview.newer_on_server = preview.newer_on_server.saturating_add(1);
            }
        }
        preview.only_on_server = count(
            rows.values()
                .filter(|record| live_sealed(scope, record) && !here.contains(&row_key(scope, record)))
                .count(),
        );
        self.signed_in()?;
        Ok(preview)
    }

    // The rows under a key from before this account's restart that this device has no copy of.
    async fn unreadable(
        &self,
        scope: ScopeName,
        from: Version,
        rows: impl Iterator<Item = &PulledRecord>,
    ) -> Result<Vec<RecordKey>, SyncError> {
        let mut txn = begin(&self.state).await?;
        let mut out = Vec::new();
        for record in rows.filter(|record| live_sealed(scope, record)) {
            if sealed_version(record).is_none_or(|kv| kv >= from) {
                continue;
            }
            let key = row_key(scope, record);
            let copy = sealed::floor(txn.as_mut(), &key).await?.and_then(|floor| floor.copy);
            if !copy.as_ref().is_some_and(has_copy) {
                out.push(key);
            }
        }
        Ok(out)
    }

    pub(super) async fn unreadable_items(&self, team: TeamId, role: Option<Role>) -> Result<u32, SyncError> {
        let scope = ScopeName::Team(team);
        if role != Some(Role::Owner) {
            return Ok(0);
        }
        let Some(from) = self.keys.team_restarted_at(team).await? else {
            return Ok(0);
        };
        let held: Vec<HeldRow> = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Held, scope))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) => Some(row),
                _ => None,
            })
            .collect();
        Ok(count(
            self.unreadable(scope, from, held.iter().map(|row| &row.record))
                .await?
                .len(),
        ))
    }

    pub(super) async fn remove_unreadable(&self, team: TeamId) -> Result<u32, SyncError> {
        let scope = ScopeName::Team(team);
        self.signed_in()?;
        let session = self.session.lock().await;
        let (body, _) = self.owned_team(&session, scope)?;
        let Some(from) = self.keys.team_restarted_at(team).await? else {
            return Ok(0);
        };
        drop(self.policy_read().await?);
        let kv = self.keys.team_writing_version(team).await?;
        let rows = self.served_rows(scope, &body.limits).await?;
        let writes: Vec<Outgoing> = self
            .unreadable(scope, from, rows.values())
            .await?
            .into_iter()
            .map(|key| Outgoing {
                tag: served(&rows, &key).map(|row| row.tag.clone()),
                rv: Version::FIRST,
                body: RecordBody::Deleted,
                convert: false,
                envelopes: envelopes_of(&rows, &key),
                key,
            })
            .collect();
        let mut removed = 0_u32;
        for batch in writes.chunks(SEND_ITEMS) {
            let Sent::Answered(outcomes) = self.send_sealed(team, body.epoch, kv, &body.limits, batch).await? else {
                break;
            };
            let applied = outcomes
                .iter()
                .filter(|outcome| matches!(outcome, ChangeOutcome::Applied { .. }));
            removed = removed.saturating_add(count(applied.count()));
        }
        drop(session);
        if let Err(error) = self.run_pass(PassReason::Person).await {
            tracing::debug!(code = error.code(), "the pass after the removal waits");
        }
        Ok(removed)
    }
}
