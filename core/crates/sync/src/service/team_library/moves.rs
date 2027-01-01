// A move of saved queries and folders between My Queries and the teams (0157). One id, two scopes, so no server call
// does both: the target gets its copy, in one save with the row that says so, and the source goes once the target has
// it (`arrivals.rs`). A crash in between leaves both copies, and the row.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::Value;
use tablepro_keys::encoding::TeamId;
use tablepro_records::record_id::{library_ids_match, uuid_id};
use tablepro_storage::{TeamLibraryItem, TeamLibraryKind, TeamLibraryMove, TeamLibraryStore};
use uuid::Uuid;

use super::super::library_seal::pinned;
use super::super::{PassReport, ServiceSync, Session, begin};
use super::arrivals::{Judged, Verdict, status};
use super::ledger::Ledger;
use super::placed::{self, Elsewhere, Landing, Placed, personal_kind};
use super::plan::TeamView;
use super::secrets::EnvelopeWrites;
use super::{library_kind, with_writers};
use crate::api::adapter::{LocalChange, RecordAdapter};
use crate::api::control::PassReason;
use crate::api::error::{AdapterError, SyncError};
use crate::api::ids::ScopeName;
use crate::api::state::{Row, RowRange, Table};
use crate::api::team_library::{
    LibraryPlace, QueryMove, QueryMoveAnswer, QueryMoveKeep, QueryMoveState, QueryMoveStatus, QueryMoved, TeamItem,
    TeamItemRef, TeamLibraryError,
};
use crate::engine::Adapters;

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

pub(super) fn personal_adapter(
    adapters: &Adapters,
    kind: TeamLibraryKind,
) -> Result<Arc<dyn RecordAdapter>, SyncError> {
    personal_kind(kind)
        .and_then(|kind| {
            adapters
                .in_scope(ScopeName::Personal)
                .into_iter()
                .find(|adapter| adapter.kind() == kind)
        })
        .ok_or(SyncError::NotAllowed {
            what: "keep saved queries of its own",
        })
}

pub(super) async fn my_queries(adapters: &Adapters) -> Result<Vec<Placed>, SyncError> {
    let mut out = Vec::new();
    for kind in [TeamLibraryKind::Folder, TeamLibraryKind::Query] {
        let records = personal_adapter(adapters, kind)?
            .records(ScopeName::Personal)
            .await?
            .records;
        out.extend(records.iter().map(|record| Placed::of_personal(kind, record)));
    }
    Ok(out)
}

// What the request did so far. A plan made again after a store changed leaves what is settled alone.
#[derive(Default)]
struct Begun {
    // Each item by its id in the target.
    arriving: Vec<(TeamItemRef, String)>,
    back: Vec<TeamItemRef>,
    kept_both: Vec<TeamItemRef>,
    refused: Vec<(TeamItemRef, String)>,
}

impl Begun {
    fn knows(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.back
            .iter()
            .chain(&self.kept_both)
            .chain(self.arriving.iter().map(|(item, _)| item))
            .chain(self.refused.iter().map(|(item, _)| item))
            .any(|item| item.kind == kind && library_ids_match(&item.id, id))
    }

    fn changed_anything(&self) -> bool {
        !self.back.is_empty() || !self.kept_both.is_empty() || !self.arriving.is_empty()
    }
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
                self.ask_saved(ScopeName::Team(team), None).await?;
            }
        }
        let mut begun = Begun::default();
        let mut tries = 0;
        loop {
            tries += 1;
            match self
                .begin_move(&session, &request, first.as_ref().err(), &mut begun)
                .await
            {
                Err(error) if store_changed(&error) && tries < TRIES => {}
                done => break done?,
            }
        }
        drop(session);
        if !begun.changed_anything() {
            return Ok(QueryMoved {
                refused: begun.refused,
                ..QueryMoved::default()
            });
        }
        let second = self.run_pass(PassReason::Person).await;
        let session = self.session.lock().await;
        self.moved(&session, &request, begun, &second).await
    }

    async fn may_move(&self, session: &Session, team: TeamId, failed: Option<&SyncError>) -> Result<(), SyncError> {
        let scope = ScopeName::Team(team);
        self.writable_team(session, scope, failed).await?;
        // The source would wait out of sight until the plan is paid for again.
        if self.pull_only(scope, session.body.as_ref()).await? {
            return Err(TeamLibraryError::PullOnly.into());
        }
        if session.info(scope).is_some() {
            self.may_start_library(session, scope).await?;
        } else {
            // Nor may it wait out of sight for a team that has yet to turn encryption on.
            let pinned = pinned(begin(&self.state).await?.as_mut(), scope).await?;
            if !pinned && self.library_empty(scope).await? {
                return Err(failed.cloned().unwrap_or_else(|| TeamLibraryError::NotPulled.into()));
            }
        }
        if self.team_hidden(scope).await? {
            return Err(self.no_key_error(team).await?.into());
        }
        Ok(())
    }

    // Folders before queries: the folders' read is the older one, so a folder is never removed over a query put in it
    // after its contents were read.
    pub(super) async fn placed_in(&self, place: LibraryPlace) -> Result<Vec<Placed>, SyncError> {
        if let LibraryPlace::Team(team) = place {
            let items = self.team_items(ScopeName::Team(team)).await?;
            return Ok(items.iter().filter_map(Placed::of_team).collect());
        }
        my_queries(&self.adapters).await
    }

    pub(super) async fn placed_outside(&self, scope: ScopeName) -> Result<Elsewhere, SyncError> {
        let mine = match personal_adapter(&self.adapters, TeamLibraryKind::Query) {
            Ok(_) => my_queries(&self.adapters).await?,
            Err(_) => Vec::new(),
        };
        let here = scope.wire();
        let teams = self.store_read(TeamLibraryStore::teams_blocking).await?;
        let teams = teams
            .iter()
            .filter(|team| team.team_id != here)
            .flat_map(|team| team.items.iter().filter_map(Placed::of_team))
            .collect();
        Ok(Elsewhere { mine, teams })
    }

    pub(super) fn personal_adapter(&self, kind: TeamLibraryKind) -> Result<Arc<dyn RecordAdapter>, SyncError> {
        personal_adapter(&self.adapters, kind)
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

    // A team this device can't open may still have what it doesn't show. One the account left has nothing for it, though
    // the state file still says it was sealed.
    async fn why_missing(&self, session: &Session, from: LibraryPlace) -> Result<TeamLibraryError, SyncError> {
        let scope = scope_of(from);
        let is_listed = match &session.body {
            Some(body) => body.scopes.iter().any(|info| info.scope == scope),
            None => self.scope_row(scope).await?.is_some(),
        };
        match from {
            LibraryPlace::Team(team) if is_listed && self.team_hidden(scope).await? => self.no_key_error(team).await,
            _ => Ok(TeamLibraryError::ItemGone),
        }
    }

    async fn begin_move(
        &self,
        session: &Session,
        request: &QueryMove,
        failed: Option<&SyncError>,
        begun: &mut Begun,
    ) -> Result<(), SyncError> {
        let held = self.placed_in(request.from).await?;
        let rows = self.judge(session.body.as_ref(), None).await?;
        let missing = self.why_missing(session, request.from).await?;
        let items = taken(&held, &rows, request, &missing, begun);
        let together = placed::folders_of(&items);
        let asked = self.asked_in(scope_of(request.from)).await?;
        let mut fresh = Vec::new();
        let mut folders = Vec::new();
        for item in items {
            // With its source gone, a move has nothing left to end, and the copy in the target is the query.
            let row = rows
                .iter()
                .find(|row| row.row.names(item.kind, &item.id))
                .filter(|row| row.has_source || row.to != request.from);
            match row {
                Some(row) if row.is(request.to, request.from, &item.item()) => {
                    if row.source_changed() || item.content() != row.row.source {
                        begun.refused.push(refusal(item.item(), &TeamLibraryError::ItemDiffers));
                    } else if item.kind == TeamLibraryKind::Folder {
                        folders.push((item, row));
                    } else {
                        self.undo(row, &item, begun).await?;
                    }
                }
                // Its row landed and its copy never did, so it has not begun.
                Some(row) if row.is(request.from, request.to, &item.item()) && row.target.is_none() => fresh.push(item),
                Some(_) => begun.refused.push(refusal(item.item(), &TeamLibraryError::StillMoving)),
                None if asked.contains(&(item.kind, item.id.to_lowercase())) => {
                    begun.refused.push(refusal(item.item(), &TeamLibraryError::InConflict));
                }
                None => fresh.push(item),
            }
        }
        for (item, row) in folders.into_iter().rev() {
            self.undo_folder(row, &item, begun).await?;
        }
        if fresh.is_empty() {
            return Ok(());
        }
        match self.land(session, request, failed, &fresh, &together).await {
            Ok((arriving, refused)) => {
                begun
                    .refused
                    .extend(refused.into_iter().map(|(item, error)| refusal(item, &error)));
                begun.arriving.extend(arriving);
                Ok(())
            }
            // What was undone is told, so what could not move is told beside it.
            Err(error) if begun.changed_anything() && !store_changed(&error) => {
                let code = error.code();
                begun
                    .refused
                    .extend(fresh.iter().map(|item| (item.item(), code.to_owned())));
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    // The source is the one copy again, unless the target's is not the move's to take away.
    async fn undo(&self, row: &Judged, item: &Placed, begun: &mut Begun) -> Result<(), SyncError> {
        if self.undone(row).await? {
            begun.back.push(item.item());
        } else {
            begun.kept_both.push(item.item());
        }
        Ok(())
    }

    async fn undone(&self, row: &Judged) -> Result<bool, SyncError> {
        if row.row.undone && row.target.is_none() {
            return Ok(true);
        }
        let goes = row.can_take_back();
        if goes {
            self.take_back(row, Ledger::over(&row.row)).await?;
        } else {
            self.update_ledger(Ledger::over(&row.row)).await?;
        }
        Ok(goes || row.target.is_none())
    }

    // What the folder took and is still on its way, so nothing of it waits on after the folder is back. An item that
    // asks which copy to keep goes on asking.
    async fn undo_brought(&self, rows: &[Judged], folder: &Judged, begun: &mut Begun) -> Result<(), SyncError> {
        let mut inside: Vec<(&Judged, &Placed)> = rows
            .iter()
            .filter(|row| (row.from, row.to) == (folder.from, folder.to) && row.row.ended.is_none())
            .filter(|row| row.verdict != Verdict::Differs)
            .filter(|row| {
                let took = &folder.row.brought;
                took.iter().any(|item| row.row.names(item.kind, &item.id))
            })
            .filter_map(|row| Some((row, row.target.as_ref().or(row.source.as_ref())?)))
            .collect();
        // Queries first, then the inner folders from the deepest up, each empty by then.
        inside.sort_by_key(|(row, _)| match row.row.kind {
            TeamLibraryKind::Folder => (true, row.row.brought.len()),
            _ => (false, 0),
        });
        for (row, item) in inside {
            if row.row.kind == TeamLibraryKind::Folder {
                self.undo_folder(row, item, begun).await?;
            } else {
                self.undo(row, item, begun).await?;
            }
        }
        Ok(())
    }

    // A folder that still holds something goes back as a move of its own, which takes it once it is empty.
    async fn undo_folder(&self, row: &Judged, item: &Placed, begun: &mut Begun) -> Result<(), SyncError> {
        if !row.can_take_back() || self.holds_nothing(row.to, Some(item)).await? {
            return self.undo(row, item, begun).await;
        }
        let id = row
            .source
            .as_ref()
            .map_or_else(|| item.id.clone(), |source| source.id.clone());
        let back = TeamLibraryMove {
            kind: item.kind,
            id: id.clone(),
            from: row.row.to.clone(),
            to: row.row.from.clone(),
            source: item.content(),
            wrote: None,
            accepted: None,
            brought: row.row.brought.clone(),
            ended: None,
            undone: false,
        };
        self.update_ledger(Ledger {
            began: vec![back],
            ..Ledger::default()
        })
        .await?;
        begun.arriving.push((item.item(), id));
        Ok(())
    }

    async fn land(
        &self,
        session: &Session,
        request: &QueryMove,
        failed: Option<&SyncError>,
        moved: &[Placed],
        together: &HashSet<String>,
    ) -> Result<Landed, SyncError> {
        for place in [request.from, request.to] {
            if let LibraryPlace::Team(team) = place {
                self.may_move(session, team, failed).await?;
            }
        }
        match request.to {
            LibraryPlace::Team(team) => self.land_in_team(request, ScopeName::Team(team), moved, together).await,
            LibraryPlace::Personal => self.land_in_personal(request, moved, together).await,
        }
    }

    async fn land_in_team(
        &self,
        request: &QueryMove,
        scope: ScopeName,
        moved: &[Placed],
        together: &HashSet<String>,
    ) -> Result<Landed, SyncError> {
        let items = self.team_items(scope).await?;
        let bases = self.team_bases(scope).await?;
        let local = self.team_local(scope).await?;
        let asked = self.asked_in(scope).await?;
        let view = TeamView::new(&items, &bases, &local);
        let folder = match &request.folder {
            Some(folder) => Some(
                view.held(TeamLibraryKind::Folder, folder)
                    .map(|held| held.id.clone())
                    .ok_or(TeamLibraryError::ItemGone)?,
            ),
            None => None,
        };
        let landing = placed::into_team(&view, moved, together, &asked, folder.as_deref());
        if !landing.arriving.is_empty() {
            let ledger = Ledger {
                began: landing.rows(wire(request.from).as_deref(), wire(request.to).as_deref()),
                ..Ledger::default()
            };
            let read = self.policy_read().await?;
            self.write_planned(scope, &landing.writes, &EnvelopeWrites::default(), ledger, &read)
                .await?;
        }
        Ok(landed(landing))
    }

    // Two files, so the rows land first: a crash before the copies leaves rows with nothing to show, which end.
    async fn land_in_personal(
        &self,
        request: &QueryMove,
        moved: &[Placed],
        together: &HashSet<String>,
    ) -> Result<Landed, SyncError> {
        let held = self.placed_in(LibraryPlace::Personal).await?;
        let folder = match &request.folder {
            Some(folder) => Some(
                placed::find(&held, TeamLibraryKind::Folder, folder)
                    .and_then(Placed::uuid)
                    .ok_or(TeamLibraryError::ItemGone)?,
            ),
            None => None,
        };
        let landing = placed::into_personal(&held, moved, together, folder);
        if landing.arriving.is_empty() {
            return Ok(landed(landing));
        }
        let began = landing.rows(wire(request.from).as_deref(), None);
        self.team_commit_check()?;
        self.update_ledger(Ledger {
            began: began.clone(),
            ..Ledger::default()
        })
        .await?;
        if let Err(error) = self.put_missing(&landing.writes).await {
            if let Err(left) = self.unland(&began).await {
                tracing::warn!(code = left.code(), "a folder of a move that failed stays in My Queries");
            }
            self.update_ledger(Ledger {
                over: began,
                ..Ledger::default()
            })
            .await?;
            return Err(error);
        }
        // My Queries renames a second query of one name and drops a keyword in use, and what it made of a copy is what
        // the move wrote.
        let there = self.placed_in(LibraryPlace::Personal).await?;
        let changed = began
            .into_iter()
            .filter(|row| row.wrote.is_some())
            .filter_map(|row| {
                let now = TeamLibraryMove {
                    wrote: Some(placed::find(&there, row.kind, &row.id)?.whole()),
                    ..row.clone()
                };
                (now != row).then_some((row, now))
            })
            .collect();
        self.update_ledger(Ledger {
            changed,
            ..Ledger::default()
        })
        .await?;
        Ok(landed(landing))
    }

    // Each try reads the store again, which the write is compared with, and leaves out what an earlier one wrote.
    pub(super) async fn put_missing(&self, writes: &[(TeamLibraryKind, Uuid, Value)]) -> Result<(), SyncError> {
        let mut tries = 0;
        loop {
            tries += 1;
            let held = self.placed_in(LibraryPlace::Personal).await?;
            let missing = writes
                .iter()
                .filter(|(kind, id, _)| placed::find(&held, *kind, &uuid_id(*id)).is_none())
                .cloned()
                .collect();
            match self.put_personal(missing).await {
                Err(error) if store_changed(&error) && tries < TRIES => {}
                done => return done,
            }
        }
    }

    // What a failed write left of the move: its folders, with nothing in them.
    async fn unland(&self, began: &[TeamLibraryMove]) -> Result<(), SyncError> {
        let there = self.placed_in(LibraryPlace::Personal).await?;
        let wrote: Vec<&Placed> = there
            .iter()
            .filter(|item| {
                began
                    .iter()
                    .any(|row| row.names(item.kind, &item.id) && item.is_written_by(row))
            })
            .collect();
        self.remove_personal(&wrote).await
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
        session: &Session,
        request: &QueryMove,
        begun: Begun,
        pass: &Result<PassReport, SyncError>,
    ) -> Result<QueryMoved, SyncError> {
        let judged = self.judge(session.body.as_ref(), None).await?;
        let rows = self.move_rows().await?;
        let here = self.placed_in(request.from).await?;
        let there = self.placed_in(request.to).await?;
        let mut out = QueryMoved {
            moved: u32::try_from(begun.back.len()).unwrap_or(u32::MAX),
            refused: begun.refused,
            kept_both: begun.kept_both,
            ..QueryMoved::default()
        };
        let mut blocked = None;
        for (item, id) in begun.arriving {
            if let Some(judged) = judged.iter().find(|judged| judged.row.names(item.kind, &id)) {
                out.waiting += 1;
                if let Verdict::Blocked(code) = &judged.verdict {
                    blocked.get_or_insert_with(|| code.clone());
                }
                continue;
            }
            let arrived = placed::find(&there, item.kind, &id).is_some();
            let left = placed::find(&here, item.kind, &item.id).is_none();
            match (arrived, left) {
                (true, true) => out.moved += 1,
                (true, false) => out.kept_both.push(item),
                (false, _) => {
                    let code = rows
                        .iter()
                        .find(|row| row.names(item.kind, &id))
                        .and_then(|row| row.ended.clone())
                        .unwrap_or_else(|| TeamLibraryError::ItemGone.code().to_owned());
                    out.refused.push((item, code));
                }
            }
        }
        if out.waiting > 0 {
            out.problem = blocked.or_else(|| match pass {
                Err(error) => Some(error.code().to_owned()),
                Ok(report) => [request.to, request.from]
                    .into_iter()
                    .find_map(|place| report.team_problems.get(&scope_of(place)).cloned()),
            });
        }
        Ok(out)
    }

    // A move whose target has no copy says nothing: the next pass ends it, and the source shows meanwhile. One that was
    // taken back may wait for good to know whether the target has a copy, so it is listed.
    pub(super) async fn moves(&self) -> Result<Vec<QueryMoveStatus>, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let judged = self.judge(session.body.as_ref(), None).await?;
        let mut out: Vec<QueryMoveStatus> = judged
            .iter()
            .filter_map(|judged| {
                let is_stuck = judged.row.undone && matches!(judged.verdict, Verdict::Blocked(_));
                if judged.target.is_none() && !is_stuck {
                    return None;
                }
                let state = match &judged.verdict {
                    Verdict::Over => return None,
                    Verdict::Blocked(code) => QueryMoveState::Blocked { code: code.clone() },
                    Verdict::Differs => {
                        let (source, target) = (judged.source.as_ref()?, judged.target.as_ref()?);
                        QueryMoveState::Differs {
                            source: Box::new(source.copy()),
                            target: Box::new(target.copy()),
                            fields: source.differing(target),
                            source_changed: judged.source_changed(),
                            target_changed: !target.is_expected(&judged.row) && !target.is_written_by(&judged.row),
                            keeps_both: !judged.can_take_back(),
                            newer_fields: judged.to == LibraryPlace::Personal && !source.newer().is_empty(),
                        }
                    }
                    Verdict::Waits | Verdict::Done | Verdict::Refused { .. } | Verdict::Stays(_) | Verdict::Undo => {
                        QueryMoveState::Waiting
                    }
                };
                Some(judged.status(state))
            })
            .collect();
        for row in self.move_rows().await? {
            let Some(code) = row.ended.clone() else { continue };
            let (Some(from), Some(to)) = (place(row.from.as_deref()), place(row.to.as_deref())) else {
                continue;
            };
            let source = placed::find(&self.placed_in(from).await?, row.kind, &row.id).cloned();
            let target = placed::find(&self.placed_in(to).await?, row.kind, &row.id).cloned();
            if source.is_none() {
                continue;
            }
            let state = if code == TeamLibraryError::CameBack.code() {
                QueryMoveState::CameBack
            } else {
                QueryMoveState::Refused {
                    code,
                    kept_both: target.is_some(),
                }
            };
            out.push(status(&row, (from, to), [&source, &target], state));
        }
        self.signed_in()?;
        Ok(out)
    }

    pub(super) async fn answer_move(&self, answer: QueryMoveAnswer) -> Result<bool, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        self.finish_saves().await?;
        let rows = self.judge(session.body.as_ref(), None).await?;
        let judged = rows
            .iter()
            .find(|judged| judged.is(answer.from, answer.to, &answer.item))
            .ok_or(SyncError::Unknown { what: "move" })?;
        let source = judged.source.as_ref().ok_or(TeamLibraryError::ItemGone)?.content();
        let target = judged.target.as_ref().map(Placed::content);
        let is_seen = match &answer.seen {
            Some(seen) => seen.source == source && Some(&seen.target) == target.as_ref(),
            None => judged.verdict != Verdict::Differs,
        };
        if !is_seen {
            return Err(SyncError::Changed { what: "saved query" });
        }
        let mut both = false;
        match answer.keep {
            QueryMoveKeep::Source => {
                let folder = judged
                    .target
                    .clone()
                    .filter(|item| item.kind == TeamLibraryKind::Folder);
                if let Some(folder) = folder {
                    let mut begun = Begun::default();
                    self.undo_brought(&rows, judged, &mut begun).await?;
                    self.undo_folder(judged, &folder, &mut begun).await?;
                    both = !begun.kept_both.is_empty();
                } else {
                    both = !self.undone(judged).await?;
                }
            }
            QueryMoveKeep::Target if answer.seen.is_none() => {
                return Err(SyncError::NotAllowed {
                    what: "end a move that did not ask",
                });
            }
            // The next pass removes the source as the person saw it, and asks again about any later edit.
            QueryMoveKeep::Target => {
                let picked = TeamLibraryMove {
                    source,
                    accepted: target,
                    ..judged.row.clone()
                };
                self.update_ledger(Ledger {
                    changed: vec![(judged.row.clone(), picked)],
                    ..Ledger::default()
                })
                .await?;
            }
        }
        drop(session);
        self.journal.pass_soon(PassReason::Person);
        Ok(both)
    }

    pub(super) async fn dismiss_move(
        &self,
        item: &TeamItemRef,
        from: LibraryPlace,
        to: LibraryPlace,
    ) -> Result<(), SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let mut over = self.move_rows().await?;
        over.retain(|row| {
            row.ended.is_some() && row.names(item.kind, &item.id) && (&row.from, &row.to) == (&wire(from), &wire(to))
        });
        // One whose source is gone has nothing to ask, and one taken back was answered. Either may wait for good, and
        // whatever the target has stays there.
        let judged = self.judge(session.body.as_ref(), None).await?;
        over.extend(
            judged
                .into_iter()
                .filter(|judged| judged.is(from, to, item) && (!judged.has_source || judged.row.undone))
                .map(|judged| judged.row),
        );
        self.update_ledger(Ledger {
            over,
            ..Ledger::default()
        })
        .await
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
        let queries = self.personal_adapter(TeamLibraryKind::Query)?;
        let copied: Vec<(Placed, Uuid)> = placed::with_contents(&held, &items)
            .into_iter()
            .map(|item| item.without_connection(|connection| queries.connection_gone(connection)))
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
        // My Queries has what a lost team left, so no later copy doubles it (0167).
        if self.signed_in().is_ok() && session.body.is_some() && session.info(scope).is_none() {
            let taken: Vec<TeamItemRef> = copied.iter().map(|(item, _)| item.item()).collect();
            self.update_local(scope, move |local| {
                local.imports.retain(|edit| {
                    !taken
                        .iter()
                        .any(|item| item.kind == edit.kind && library_ids_match(&item.id, &edit.id))
                });
            })
            .await?;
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

// What lands, each by its id in the target, and what does not.
type Landed = (Vec<(TeamItemRef, String)>, Vec<(TeamItemRef, TeamLibraryError)>);

fn landed<W>(landing: Landing<W>) -> Landed {
    let arriving = landing
        .arriving
        .into_iter()
        .map(|arriving| (arriving.source.item(), arriving.id))
        .collect();
    (arriving, landing.refused)
}

fn refusal(item: TeamItemRef, error: &TeamLibraryError) -> (TeamItemRef, String) {
    (item, error.code().to_owned())
}

// The named items with what each folder holds. A folder on its way back brings only what its move took: what someone
// put in it since is theirs.
fn taken(
    held: &[Placed],
    rows: &[Judged],
    request: &QueryMove,
    missing: &TeamLibraryError,
    begun: &mut Begun,
) -> Vec<Placed> {
    let back = |item: &TeamItemRef| rows.iter().find(|row| row.is(request.to, request.from, item));
    let mut chosen: HashSet<(TeamLibraryKind, String)> = HashSet::new();
    for named in &request.items {
        if begun.knows(named.kind, &named.id) {
            continue;
        }
        if named.kind == TeamLibraryKind::Connection {
            begun.refused.push(refusal(named.clone(), &TeamLibraryError::ItemGone));
            continue;
        }
        if placed::find(held, named.kind, &named.id).is_none() {
            begun.refused.push(refusal(named.clone(), missing));
            continue;
        }
        let undone = back(named);
        for item in placed::with_contents(held, std::slice::from_ref(named)) {
            let taken = undone.is_none_or(|row| {
                item.is(named.kind, &named.id)
                    || row.row.brought.iter().any(|brought| brought.names(item.kind, &item.id))
                    || back(&item.item()).is_some()
            });
            if taken && !begun.knows(item.kind, &item.id) {
                chosen.insert((item.kind, item.id.to_lowercase()));
            }
        }
    }
    let mut items = placed::with_contents(held, &request.items);
    items.retain(|item| chosen.contains(&(item.kind, item.id.to_lowercase())));
    items
}
