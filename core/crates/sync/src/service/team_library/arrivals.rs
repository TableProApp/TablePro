// How each move begun here ends (0157), after every pass: the source goes once the target has the item and the source
// still reads as it did, a target that refused gives its copy back, and a source that changed keeps both copies until the
// person picks one. A row is dropped last, so a crash runs its end again.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{TeamLibraryArrival, TeamLibraryKind, TeamLibrarySave};

use super::super::scopes::kind_off;
use super::super::{ServiceMode, ServiceSync, Session, begin};
use super::moves::{TRIES, place, scope_of, store_changed};
use super::placed::{self, Placed, inside, personal_kind};
use super::plan::{Planned, kind_of};
use super::publish::Arrivals;
use super::secrets::EnvelopeWrites;
use super::unsent::Unsent;
use super::{UnsentState, writes};
use crate::api::adapter::LocalChange;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::scopes::ScopesBody;
use crate::api::state::{BaseRow, RowKey, Standing};
use crate::api::team_library::{LibraryPlace, QueryMoveState, QueryMoveStatus, TeamItemRef, TeamLibraryError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Verdict {
    Waits,
    // The target has it, and the source is as it was: the source goes.
    Done,
    Asks,
    // Nothing is left to do but drop the row.
    Ended,
    Refused(String),
}

pub(super) struct Judged {
    pub(super) row: TeamLibraryArrival,
    // The team whose file keeps the row.
    pub(super) holder: ScopeName,
    pub(super) from: LibraryPlace,
    pub(super) to: LibraryPlace,
    pub(super) source: Option<Placed>,
    pub(super) target: Option<Placed>,
    // The server has the target's copy, so taking it away is a deletion there.
    based: bool,
    pub(super) verdict: Verdict,
}

impl Judged {
    pub(super) fn status(&self, state: QueryMoveState) -> QueryMoveStatus {
        QueryMoveStatus {
            item: TeamItemRef {
                kind: self.row.kind,
                id: self.row.id.clone(),
            },
            name: self
                .target
                .as_ref()
                .or(self.source.as_ref())
                .map(|item| item.name.clone()),
            from: self.from,
            to: self.to,
            state,
        }
    }
}

// What a place says of the items on their way to or from it.
struct Reading {
    reach: Reach,
    items: Vec<Placed>,
    asked: HashSet<(TeamLibraryKind, String)>,
    unsent: Vec<Unsent>,
    refused: HashMap<(TeamLibraryKind, String), String>,
    held: HashSet<(TeamLibraryKind, String)>,
    based: HashSet<(TeamLibraryKind, String)>,
    // The kinds of My Queries that TablePro Sync carries from here.
    synced: Vec<TeamLibraryKind>,
    // The items of My Queries its server has as they are here.
    agreed: HashSet<(TeamLibraryKind, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Writes,
    Reads,
    // No pull of it ended this time.
    Unread,
    Lost,
}

fn named(kind: TeamLibraryKind, id: &str) -> (TeamLibraryKind, String) {
    (kind, id.to_lowercase())
}

impl Reading {
    // The target's side: Done stands for "it has the item", before the source is read.
    fn target(&self, place: LibraryPlace, row: &TeamLibraryArrival) -> Verdict {
        let key = named(row.kind, &row.id);
        let item = placed::find(&self.items, row.kind, &row.id);
        match place {
            LibraryPlace::Personal => self.personal_target(&key, item),
            LibraryPlace::Team(_) => self.team_target(&key, item, row),
        }
    }

    // With iCloud, sync off, or an item that stays on this device, the store's own copy is all there will be.
    fn personal_target(&self, key: &(TeamLibraryKind, String), item: Option<&Placed>) -> Verdict {
        let Some(item) = item else {
            return Verdict::Ended;
        };
        if !self.synced.contains(&item.kind) || item.standing != Standing::Syncs {
            return Verdict::Done;
        }
        if let Some(code) = self.refused.get(key) {
            return Verdict::Refused(code.clone());
        }
        if self.agreed.contains(key) && !self.held.contains(key) {
            Verdict::Done
        } else {
            Verdict::Waits
        }
    }

    fn team_target(&self, key: &(TeamLibraryKind, String), item: Option<&Placed>, row: &TeamLibraryArrival) -> Verdict {
        match self.reach {
            Reach::Lost => return Verdict::Refused(TeamLibraryError::UnknownTeam.code().to_owned()),
            Reach::Unread => return Verdict::Waits,
            Reach::Writes | Reach::Reads => {}
        }
        let unsent = self
            .unsent
            .iter()
            .find(|unsent| unsent.kind == row.kind && library_ids_match(&unsent.key.record_id, &row.id));
        match unsent {
            Some(unsent) if unsent.state == UnsentState::Conflict => Verdict::Waits,
            Some(unsent) if unsent.deletion => Verdict::Ended,
            Some(Unsent {
                state: UnsentState::Refused { code },
                ..
            }) => Verdict::Refused(code.clone()),
            Some(_) if self.reach == Reach::Reads => Verdict::Refused(TeamLibraryError::NotWritable.code().to_owned()),
            Some(_) => Verdict::Waits,
            None if self.held.contains(key) => Verdict::Waits,
            None => match (self.based.contains(key), item) {
                (true, Some(_)) => Verdict::Done,
                (false, None) => Verdict::Ended,
                _ => Verdict::Waits,
            },
        }
    }

    // What the source makes of an item its target has.
    fn source(&self, row: &TeamLibraryArrival, item: Option<&Placed>) -> Verdict {
        match (self.reach, item) {
            // Nothing here can take the source away, or it is gone already.
            (Reach::Lost | Reach::Reads, _) | (Reach::Writes, None) => Verdict::Ended,
            (Reach::Unread, _) => Verdict::Waits,
            (Reach::Writes, Some(_)) if self.asked.contains(&named(row.kind, &row.id)) => Verdict::Waits,
            (Reach::Writes, Some(item)) if item.digest() == row.digest => Verdict::Done,
            (Reach::Writes, Some(_)) => Verdict::Asks,
        }
    }
}

// A folder goes once nothing is left in it. One that holds something still on its way waits for that, and one that
// holds anything else stays, and its move is over.
fn settle_folders(judged: &mut [Judged], contents: &HashMap<LibraryPlace, Vec<Placed>>) {
    loop {
        let mut changed = None;
        for (index, folder) in judged.iter().enumerate() {
            if folder.row.kind != TeamLibraryKind::Folder || folder.verdict != Verdict::Done {
                continue;
            }
            let held = contents.get(&folder.from).map(Vec::as_slice).unwrap_or_default();
            let mut waits = false;
            let mut stays = false;
            for item in inside(held, &folder.row.id) {
                let verdict = judged
                    .iter()
                    .find(|other| other.from == folder.from && other.row.names(item.kind, &item.id))
                    .map(|other| &other.verdict);
                match verdict {
                    Some(Verdict::Done) => {}
                    Some(Verdict::Waits | Verdict::Asks) => waits = true,
                    Some(Verdict::Ended | Verdict::Refused(_)) | None => stays = true,
                }
            }
            if waits || stays {
                changed = Some((index, if waits { Verdict::Waits } else { Verdict::Ended }));
                break;
            }
        }
        let Some((index, verdict)) = changed else { return };
        judged[index].verdict = verdict;
    }
}

impl ServiceSync {
    // Never fails for one move: what could not be ended now is ended after a later pass.
    pub(super) async fn settle_arrivals(&self, session: &Session, pulled: &[ScopeName]) -> Result<(), SyncError> {
        let mut tries = 0;
        loop {
            tries += 1;
            if self.arrivals().await?.is_empty() {
                return Ok(());
            }
            self.team_commit_check()?;
            let judged = self.judge(session.body.as_ref(), Some(pulled)).await?;
            match self.end_judged(&judged).await {
                Err(error) if store_changed(&error) && tries < TRIES => {}
                done => return done,
            }
        }
    }

    // `pulled` names the teams whose pull ended in this pass; None reads what the last pulls left.
    pub(super) async fn judge(
        &self,
        body: Option<&ScopesBody>,
        pulled: Option<&[ScopeName]>,
    ) -> Result<Vec<Judged>, SyncError> {
        let mut readings: HashMap<LibraryPlace, Reading> = HashMap::new();
        let mut judged = Vec::new();
        for (holder, row) in self.arrivals().await? {
            let (Some(from), Some(to)) = (place(row.from.as_deref()), place(row.to.as_deref())) else {
                continue;
            };
            for place in [from, to] {
                if let Entry::Vacant(slot) = readings.entry(place) {
                    slot.insert(self.reading(place, body, pulled).await?);
                }
            }
            let (Some(source), Some(target)) = (readings.get(&from), readings.get(&to)) else {
                continue;
            };
            let item = placed::find(&source.items, row.kind, &row.id).cloned();
            let verdict = match target.target(to, &row) {
                Verdict::Done => source.source(&row, item.as_ref()),
                other => other,
            };
            judged.push(Judged {
                holder,
                from,
                to,
                source: item,
                target: placed::find(&target.items, row.kind, &row.id).cloned(),
                based: target.based.contains(&named(row.kind, &row.id)),
                verdict,
                row,
            });
        }
        let contents = readings
            .into_iter()
            .map(|(place, reading)| (place, reading.items))
            .collect();
        settle_folders(&mut judged, &contents);
        Ok(judged)
    }

    async fn reading(
        &self,
        place: LibraryPlace,
        body: Option<&ScopesBody>,
        pulled: Option<&[ScopeName]>,
    ) -> Result<Reading, SyncError> {
        let scope = scope_of(place);
        let is_team = place != LibraryPlace::Personal;
        let reach = if is_team {
            self.reach(scope, body, pulled).await?
        } else {
            Reach::Writes
        };
        let kinds = [TeamLibraryKind::Folder, TeamLibraryKind::Query];
        let record_kind = |kind| {
            if is_team {
                Some(kind_of(kind))
            } else {
                personal_kind(kind)
            }
        };
        let mut reading = Reading {
            reach,
            items: self.placed_in(place).await?,
            asked: self.asked_in(scope).await?,
            unsent: if is_team {
                self.team_diff(scope).await?
            } else {
                Vec::new()
            },
            refused: HashMap::new(),
            held: HashSet::new(),
            based: HashSet::new(),
            synced: Vec::new(),
            agreed: HashSet::new(),
        };
        let skipped = self.skipped(scope).await?;
        let refused = self.refused_in(scope).await?;
        let policies = self.scope_row(scope).await?.map(|row| row.policies).unwrap_or_default();
        for (kind, record) in kinds
            .into_iter()
            .filter_map(|kind| record_kind(kind).map(|record| (kind, record)))
        {
            let live = |base: &BaseRow| base.deleted.is_none();
            let bases = self.bases_in(scope, record).await?;
            reading.based.extend(
                bases
                    .iter()
                    .filter(|base| live(base))
                    .map(|base| named(kind, &base.key.record_id)),
            );
            let name = KindName::of(record);
            reading
                .held
                .extend(skipped.get(&name).into_iter().flatten().map(|id| named(kind, id)));
            reading.refused.extend(
                refused
                    .values()
                    .filter(|row| row.key.kind == name)
                    .map(|row| (named(kind, &row.key.record_id), row.code.clone())),
            );
            if !is_team
                && self.mode() == ServiceMode::Personal
                && self.categories().syncs(record)
                && !kind_off(policies, scope, record)
            {
                reading.synced.push(kind);
                let bases: HashMap<_, _> = bases
                    .iter()
                    .map(|base| (named(kind, &base.key.record_id), base))
                    .collect();
                let agreed = reading.items.iter().filter(|item| {
                    bases
                        .get(&named(item.kind, &item.id))
                        .is_some_and(|base| item.agreed(base))
                });
                reading.agreed.extend(agreed.map(|item| named(kind, &item.id)));
            }
        }
        Ok(reading)
    }

    async fn reach(
        &self,
        scope: ScopeName,
        body: Option<&ScopesBody>,
        pulled: Option<&[ScopeName]>,
    ) -> Result<Reach, SyncError> {
        let role = match body {
            Some(body) => match body.scopes.iter().find(|info| info.scope == scope) {
                Some(info) => info.role,
                None => return Ok(Reach::Lost),
            },
            None => self.scope_row(scope).await?.and_then(|row| row.role),
        };
        if pulled.is_some_and(|pulled| !pulled.contains(&scope)) || !self.team_pulled(scope).await? {
            return Ok(Reach::Unread);
        }
        Ok(if writes(role) { Reach::Writes } else { Reach::Reads })
    }

    async fn end_judged(&self, judged: &[Judged]) -> Result<(), SyncError> {
        for judged in judged {
            if let Verdict::Refused(code) = &judged.verdict {
                self.give_back(judged, code).await?;
            }
        }
        let mut places: Vec<LibraryPlace> = Vec::new();
        for judged in judged.iter().filter(|judged| judged.verdict == Verdict::Done) {
            if !places.contains(&judged.from) {
                places.push(judged.from);
            }
        }
        for place in places {
            let gone: Vec<&Placed> = judged
                .iter()
                .filter(|judged| judged.from == place && judged.verdict == Verdict::Done)
                .filter_map(|judged| judged.source.as_ref())
                .collect();
            self.remove_sources(place, &gone).await?;
        }
        let mut ended: HashMap<ScopeName, Vec<TeamLibraryArrival>> = HashMap::new();
        for judged in judged
            .iter()
            .filter(|judged| matches!(judged.verdict, Verdict::Done | Verdict::Ended))
        {
            ended.entry(judged.holder).or_default().push(judged.row.clone());
        }
        for (holder, rows) in ended {
            self.drop_arrivals(holder, rows).await?;
        }
        Ok(())
    }

    async fn remove_sources(&self, place: LibraryPlace, gone: &[&Placed]) -> Result<(), SyncError> {
        if place == LibraryPlace::Personal {
            for kind in [TeamLibraryKind::Query, TeamLibraryKind::Folder] {
                let changes = gone
                    .iter()
                    .filter(|item| item.kind == kind)
                    .map(|item| LocalChange::Delete {
                        record_id: item.id.clone(),
                    })
                    .collect();
                self.write_personal(kind, changes).await?;
            }
            return Ok(());
        }
        let planned: Vec<Planned> = gone
            .iter()
            .map(|item| Planned::Delete {
                kind: item.kind,
                id: item.id.clone(),
            })
            .collect();
        let read = self.policy_read().await?;
        self.write_planned(
            scope_of(place),
            &planned,
            &EnvelopeWrites::default(),
            Arrivals::default(),
            &read,
        )
        .await
    }

    // The target's copy goes when it is the one that was refused: never the only copy, nor one the person edited there
    // or the server already had, which stay listed as unsent edits.
    async fn give_back(&self, judged: &Judged, code: &str) -> Result<(), SyncError> {
        let target = judged
            .target
            .as_ref()
            .filter(|target| judged.source.is_some() && !judged.based && target.digest() == judged.row.digest);
        let row = judged.row.clone();
        match (target, judged.to) {
            (Some(target), LibraryPlace::Team(_)) => {
                let save = TeamLibrarySave {
                    removed_items: vec![(target.kind, target.id.clone())],
                    ..TeamLibrarySave::default()
                };
                let team = judged.holder.wire();
                self.store_write(move |store| {
                    store.save_blocking(&team, save, |local| local.arrivals.retain(|held| *held != row))
                })
                .await?;
                self.forget_refusal(judged.holder, kind_of(target.kind), &target.id)
                    .await?;
            }
            (Some(target), LibraryPlace::Personal) => {
                let gone = LocalChange::Delete {
                    record_id: target.id.clone(),
                };
                self.write_personal(target.kind, vec![gone]).await?;
                self.drop_arrivals(judged.holder, vec![row]).await?;
            }
            (None, _) => self.drop_arrivals(judged.holder, vec![row]).await?,
        }
        if judged.source.is_some() {
            let state = QueryMoveState::Refused { code: code.to_owned() };
            self.keep_refused_moves(vec![judged.status(state)]);
        }
        Ok(())
    }

    // So the same item, moved again, is sent again.
    async fn forget_refusal(&self, scope: ScopeName, kind: tablepro_records::Kind, id: &str) -> Result<(), SyncError> {
        let mut txn = begin(&self.state).await?;
        txn.delete(&RowKey::Refused(RecordKey::new(scope, kind, id.to_owned())))
            .await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }
}
