// A move of saved queries and folders between My Queries and the teams (0157). One id, two scopes, so no server call
// does both: the target gets its copy, in one save with the row that says so, and the source goes once the target has
// it (`arrivals.rs`). A crash in between leaves both copies, and the row.

use std::collections::HashSet;
use std::sync::PoisonError;

use serde_json::Value;
use tablepro_keys::encoding::TeamId;
use tablepro_records::record_id::{library_ids_match, uuid_id};
use tablepro_storage::{TeamLibraryArrival, TeamLibraryItem, TeamLibraryKind, TeamLibraryStore};
use uuid::Uuid;

use super::super::library_seal::pinned;
use super::super::{PassReport, ServiceSync, Session, begin};
use super::arrivals::{Judged, Verdict};
use super::placed::{self, Landing, Placed, personal_kind};
use super::plan::{Planned, TeamView};
use super::publish::Arrivals;
use super::secrets::EnvelopeWrites;

use super::{library_kind, with_writers, writes};
use crate::api::adapter::LocalChange;
use crate::api::control::PassReason;
use crate::api::error::{AdapterError, SyncError};
use crate::api::ids::ScopeName;
use crate::api::state::{Row, RowRange, Table};
use crate::api::team_library::{
    LibraryPlace, QueryMove, QueryMoveAnswer, QueryMoveKeep, QueryMoveState, QueryMoveStatus, QueryMoved, TeamItem,
    TeamItemRef, TeamLibraryError,
};

// A store changed between its read and the write over it answers an error, and the write is planned again.
pub(super) const TRIES: usize = 3;

pub(super) fn wire(place: LibraryPlace) -> Option<String> {
    match place {
        LibraryPlace::Personal => None,
        LibraryPlace::Team(team) => Some(ScopeName::Team(team).wire()),
    }
}

pub(super) fn place(wire: Option<&str>) -> Option<LibraryPlace> {
    match wire.map(ScopeName::parse) {
        None => Some(LibraryPlace::Personal),
        Some(Ok(ScopeName::Team(team))) => Some(LibraryPlace::Team(team)),
        Some(_) => None,
    }
}

pub(super) fn scope_of(place: LibraryPlace) -> ScopeName {
    match place {
        LibraryPlace::Personal => ScopeName::Personal,
        LibraryPlace::Team(team) => ScopeName::Team(team),
    }
}

pub(super) fn store_changed(error: &SyncError) -> bool {
    matches!(error, SyncError::Adapter(AdapterError::Store { .. }))
}

// What one plan of the request did.
#[derive(Default)]
struct Begun {
    // Each item by its id in the target.
    arriving: Vec<(TeamItemRef, String)>,
    taken_back: u32,
    refused: Vec<(TeamItemRef, String)>,
}

impl ServiceSync {
    pub(super) async fn move_items(&self, request: QueryMove) -> Result<QueryMoved, SyncError> {
        self.signed_in()?;
        if request.from == request.to {
            return Err(SyncError::NotAllowed {
                what: "move a query to where it is",
            });
        }
        let first = self.run_pass(PassReason::Person).await;
        self.signed_in()?;
        let session = self.session.lock().await;
        for place in [request.from, request.to] {
            if let LibraryPlace::Team(team) = place {
                self.may_move(&session, team, first.as_ref().err()).await?;
                self.ask_saved(ScopeName::Team(team), None).await?;
            }
        }
        let mut tries = 0;
        let begun = loop {
            tries += 1;
            match self.begin_move(&session, &request).await {
                Err(error) if store_changed(&error) && tries < TRIES => {}
                done => break done?,
            }
        };
        drop(session);
        if begun.arriving.is_empty() && begun.taken_back == 0 {
            return Ok(QueryMoved {
                refused: begun.refused,
                ..QueryMoved::default()
            });
        }
        let second = self.run_pass(PassReason::Person).await;
        let _session = self.session.lock().await;
        self.moved(&request, begun, &second).await
    }

    // As `writable_team`, but a move also starts offline: after a launch with no answer yet, the last pull says what
    // this account may write.
    async fn may_move(&self, session: &Session, team: TeamId, failed: Option<&SyncError>) -> Result<(), SyncError> {
        let scope = ScopeName::Team(team);
        if session.body.is_some() {
            let info = self.writable_team(session, scope, failed).await?;
            // The source would wait out of sight until the plan is paid for again.
            if !info.writable {
                return Err(TeamLibraryError::PullOnly.into());
            }
            self.may_start_library(session, &info).await?;
        } else {
            let unread = || failed.cloned().unwrap_or_else(|| TeamLibraryError::NotPulled.into());
            let Some(row) = self.scope_row(scope).await? else {
                return Err(unread());
            };
            if !writes(row.role) {
                return Err(TeamLibraryError::NotWritable.into());
            }
            let pinned = pinned(begin(&self.state).await?.as_mut(), scope).await?;
            if !self.team_pulled(scope).await? || (!pinned && self.library_empty(scope).await?) {
                return Err(unread());
            }
        }
        if self.team_hidden(scope).await? {
            let missing = if self.team_has_no_key(team).await? {
                TeamLibraryError::NoTeamKey
            } else {
                TeamLibraryError::NotConfirmed
            };
            return Err(missing.into());
        }
        Ok(())
    }

    pub(super) async fn arrivals(&self) -> Result<Vec<(ScopeName, TeamLibraryArrival)>, SyncError> {
        let locals = self.store_read(TeamLibraryStore::locals_blocking).await?;
        Ok(locals
            .into_iter()
            .filter_map(|local| Some((ScopeName::parse(&local.team_id).ok()?, local.arrivals)))
            .flat_map(|(holder, rows)| rows.into_iter().map(move |row| (holder, row)))
            .collect())
    }

    // Folders before queries: the folders' read is the older one, so a folder is never removed over a query put in it
    // after its contents were read.
    pub(super) async fn placed_in(&self, place: LibraryPlace) -> Result<Vec<Placed>, SyncError> {
        if let LibraryPlace::Team(team) = place {
            let items = self.team_items(ScopeName::Team(team)).await?;
            return Ok(items.iter().filter_map(Placed::of_team).collect());
        }
        let mut out = Vec::new();
        for kind in [TeamLibraryKind::Folder, TeamLibraryKind::Query] {
            let adapter = self.personal_adapter(kind)?;
            let records = adapter.records(ScopeName::Personal).await?.records;
            out.extend(records.iter().map(|record| Placed::of_personal(kind, record)));
        }
        Ok(out)
    }

    fn personal_adapter(
        &self,
        kind: TeamLibraryKind,
    ) -> Result<std::sync::Arc<dyn crate::api::adapter::RecordAdapter>, SyncError> {
        personal_kind(kind)
            .and_then(|kind| {
                self.adapters
                    .in_scope(ScopeName::Personal)
                    .into_iter()
                    .find(|adapter| adapter.kind() == kind)
            })
            .ok_or(SyncError::NotAllowed {
                what: "keep saved queries of its own",
            })
    }

    pub(super) async fn write_personal(
        &self,
        kind: TeamLibraryKind,
        changes: Vec<LocalChange>,
    ) -> Result<(), SyncError> {
        if changes.is_empty() {
            return Ok(());
        }
        self.check_stop()?;
        self.personal_adapter(kind)?.apply(ScopeName::Personal, changes).await?;
        Ok(())
    }

    // The items of a place that wait for Keep Mine or Keep Theirs.
    pub(super) async fn asked_in(&self, scope: ScopeName) -> Result<HashSet<(TeamLibraryKind, String)>, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Scope(Table::Conflicts, scope))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Conflict(row) => {
                    let kind = row.key.kind.known()?;
                    let kind = library_kind(kind).or_else(|| {
                        [TeamLibraryKind::Folder, TeamLibraryKind::Query]
                            .into_iter()
                            .find(|library| personal_kind(*library) == Some(kind))
                    })?;
                    Some((kind, row.key.record_id.to_lowercase()))
                }
                _ => None,
            })
            .collect())
    }

    async fn begin_move(&self, session: &Session, request: &QueryMove) -> Result<Begun, SyncError> {
        let held = self.placed_in(request.from).await?;
        let mut begun = Begun::default();
        for named in &request.items {
            if named.kind == TeamLibraryKind::Connection || placed::find(&held, named.kind, &named.id).is_none() {
                begun.refused.push(refusal(named.clone(), &TeamLibraryError::ItemGone));
            }
        }
        let asked = self.asked_in(scope_of(request.from)).await?;
        let rows = self.judge(session.body.as_ref(), None).await?;
        let mut moved = Vec::new();
        for item in placed::with_contents(&held, &request.items) {
            if let Some(row) = rows.iter().find(|row| row.row.names(item.kind, &item.id)) {
                match self.undo_waiting(request, row, &item).await? {
                    Some(error) => begun.refused.push(refusal(item.item(), &error)),
                    None => begun.taken_back += 1,
                }
            } else if asked.contains(&(item.kind, item.id.to_lowercase())) {
                begun.refused.push(refusal(item.item(), &TeamLibraryError::InConflict));
            } else {
                moved.push(item);
            }
        }
        self.forget_refused_moves(&moved);
        if moved.is_empty() {
            return Ok(begun);
        }
        let (arriving, refused) = match request.to {
            LibraryPlace::Team(team) => self.land_in_team(request, ScopeName::Team(team), &moved).await?,
            LibraryPlace::Personal => self.land_in_personal(request, &moved).await?,
        };
        begun
            .refused
            .extend(refused.into_iter().map(|(item, error)| refusal(item, &error)));
        begun
            .arriving
            .extend(arriving.into_iter().map(|(item, id)| (item.item(), id)));
        Ok(begun)
    }

    // A move back before the first one ended takes the target's copy away again, unless someone edited it there.
    async fn undo_waiting(
        &self,
        request: &QueryMove,
        row: &Judged,
        item: &Placed,
    ) -> Result<Option<TeamLibraryError>, SyncError> {
        if (row.from, row.to) != (request.to, request.from) || row.source.is_none() {
            return Ok(Some(TeamLibraryError::StillMoving));
        }
        if item.digest() != row.row.digest {
            return Ok(Some(TeamLibraryError::ItemDiffers));
        }
        self.take_back(row).await?;
        Ok(None)
    }

    // The target's copy goes with the row, and the source is the one copy again.
    pub(super) async fn take_back(&self, judged: &Judged) -> Result<(), SyncError> {
        let ended = Arrivals {
            ended: vec![judged.row.clone()],
            ..Arrivals::default()
        };
        if judged.to == LibraryPlace::Personal {
            if let Some(target) = &judged.target {
                let gone = LocalChange::Delete {
                    record_id: target.id.clone(),
                };
                self.write_personal(target.kind, vec![gone]).await?;
            }
            return self.drop_arrivals(judged.holder, ended.ended).await;
        }
        let gone: Vec<Planned> = judged
            .target
            .iter()
            .map(|target| Planned::Delete {
                kind: target.kind,
                id: target.id.clone(),
            })
            .collect();
        let read = self.policy_read().await?;
        self.write_planned(scope_of(judged.to), &gone, &EnvelopeWrites::default(), ended, &read)
            .await
    }

    pub(super) async fn drop_arrivals(
        &self,
        holder: ScopeName,
        ended: Vec<TeamLibraryArrival>,
    ) -> Result<(), SyncError> {
        if ended.is_empty() {
            return Ok(());
        }
        let ended = Arrivals {
            ended,
            ..Arrivals::default()
        };
        self.update_local(holder, move |local| ended.write(local)).await
    }

    async fn land_in_team(&self, request: &QueryMove, scope: ScopeName, moved: &[Placed]) -> Result<Landed, SyncError> {
        let items = self.team_items(scope).await?;
        let bases = self.team_bases(scope).await?;
        let local = self.team_local(scope).await?;
        let mut view = TeamView::new(&items, &bases, &local);
        view.asked = self.asked_about(scope).await?;
        let folder = match &request.folder {
            Some(folder) => Some(
                view.held(TeamLibraryKind::Folder, folder)
                    .map(|held| held.id.clone())
                    .ok_or(TeamLibraryError::ItemGone)?,
            ),
            None => None,
        };
        let landing = placed::into_team(&view, moved, folder.as_deref());
        if !landing.arriving.is_empty() {
            let arrivals = Arrivals {
                began: rows(request, &landing),
                ..Arrivals::default()
            };
            let read = self.policy_read().await?;
            self.write_planned(scope, &landing.writes, &EnvelopeWrites::default(), arrivals, &read)
                .await?;
        }
        Ok((landing.arriving, landing.refused))
    }

    // Two files, so the row lands first: with no copy to go with it, it ends and the team's copy stays.
    async fn land_in_personal(&self, request: &QueryMove, moved: &[Placed]) -> Result<Landed, SyncError> {
        let held = self.placed_in(LibraryPlace::Personal).await?;
        let folder = match &request.folder {
            Some(folder) => Some(
                placed::find(&held, TeamLibraryKind::Folder, folder)
                    .and_then(Placed::uuid)
                    .ok_or(TeamLibraryError::ItemGone)?,
            ),
            None => None,
        };
        let landing = placed::into_personal(&held, moved, folder);
        if landing.arriving.is_empty() {
            return Ok((landing.arriving, landing.refused));
        }
        let arrivals = Arrivals {
            began: rows(request, &landing),
            ..Arrivals::default()
        };
        self.team_commit_check()?;
        self.update_local(scope_of(request.from), move |local| arrivals.write(local))
            .await?;
        self.put_personal(landing.writes).await?;
        Ok((landing.arriving, landing.refused))
    }

    async fn put_personal(&self, writes: Vec<(TeamLibraryKind, Uuid, Value)>) -> Result<(), SyncError> {
        for kind in [TeamLibraryKind::Folder, TeamLibraryKind::Query] {
            let puts = writes
                .iter()
                .filter(|(held, _, _)| *held == kind)
                .map(|(_, id, fields)| LocalChange::Put {
                    record_id: uuid_id(*id),
                    fields: fields.clone(),
                })
                .collect();
            self.write_personal(kind, puts).await?;
        }
        Ok(())
    }

    async fn moved(
        &self,
        request: &QueryMove,
        begun: Begun,
        pass: &Result<PassReport, SyncError>,
    ) -> Result<QueryMoved, SyncError> {
        let rows = self.arrivals().await?;
        let there = self.placed_in(request.to).await?;
        let mut out = QueryMoved {
            moved: begun.taken_back,
            refused: begun.refused,
            ..QueryMoved::default()
        };
        for (item, id) in begun.arriving {
            if rows.iter().any(|(_, row)| row.names(item.kind, &id)) {
                out.waiting += 1;
            } else if placed::find(&there, item.kind, &id).is_some() {
                out.moved += 1;
            } else {
                let code = self
                    .refused_moves()
                    .iter()
                    .find(|refused| refused.item.kind == item.kind && library_ids_match(&refused.item.id, &id))
                    .and_then(|refused| match &refused.state {
                        QueryMoveState::Refused { code } => Some(code.clone()),
                        _ => None,
                    });
                let code = code.unwrap_or_else(|| TeamLibraryError::ItemGone.code().to_owned());
                out.refused.push((item, code));
            }
        }
        if out.waiting > 0 {
            out.problem = match pass {
                Err(error) => Some(error.code().to_owned()),
                Ok(report) => [request.to, request.from]
                    .into_iter()
                    .find_map(|place| report.team_problems.get(&scope_of(place)).cloned()),
            };
        }
        Ok(out)
    }

    pub(super) fn refused_moves(&self) -> Vec<QueryMoveStatus> {
        self.team_library
            .refused_moves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn keep_refused_moves(&self, refused: Vec<QueryMoveStatus>) {
        self.team_library
            .refused_moves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(refused);
    }

    fn forget_refused_moves(&self, moved: &[Placed]) {
        self.team_library
            .refused_moves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|refused| placed::find(moved, refused.item.kind, &refused.item.id).is_none());
    }

    // A row whose target has no copy says nothing: the next pass ends it, and the source shows meanwhile.
    pub(super) async fn moves(&self) -> Result<Vec<QueryMoveStatus>, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let judged = self.judge(session.body.as_ref(), None).await?;
        self.signed_in()?;
        let mut out: Vec<QueryMoveStatus> = judged
            .into_iter()
            .filter(|judged| judged.target.is_some())
            .filter_map(|judged| {
                let state = match &judged.verdict {
                    Verdict::Ended => return None,
                    Verdict::Asks => QueryMoveState::SourceChanged {
                        source: judged.source.as_ref()?.digest(),
                    },
                    Verdict::Waits | Verdict::Done | Verdict::Refused(_) => QueryMoveState::Waiting,
                };
                Some(judged.status(state))
            })
            .collect();
        out.extend(self.refused_moves());
        Ok(out)
    }

    pub(super) async fn answer_move(&self, answer: QueryMoveAnswer) -> Result<(), SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let judged = self.judge(session.body.as_ref(), None).await?;
        let judged = judged
            .into_iter()
            .find(|judged| {
                (judged.from, judged.to) == (answer.from, answer.to)
                    && judged.row.names(answer.item.kind, &answer.item.id)
            })
            .ok_or(SyncError::Unknown { what: "move" })?;
        let source = judged.source.as_ref().ok_or(TeamLibraryError::ItemGone)?;
        match answer.keep {
            QueryMoveKeep::Source => {
                if let LibraryPlace::Team(team) = judged.to {
                    self.may_move(&session, team, None).await?;
                }
                self.take_back(&judged).await?;
            }
            QueryMoveKeep::Target { source: seen } => {
                if source.digest() != seen {
                    return Err(SyncError::Changed { what: "saved query" });
                }
                // The next pass removes the source as the person saw it, and asks again about any later edit.
                let row = judged.row.clone();
                self.update_local(judged.holder, move |local| {
                    if let Some(held) = local.arrivals.iter_mut().find(|held| **held == row) {
                        held.digest = seen;
                    }
                })
                .await?;
            }
        }
        drop(session);
        self.journal.pass_soon(PassReason::Person);
        Ok(())
    }

    // The sign-in may have ended, as when an app asks what to keep before it signs out.
    pub(super) async fn copy_items(
        &self,
        team: TeamId,
        items: Vec<TeamItemRef>,
    ) -> Result<Vec<TeamItemRef>, SyncError> {
        self.readable()?;
        let session = self.session.lock().await;
        let scope = ScopeName::Team(team);
        let reached = self.signed_in().is_ok()
            && session
                .body
                .as_ref()
                .is_none_or(|body| body.scopes.iter().any(|info| info.scope == scope))
            && !self.team_hidden(scope).await?;
        let mut held = if reached {
            self.team_items(scope).await?
        } else {
            Vec::new()
        };
        let edits = self
            .team_diff(scope)
            .await?
            .into_iter()
            .filter(|unsent| !unsent.deletion)
            .filter_map(|unsent| Some((unsent.kind, unsent.key.record_id, unsent.fields?)));
        let imports = self
            .team_local(scope)
            .await?
            .imports
            .into_iter()
            .filter_map(|imported| Some((imported.kind, imported.id, imported.fields?)));
        for (kind, id, fields) in imports.chain(edits) {
            held.retain(|item| !(item.kind == kind && library_ids_match(&item.id, &id)));
            held.push(TeamLibraryItem { kind, id, fields });
        }
        let held: Vec<Placed> = held.iter().filter_map(Placed::of_team).collect();
        let copied: Vec<(Placed, Uuid)> = placed::with_contents(&held, &items)
            .into_iter()
            .map(|item| (item, Uuid::new_v4()))
            .collect();
        let writes: Vec<(TeamLibraryKind, Uuid, Value)> = copied
            .iter()
            .map(|(item, id)| {
                let parent = item.parent.as_deref().and_then(|parent| {
                    copied
                        .iter()
                        .find(|(held, _)| held.is(TeamLibraryKind::Folder, parent))
                        .map(|(_, id)| *id)
                });
                (item.kind, *id, item.personal_fields(parent))
            })
            .collect();
        let mut tries = 0;
        loop {
            tries += 1;
            self.placed_in(LibraryPlace::Personal).await?;
            match self.put_personal(writes.clone()).await {
                Err(error) if store_changed(&error) && tries < TRIES => {}
                done => break done?,
            }
        }
        Ok(copied
            .into_iter()
            .map(|(item, id)| TeamItemRef {
                kind: item.kind,
                id: uuid_id(id),
            })
            .collect())
    }

    pub(super) async fn item(&self, team: TeamId, item: &TeamItemRef) -> Result<Option<TeamItem>, SyncError> {
        self.signed_in()?;
        let scope = ScopeName::Team(team);
        if self.team_hidden(scope).await? {
            return Ok(None);
        }
        let items = self.team_items(scope).await?;
        let bases = self.team_bases(scope).await?;
        let writers = self.team_local(scope).await?.writers;
        self.signed_in()?;
        Ok(with_writers(items, &bases, &writers)
            .into_iter()
            .find(|held| held.item.kind == item.kind && library_ids_match(&held.item.id, &item.id)))
    }
}

type Landed = (Vec<(Placed, String)>, Vec<(TeamItemRef, TeamLibraryError)>);

fn refusal(item: TeamItemRef, error: &TeamLibraryError) -> (TeamItemRef, String) {
    (item, error.code().to_owned())
}

fn rows<W>(request: &QueryMove, landing: &Landing<W>) -> Vec<TeamLibraryArrival> {
    landing
        .arriving
        .iter()
        .map(|(item, id)| TeamLibraryArrival {
            kind: item.kind,
            id: id.clone(),
            from: wire(request.from),
            to: wire(request.to),
            digest: item.digest(),
        })
        .collect()
}
