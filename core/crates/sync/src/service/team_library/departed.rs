// What a move or an undo deleted, watched until another copy is known to have outlived it (0157). Nothing conflicts
// across two scopes, so two devices can each delete the copy the other counts on. Of all of them, the device whose
// deletion the server took last reads every place after the others' deletions, so it sees that no copy is left and puts
// its own text back. That needs only the order of commits. Revisions of two scopes don't give it: the server holds the
// writer's account with a shared lock, so a lower revision can land after a higher one.

use std::collections::HashMap;
use std::sync::PoisonError;

use serde_json::Value;
use tablepro_records::Kind;
use tablepro_records::record_id::{library_ids_match, uuid_id};
use tablepro_storage::{
    SavedQueryDatabase, TeamLibraryDeparted, TeamLibraryItem, TeamLibraryKind, TeamLibraryMove, TeamLibrarySave,
    TeamLibraryStore,
};
use uuid::Uuid;

use super::super::{PassCtx, ServiceMode, ServiceSync, begin};
use super::arrivals::Reading;
use super::ledger::Ledger;
use super::moves::{TRIES, my_queries, personal_adapter, place, scope_of, store_changed, wire};
use super::placed::{self, Placed, personal_kind};
use super::plan::kind_of;
use crate::adapters::saved_queries::SavedQueryAdapter;
use crate::api::adapter::LocalChange;
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, ScopeName};
use crate::api::scopes::ScopesBody;
use crate::api::state::{BaseRow, Row, RowKey, RowRange, Table};
use crate::api::team_library::{LibraryPlace, TeamItemRef, TeamLibraryError};
use crate::engine::{Adapters, QueryCarrier};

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
    // The person deleted the query here.
    Deleted,
    Back,
}

// The departures the places had taken before a pass pulled anything.
#[derive(Default)]
pub(in crate::service) struct Taken(Vec<TeamLibraryDeparted>);

type Readings = HashMap<LibraryPlace, Reading>;

// One record, and what is known of its own deletion.
struct Watched<'r> {
    record: &'r TeamLibraryDeparted,
    // Its place had taken the deletion before this pass pulled anything.
    taken: bool,
    // What iCloud said of My Queries was asked for after that.
    asked_since: bool,
    // The push that may have had it in was never answered.
    unanswered: bool,
}

impl Watched<'_> {
    fn seen(&self, readings: &Readings, place: LibraryPlace) -> Seen {
        let Some(reading) = readings.get(&place) else {
            return Seen::Unknown;
        };
        let seen = reading.seen(self.record.kind, &self.record.id);
        if place != LibraryPlace::Personal || !self.taken || self.asked_since {
            return seen;
        }
        match seen {
            Seen::Live => Seen::Here,
            Seen::Gone => Seen::Unknown,
            seen => seen,
        }
    }

    fn fate(&self, readings: &Readings) -> Fate {
        let (Some(from), Some(relied)) = (
            place(self.record.from.as_deref()),
            place(self.record.relies_on.as_deref()),
        ) else {
            return Fate::Over;
        };
        let left = self.seen(readings, from);
        if matches!(left, Seen::Live | Seen::Here) {
            return Fate::Over;
        }
        let others: Vec<Seen> = readings
            .keys()
            .filter(|place| **place != from)
            .map(|place| self.seen(readings, *place))
            .collect();
        let counted_on = self.seen(readings, relied);
        if others.contains(&Seen::Live) {
            return if self.taken { Fate::Over } else { Fate::Keep };
        }
        let sent = matches!(counted_on, Seen::Gone | Seen::Unknown)
            && readings
                .get(&relied)
                .is_some_and(|reading| reading.sent_deletion(self.record.kind, &self.record.id));
        if counted_on == Seen::DeletedHere || sent {
            return Fate::Deleted;
        }
        if others.contains(&Seen::Here) || left == Seen::Unknown || counted_on == Seen::Unknown {
            return Fate::Keep;
        }
        let back = if left == Seen::DeletedHere {
            !self.unanswered
        } else {
            self.taken
        };
        if back { Fate::Back } else { Fate::Keep }
    }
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
    // None while TablePro Sync carries My Queries.
    pub(super) fn carrier(&self) -> Option<&QueryCarrier> {
        (self.mode() != ServiceMode::Personal).then_some(&self.carrier)
    }

    async fn departures(&self) -> Result<Vec<TeamLibraryDeparted>, SyncError> {
        self.store_read(TeamLibraryStore::departed_blocking).await
    }

    // Each of `gone` goes from `place` because the place beside it has it.
    pub(super) fn departing(place: LibraryPlace, gone: &[(&Placed, LibraryPlace)]) -> Vec<TeamLibraryDeparted> {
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

    // What My Queries' carrier has of a kind, or None while nobody can say. A provider that carries the kind no more still
    // applies its deletions to what it left agreed, once it is turned on again.
    pub(super) async fn carried_bases(&self, kind: Kind) -> Result<Option<Vec<BaseRow>>, SyncError> {
        let word = match self.carrier() {
            Some(carrier) => match carrier.word().filter(|word| !word.unread) {
                Some(word) => Some(word),
                None => return Ok(None),
            },
            None => None,
        };
        let mut bases = Vec::new();
        if word.as_ref().is_none_or(|word| !word.kinds.contains(&kind)) {
            bases = self.bases_in(ScopeName::Personal, kind).await?;
            let cut_short = self.removals_cut_short(kind).await?;
            bases.retain(|base| !cut_short.iter().any(|removal| removal.key == base.key));
            bases.extend(cut_short);
        }
        let of_kind = |base: &&BaseRow| base.key.kind.known() == Some(kind);
        bases.extend(word.iter().flat_map(|word| word.bases.iter().filter(of_kind).cloned()));
        Ok(Some(bases))
    }

    // What a pull of TablePro Sync took out of My Queries and did not commit, as when the person turned personal sync off
    // or the app ended in between. The next pull settles it, which may never come.
    pub(in crate::service) async fn removals_cut_short(&self, kind: Kind) -> Result<Vec<BaseRow>, SyncError> {
        let range = RowRange::ScopeKind(Table::PendingBases, ScopeName::Personal, KindName::of(kind));
        let rows = begin(&self.state).await?.scan(&range).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::PendingBase(base) if base.deleted.is_some() => Some(base),
                _ => None,
            })
            .collect())
    }

    // The departures whose place no longer has the item, by what the state and iCloud say now. Each is noted with the
    // iCloud passes begun so far, since what an earlier one saw of My Queries says nothing about it.
    async fn taken(&self) -> Result<Vec<TeamLibraryDeparted>, SyncError> {
        let records = self.departures().await?;
        let mut out = Vec::new();
        for record in &records {
            let bases = match place(record.from.as_deref()) {
                None => continue,
                Some(LibraryPlace::Personal) => match personal_kind(record.kind) {
                    Some(kind) => self.carried_bases(kind).await?,
                    None => Some(Vec::new()),
                },
                Some(team) => Some(self.bases_in(scope_of(team), kind_of(record.kind)).await?),
            };
            let live = |base: &BaseRow| base.deleted.is_none() && library_ids_match(&base.key.record_id, &record.id);
            if bases.is_some_and(|bases| !bases.iter().any(live)) {
                out.push(record.clone());
            }
        }
        self.note_taken(&records, &out);
        Ok(out)
    }

    fn note_taken(&self, records: &[TeamLibraryDeparted], taken: &[TeamLibraryDeparted]) {
        let carrier = self.carrier().filter(|_| !records.is_empty());
        let passes = self.carrier.passes();
        let mut noted = self
            .team_library
            .taken_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        noted.retain(|(record, _)| records.contains(record));
        for record in taken {
            if !noted.iter().any(|(known, _)| known == record) {
                noted.push((record.clone(), passes));
            }
        }
        if let Some(carrier) = carrier {
            carrier.wait_for_word();
            if let Some(last) = noted.iter().map(|(_, passes)| *passes).max() {
                carrier.pass_after(last);
            }
        }
    }

    // Whether `reading` of My Queries was asked for after the place of `record` had taken its deletion.
    fn asked_since(&self, reading: Option<&Reading>, record: &TeamLibraryDeparted) -> bool {
        let Some(carrier) = self.carrier() else { return true };
        let noted = self
            .team_library
            .taken_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let taken_at = noted
            .iter()
            .find(|(known, _)| known == record)
            .map(|(_, passes)| *passes);
        reading
            .and_then(|reading| reading.word.as_deref())
            .zip(taken_at)
            .is_some_and(|(word, passes)| carrier.is_after(word, passes))
    }

    // Whether the push that may have had the deletion in was never answered. iCloud answers with its next word.
    async fn deletion_unanswered(&self, record: &TeamLibraryDeparted) -> Result<bool, SyncError> {
        match place(record.from.as_deref()) {
            Some(LibraryPlace::Personal) if self.carrier().is_some() => Ok(false),
            Some(from) => {
                let outbox = RowKey::Outbox(scope_of(from));
                Ok(begin(&self.state).await?.get(&outbox).await?.is_some())
            }
            None => Ok(false),
        }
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
        let (mut waiting, mut deleted) = (Vec::new(), Vec::new());
        let has = |list: &[TeamItemRef], item: &TeamItemRef| list.iter().any(|held| held == item);
        // The newest text of an item is that of its last departure, which settles or holds up the ones before it.
        for record in records.into_iter().rev() {
            let item = TeamItemRef {
                kind: record.kind,
                id: record.id.to_lowercase(),
            };
            if has(&deleted, &item) || back.iter().any(|held| held.names(record.kind, &record.id)) {
                over.push(record);
                continue;
            }
            let watched = Watched {
                record: &record,
                taken: before.0.contains(&record),
                asked_since: self.asked_since(readings.get(&LibraryPlace::Personal), &record),
                unanswered: self.deletion_unanswered(&record).await?,
            };
            match watched.fate(&readings) {
                Fate::Keep => waiting.push(item),
                Fate::Over => over.push(record),
                Fate::Deleted => {
                    if !has(&waiting, &item) {
                        deleted.push(item);
                    }
                    over.push(record);
                }
                Fate::Back if has(&waiting, &item) => {}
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

    async fn personal_writes(&self, items: Vec<&Placed>) -> Result<Vec<PersonalWrite>, SyncError> {
        Ok(writes_of(&self.placed_in(LibraryPlace::Personal).await?, items))
    }

    // Deleting this account's Team Library here takes the records along, and with them the only text of a query of this
    // person's own whose other copy may be gone. My Queries keeps it, unless it has the query. A deletion that never went
    // up needs nothing: the account still has the query. A team's text stays with the team, since My Queries can go up to
    // whoever signs in next.
    pub(super) async fn keep_departures(&self) -> Result<(), SyncError> {
        let records = self.departures().await?;
        if records.iter().all(|record| record.from.is_some()) {
            return Ok(());
        }
        let taken = self.taken().await?;
        let unsaid = self
            .carrier()
            .is_some_and(|carrier| carrier.word().is_none_or(|word| word.unread));
        let mut keep = Vec::new();
        for record in records {
            if unsaid || taken.contains(&record) || self.deletion_unanswered(&record).await? {
                keep.push(record);
            }
        }
        // A stop holds back passes, and not what a sign-out leaves behind.
        keep_in_my_queries(&self.adapters, &keep).await
    }
}

type PersonalWrite = (TeamLibraryKind, Uuid, Value);

fn writes_of(held: &[Placed], items: Vec<&Placed>) -> Vec<PersonalWrite> {
    let back: Vec<Placed> = items.into_iter().cloned().collect();
    let named: Vec<TeamItemRef> = back.iter().map(Placed::item).collect();
    // Each folder before what it holds.
    placed::with_contents(&back, &named)
        .iter()
        .map(|item| {
            let parent = item
                .parent
                .as_deref()
                .filter(|parent| {
                    [held, &back]
                        .iter()
                        .any(|items| placed::find(items, TeamLibraryKind::Folder, parent).is_some())
                })
                .and_then(|parent| Uuid::parse_str(parent).ok());
            let id = item.uuid().unwrap_or_else(Uuid::new_v4);
            (item.kind, id, item.personal_fields(parent))
        })
        .collect()
}

// The last text of each item that left My Queries, where My Queries has none.
async fn keep_in_my_queries(adapters: &Adapters, records: &[TeamLibraryDeparted]) -> Result<(), SyncError> {
    let mut keep: Vec<Placed> = Vec::new();
    for record in records.iter().rev().filter(|record| record.from.is_none()) {
        if placed::find(&keep, record.kind, &record.id).is_none() {
            keep.extend(placed(record));
        }
    }
    let writes = writes_of(&my_queries(adapters).await?, keep.iter().collect());
    for kind in [TeamLibraryKind::Folder, TeamLibraryKind::Query] {
        let mut tries = 0;
        loop {
            tries += 1;
            let held = my_queries(adapters).await?;
            let puts: Vec<LocalChange> = writes
                .iter()
                .filter(|(held_kind, id, _)| *held_kind == kind && placed::find(&held, kind, &uuid_id(*id)).is_none())
                .map(|(_, id, fields)| LocalChange::Put {
                    record_id: uuid_id(*id),
                    fields: fields.clone(),
                })
                .collect();
            if puts.is_empty() {
                break;
            }
            match personal_adapter(adapters, kind)?.apply(ScopeName::Personal, puts).await {
                Err(error) if store_changed(&error.clone().into()) && tries < TRIES => {}
                Err(error) => return Err(error.into()),
                Ok(_) => break,
            }
        }
    }
    Ok(())
}

// For the data of an account whose service does not run: nothing says whether its deletions went up, so every text comes
// back that My Queries has not.
pub async fn keep_departed_queries(
    saved: &SavedQueryDatabase,
    records: &[TeamLibraryDeparted],
) -> Result<(), SyncError> {
    keep_in_my_queries(&Adapters::new(SavedQueryAdapter::all(saved, None)), records).await
}

fn came_back(back: &[(TeamLibraryDeparted, Placed)], now: LibraryPlace) -> Ledger {
    Ledger {
        settled: back.iter().map(|(record, _)| record.clone()).collect(),
        back: back.iter().map(|(record, item)| notice(record, item, now)).collect(),
        ..Ledger::default()
    }
}
