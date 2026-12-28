// What a move or an undo deleted, watched until another copy is known to have outlived it (0157). Nothing conflicts
// across two scopes, so two devices can each delete the copy the other counts on. Of all of them, the device whose
// deletion the server took last reads every place after the others' deletions, so it sees that no copy is left and puts
// its own text back. That needs only the order of commits. Revisions of two scopes don't give it: the server holds the
// writer's account with a shared lock, so a lower revision can land after a higher one.

use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

use serde_json::Value;
use tablepro_records::record_id::{library_ids_match, uuid_id};
use tablepro_storage::{
    TeamLibraryDeparted, TeamLibraryItem, TeamLibraryKind, TeamLibraryMove, TeamLibrarySave, TeamLibraryStore,
};
use uuid::Uuid;

use super::super::{PassCtx, ServiceMode, ServiceSync, begin};
use super::arrivals::Reading;
use super::ledger::Ledger;
use super::moves::{place, scope_of, store_changed, wire};
use super::placed::{self, Placed, personal_kind};
use super::plan::kind_of;
use crate::api::adapter::LocalChange;
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::scopes::ScopesBody;
use crate::api::state::RowKey;
use crate::api::team_library::{LibraryPlace, MyQueriesCarrier, TeamItemRef, TeamLibraryError};

// What this device knows of an item in one place, after a pull of it in this pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Seen {
    // The place has it, and so does this device.
    Live,
    // This device has it, and the place is not known to.
    Here,
    // The place has it, and this device deleted it.
    DeletedHere,
    Gone,
    // Not pulled to the end, not readable, or waiting for the person.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Keep,
    Over,
    Back,
}

// What the app said of My Queries while personal sync is not TablePro Sync's.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) enum Elsewhere {
    #[default]
    Unsaid,
    ThisComputer,
    Icloud {
        held: HashSet<(TeamLibraryKind, String)>,
        // The departures that were taken before the fetch began.
        taken: Vec<TeamLibraryDeparted>,
    },
}

#[derive(Default)]
pub(super) struct ElsewhereSlot {
    pub(super) said: Elsewhere,
    fetches: u64,
    // The fetch under way, and the departures taken before it.
    fetching: Option<(u64, Vec<TeamLibraryDeparted>)>,
}

impl ElsewhereSlot {
    // What a fetch saw before My Queries lost an item says nothing of that.
    fn forget_fetch(&mut self) {
        self.fetching = None;
        if matches!(self.said, Elsewhere::Icloud { .. }) {
            self.said = Elsewhere::Unsaid;
        }
    }
}

// The departures the places had taken before a pass pulled anything.
#[derive(Default)]
pub(in crate::service) struct Taken(Vec<TeamLibraryDeparted>);

type Readings = HashMap<LibraryPlace, Reading>;

fn seen(readings: &Readings, place: LibraryPlace, record: &TeamLibraryDeparted, taken: bool) -> Seen {
    let Some(reading) = readings.get(&place) else {
        return Seen::Unknown;
    };
    match (reading.seen(record.kind, &record.id), &reading.elsewhere) {
        // iCloud said so before it was asked about this deletion.
        (Seen::Live, Some(Elsewhere::Icloud { taken: known, .. })) if taken && !known.contains(record) => Seen::Here,
        (seen, _) => seen,
    }
}

fn fate(readings: &Readings, record: &TeamLibraryDeparted, taken: bool, unanswered: bool) -> Fate {
    let (Some(from), Some(relied)) = (place(record.from.as_deref()), place(record.relies_on.as_deref())) else {
        return Fate::Over;
    };
    let left = seen(readings, from, record, taken);
    if matches!(left, Seen::Live | Seen::Here) {
        return Fate::Over;
    }
    let others: Vec<Seen> = readings
        .keys()
        .filter(|place| **place != from)
        .map(|place| seen(readings, *place, record, taken))
        .collect();
    let counted_on = seen(readings, relied, record, taken);
    if others.contains(&Seen::Live) {
        return if taken { Fate::Over } else { Fate::Keep };
    }
    // The person deleted the query here.
    if counted_on == Seen::DeletedHere {
        return Fate::Over;
    }
    if others.contains(&Seen::Here) || left == Seen::Unknown || counted_on == Seen::Unknown {
        return Fate::Keep;
    }
    let back = if left == Seen::DeletedHere { !unanswered } else { taken };
    if back { Fate::Back } else { Fate::Keep }
}

fn placed(record: &TeamLibraryDeparted) -> Option<Placed> {
    Placed::kept(record.kind, &record.id, &record.fields, record.from.is_some())
}

fn notice(record: &TeamLibraryDeparted, item: &Placed, now: LibraryPlace) -> TeamLibraryMove {
    let now = wire(now);
    let other = if record.relies_on == now {
        record.from.clone()
    } else {
        record.relies_on.clone()
    };
    TeamLibraryMove {
        kind: record.kind,
        id: record.id.clone(),
        from: now,
        to: other,
        source: item.content(),
        wrote: None,
        accepted: None,
        brought: Vec::new(),
        ended: Some(TeamLibraryError::CameBack.code().to_owned()),
        undone: false,
    }
}

impl ServiceSync {
    pub(super) fn elsewhere(&self) -> Option<Elsewhere> {
        (self.mode() != ServiceMode::Personal).then(|| self.elsewhere_slot().said.clone())
    }

    fn elsewhere_slot(&self) -> std::sync::MutexGuard<'_, ElsewhereSlot> {
        self.team_library
            .elsewhere
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    // Another carrier says nothing of what the last one held.
    pub(in crate::service) fn forget_carrier(&self) {
        let mut slot = self.elsewhere_slot();
        slot.forget_fetch();
        slot.said = Elsewhere::Unsaid;
    }

    pub(super) async fn icloud_fetch(&self) -> Result<u64, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let taken = self.taken().await?;
        let mut slot = self.elsewhere_slot();
        slot.fetches += 1;
        let fetch = slot.fetches;
        slot.fetching = Some((fetch, taken));
        drop(slot);
        drop(session);
        Ok(fetch)
    }

    pub(super) async fn carried_by(&self, carrier: MyQueriesCarrier) -> Result<bool, SyncError> {
        self.signed_in()?;
        let session = self.session.lock().await;
        let mut slot = self.elsewhere_slot();
        slot.said = match carrier {
            MyQueriesCarrier::ThisComputer => {
                slot.fetching = None;
                Elsewhere::ThisComputer
            }
            MyQueriesCarrier::Icloud { fetch, held } => {
                let Some((_, taken)) = slot.fetching.take_if(|(began, _)| *began == fetch) else {
                    return Ok(false);
                };
                Elsewhere::Icloud {
                    held: held
                        .into_iter()
                        .map(|item| (item.kind, item.id.to_lowercase()))
                        .collect(),
                    taken,
                }
            }
        };
        drop(slot);
        drop(session);
        self.journal.pass_soon(PassReason::Person);
        Ok(true)
    }

    async fn departures(&self) -> Result<Vec<TeamLibraryDeparted>, SyncError> {
        self.store_read(TeamLibraryStore::departed_blocking).await
    }

    // Each of `gone` goes from `place` because the place beside it has it.
    pub(super) fn departing(&self, place: LibraryPlace, gone: &[(&Placed, LibraryPlace)]) -> Vec<TeamLibraryDeparted> {
        if place == LibraryPlace::Personal {
            self.elsewhere_slot().forget_fetch();
        }
        gone.iter()
            .map(|(item, relied)| TeamLibraryDeparted {
                kind: item.kind,
                id: item.id.clone(),
                from: wire(place),
                relies_on: wire(*relied),
                fields: item.to_keep(),
            })
            .collect()
    }

    // The departures whose place no longer has the item, by what the state and iCloud say now.
    async fn taken(&self) -> Result<Vec<TeamLibraryDeparted>, SyncError> {
        let mut out = Vec::new();
        for record in self.departures().await? {
            let Some(from) = place(record.from.as_deref()) else {
                continue;
            };
            let elsewhere = self.elsewhere().filter(|_| from == LibraryPlace::Personal);
            let has = match elsewhere {
                Some(Elsewhere::Unsaid) => true,
                Some(Elsewhere::ThisComputer) => false,
                Some(Elsewhere::Icloud { held, .. }) => held.contains(&(record.kind, record.id.to_lowercase())),
                None => {
                    let kind = match from {
                        LibraryPlace::Personal => personal_kind(record.kind),
                        LibraryPlace::Team(_) => Some(kind_of(record.kind)),
                    };
                    let bases = match kind {
                        Some(kind) => self.bases_in(scope_of(from), kind).await?,
                        None => Vec::new(),
                    };
                    bases
                        .iter()
                        .any(|base| base.deleted.is_none() && library_ids_match(&base.key.record_id, &record.id))
                }
            };
            if !has {
                out.push(record);
            }
        }
        Ok(out)
    }

    pub(in crate::service) async fn departures_before_pull(&self) -> Taken {
        if !self.has_team_library() || self.team_library_off() {
            return Taken::default();
        }
        Taken(self.taken().await.unwrap_or_else(|error| {
            tracing::warn!(
                code = error.code(),
                "what the moves deleted is looked at after the next pull"
            );
            Vec::new()
        }))
    }

    // Between the pulls and the pushes, so a deletion that was not sent yet can still be taken back. What it could not
    // decide waits for the next pass.
    pub(in crate::service) async fn departures_after_pull(&self, ctx: &PassCtx, before: &Taken) {
        if !self.has_team_library() || self.team_library_off() {
            return;
        }
        let read: Vec<ScopeName> = ctx.read_to_end.iter().copied().collect();
        if let Err(error) = self.settle_departures(&ctx.body, &read, before).await {
            tracing::warn!(
                code = error.code(),
                "what a move deleted is looked at after the next pull"
            );
        }
    }

    // A deletion taken in this pass is settled by a pull that starts after it, so that comes at once.
    pub(in crate::service) async fn departures_after_push(&self, before: &Taken) {
        if !self.has_team_library() || self.team_library_off() {
            return;
        }
        if let Ok(now) = self.taken().await
            && now.iter().any(|record| !before.0.contains(record))
        {
            self.journal.pass_soon(PassReason::Person);
        }
    }

    async fn settle_departures(&self, body: &ScopesBody, read: &[ScopeName], before: &Taken) -> Result<(), SyncError> {
        let records = self.departures().await?;
        if records.is_empty() {
            return Ok(());
        }
        self.team_commit_check()?;
        let mut places = vec![LibraryPlace::Personal];
        places.extend(body.scopes.iter().filter_map(|info| match info.scope {
            ScopeName::Team(team) => Some(LibraryPlace::Team(team)),
            _ => None,
        }));
        for record in &records {
            for named in [&record.from, &record.relies_on] {
                places.extend(place(named.as_deref()).filter(|place| !places.contains(place)));
            }
        }
        let mut readings = Readings::new();
        for place in places {
            readings.insert(place, self.reading(place, Some(body), Some(read)).await?);
        }
        let mut over = Vec::new();
        let mut back: Vec<TeamLibraryDeparted> = Vec::new();
        // The newest text of an item is that of its last departure.
        for record in records.into_iter().rev() {
            let unanswered = match place(record.from.as_deref()) {
                Some(from) => {
                    let outbox = RowKey::Outbox(scope_of(from));
                    begin(&self.state).await?.get(&outbox).await?.is_some()
                }
                None => false,
            };
            match fate(&readings, &record, before.0.contains(&record), unanswered) {
                Fate::Keep => {}
                Fate::Over => over.push(record),
                Fate::Back if back.iter().any(|held| held.names(record.kind, &record.id)) => {}
                Fate::Back => back.push(record),
            }
        }
        self.update_ledger(Ledger {
            settled: over,
            ..Ledger::default()
        })
        .await?;
        self.put_back(&readings, back).await
    }

    // Where each was deleted from, or in My Queries when that place takes no writes any more.
    async fn put_back(&self, readings: &Readings, back: Vec<TeamLibraryDeparted>) -> Result<(), SyncError> {
        let mut by_place: HashMap<LibraryPlace, Vec<(TeamLibraryDeparted, Placed)>> = HashMap::new();
        for record in back {
            let (Some(from), Some(item)) = (place(record.from.as_deref()), placed(&record)) else {
                continue;
            };
            let to = match readings.get(&from) {
                Some(reading) if from != LibraryPlace::Personal && !reading.takes_writes() => LibraryPlace::Personal,
                _ => from,
            };
            by_place.entry(to).or_default().push((record, item));
        }
        for (to, items) in by_place {
            tracing::info!(items = items.len(), "queries whose other copy was deleted came back");
            match to {
                LibraryPlace::Team(_) => self.put_back_in_team(to, items).await?,
                LibraryPlace::Personal => self.put_back_in_personal(items).await?,
            }
            self.journal.pass_soon(PassReason::Person);
        }
        Ok(())
    }

    async fn put_back_in_team(
        &self,
        to: LibraryPlace,
        back: Vec<(TeamLibraryDeparted, Placed)>,
    ) -> Result<(), SyncError> {
        let held = self.placed_in(to).await?;
        let has_folder = |id: &str| {
            placed::find(&held, TeamLibraryKind::Folder, id).is_some()
                || back.iter().any(|(_, item)| item.is(TeamLibraryKind::Folder, id))
        };
        let save = TeamLibrarySave {
            items: back
                .iter()
                .map(|(record, item)| TeamLibraryItem {
                    kind: record.kind,
                    id: record.id.clone(),
                    fields: item.to_team(&record.fields, has_folder),
                })
                .collect(),
            ..TeamLibrarySave::default()
        };
        let ledger = came_back(&back, to);
        let read = self.policy_read().await?;
        self.team_commit_check()?;
        let team = scope_of(to).wire();
        self.store_write(move |store| {
            let saved = store.save_with_ledger_blocking(&team, save, |held| ledger.write(held));
            drop(read);
            saved
        })
        .await
    }

    // Two files, so the queries land first: a crash in between ends the record, since its place has the query again.
    async fn put_back_in_personal(&self, back: Vec<(TeamLibraryDeparted, Placed)>) -> Result<(), SyncError> {
        let writes = self
            .personal_writes(back.iter().map(|(_, item)| item).collect())
            .await?;
        self.put_missing(&writes).await?;
        self.update_ledger(came_back(&back, LibraryPlace::Personal)).await
    }

    async fn personal_writes(&self, items: Vec<&Placed>) -> Result<Vec<(TeamLibraryKind, Uuid, Value)>, SyncError> {
        let held = self.placed_in(LibraryPlace::Personal).await?;
        let back: Vec<Placed> = items.into_iter().cloned().collect();
        let named: Vec<TeamItemRef> = back.iter().map(Placed::item).collect();
        // Each folder before what it holds.
        Ok(placed::with_contents(&back, &named)
            .iter()
            .map(|item| {
                let parent = item
                    .parent
                    .as_deref()
                    .filter(|parent| {
                        [&held, &back]
                            .iter()
                            .any(|items| placed::find(items, TeamLibraryKind::Folder, parent).is_some())
                    })
                    .and_then(|parent| Uuid::parse_str(parent).ok());
                let id = item.uuid().unwrap_or_else(Uuid::new_v4);
                (item.kind, id, item.personal_fields(parent))
            })
            .collect())
    }

    // Deleting this account's Team Library here takes the records along, and with them the only text of a query whose
    // other copy may be gone. My Queries keeps it, unless it has the query. A deletion that never went up needs nothing:
    // the place still has the query.
    pub(super) async fn keep_departures(&self) -> Result<(), SyncError> {
        let records = self.departures().await?;
        if records.is_empty() {
            return Ok(());
        }
        let taken = self.taken().await?;
        let mut keep: Vec<Placed> = Vec::new();
        for record in records.iter().rev() {
            let unsure = match place(record.from.as_deref()) {
                Some(from) => {
                    let outbox = RowKey::Outbox(scope_of(from));
                    begin(&self.state).await?.get(&outbox).await?.is_some()
                }
                None => false,
            };
            if (unsure || taken.contains(record)) && placed::find(&keep, record.kind, &record.id).is_none() {
                keep.extend(placed(record));
            }
        }
        // A stop holds back passes, and not what a sign-out leaves behind.
        let writes = self.personal_writes(keep.iter().collect()).await?;
        for kind in [TeamLibraryKind::Folder, TeamLibraryKind::Query] {
            let mut tries = 0;
            loop {
                tries += 1;
                let held = self.placed_in(LibraryPlace::Personal).await?;
                let puts: Vec<LocalChange> = writes
                    .iter()
                    .filter(|(held_kind, id, _)| {
                        *held_kind == kind && placed::find(&held, kind, &uuid_id(*id)).is_none()
                    })
                    .map(|(_, id, fields)| LocalChange::Put {
                        record_id: uuid_id(*id),
                        fields: fields.clone(),
                    })
                    .collect();
                if puts.is_empty() {
                    break;
                }
                match self.personal_adapter(kind)?.apply(ScopeName::Personal, puts).await {
                    Err(error) if store_changed(&error.clone().into()) && tries < super::moves::TRIES => {}
                    Err(error) => return Err(error.into()),
                    Ok(_) => break,
                }
            }
        }
        Ok(())
    }
}

fn came_back(back: &[(TeamLibraryDeparted, Placed)], now: LibraryPlace) -> Ledger {
    Ledger {
        settled: back.iter().map(|(record, _)| record.clone()).collect(),
        back: back.iter().map(|(record, item)| notice(record, item, now)).collect(),
        ..Ledger::default()
    }
}
