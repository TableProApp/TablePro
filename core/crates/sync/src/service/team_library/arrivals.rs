// How each move begun here ends (0157), after every pass. Its row says what the source said and what the move wrote, and
// both copies are read against it: the source goes only while the target is known to have it and each says what the row
// expects, and the target's copy is taken away only while it is as the move wrote it. Anything else keeps both copies
// and says so. A row goes last or with the item, so a crash runs its end again.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tablepro_records::record_id::library_ids_match;
use tablepro_storage::{TeamLibraryKind, TeamLibraryMove, TeamLibrarySave};

use super::super::scopes::kind_off;
use super::super::{ServiceSync, Session, begin};
use super::departed::Seen;
use super::ledger::Ledger;
use super::moves::{TRIES, place, scope_of, store_changed};
use super::placed::{self, Placed, inside, personal_kind};
use super::plan::{Planned, kind_of};
use super::secrets::EnvelopeWrites;
use super::unsent::Unsent;
use super::{UnsentState, listed, writes};
use crate::api::adapter::LocalChange;
use crate::api::control::PassReason;
use crate::api::error::{AdapterError, SyncError};
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::scopes::ScopesBody;
use crate::api::state::{BaseRow, RowKey, Standing};
use crate::api::team_library::{LibraryPlace, QueryMoveState, QueryMoveStatus, TeamItemRef, TeamLibraryError};
use crate::engine::{QueryCarrier, Word};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Verdict {
    Waits,
    // Waits for something named, and goes on by itself.
    Blocked(String),
    // The target has it, and both say what the row expects: the source goes.
    Done,
    // The person picks one.
    Differs,
    // Nothing is left to do but drop the row.
    Over,
    // The source stays, and the target's copy goes if the move wrote it, unless it `keeps` it.
    Refused { code: String, keeps: bool },
    // A folder whose source holds something that is not going, with the code of the item that came back.
    Stays(Option<String>),
    // The person took the move back earlier, and the target turned out to have the copy.
    Undo,
}

impl Verdict {
    fn refused(error: &TeamLibraryError) -> Self {
        Self::Refused {
            code: error.code().to_owned(),
            keeps: false,
        }
    }

    fn blocked(error: &TeamLibraryError) -> Self {
        Self::Blocked(error.code().to_owned())
    }
}

pub(super) struct Judged {
    pub(super) row: TeamLibraryMove,
    pub(super) from: LibraryPlace,
    pub(super) to: LibraryPlace,
    pub(super) source: Option<Placed>,
    pub(super) target: Option<Placed>,
    // Some, and its team still lists this account.
    pub(super) has_source: bool,
    // This account opens the source, and its last pull ended.
    source_read: bool,
    // A push that may have had the target's copy in it was never answered, and no pull since says what became of it.
    in_doubt: bool,
    target_hidden: bool,
    // The target's copy can go: it never went up, or this account can delete it there.
    removable: bool,
    pub(super) verdict: Verdict,
}

impl Judged {
    pub(super) fn status(&self, state: QueryMoveState) -> QueryMoveStatus {
        QueryMoveStatus {
            has_source: self.has_source,
            ..status(&self.row, (self.from, self.to), [&self.source, &self.target], state)
        }
    }

    pub(super) fn is(&self, from: LibraryPlace, to: LibraryPlace, item: &TeamItemRef) -> bool {
        (self.from, self.to) == (from, to) && self.row.names(item.kind, &item.id)
    }

    // Never the only copy the person can read, nor one the move did not write as it is now.
    pub(super) fn can_take_back(&self) -> bool {
        self.has_source
            && self.source_read
            && self.removable
            && self
                .target
                .as_ref()
                .is_some_and(|target| target.is_written_by(&self.row))
    }

    pub(super) fn source_changed(&self) -> bool {
        self.source
            .as_ref()
            .is_some_and(|source| source.content() != self.row.source)
    }

    pub(super) fn differs(&self) -> bool {
        self.source_changed()
            || self
                .target
                .as_ref()
                .is_some_and(|target| !target.is_expected(&self.row))
    }
}

pub(super) fn status(
    row: &TeamLibraryMove,
    (from, to): (LibraryPlace, LibraryPlace),
    copies: [&Option<Placed>; 2],
    state: QueryMoveState,
) -> QueryMoveStatus {
    QueryMoveStatus {
        item: TeamItemRef {
            kind: row.kind,
            id: row.id.clone(),
        },
        name: copies.into_iter().flatten().next().map(|item| item.name.clone()),
        from,
        to,
        has_source: true,
        state,
    }
}

// What a place says of the items on their way to or from it.
pub(super) struct Reading {
    reach: Reach,
    // Why this account cannot open the team.
    hidden: Option<String>,
    pull_only: bool,
    items: Vec<Placed>,
    asked: HashSet<(TeamLibraryKind, String)>,
    unsent: Vec<Unsent>,
    refused: HashMap<(TeamLibraryKind, String), String>,
    held: HashSet<(TeamLibraryKind, String)>,
    based: HashSet<(TeamLibraryKind, String)>,
    // The items the place once had and deleted.
    deleted: HashSet<(TeamLibraryKind, String)>,
    // The kinds of My Queries that sync from here.
    synced: Vec<TeamLibraryKind>,
    // This engine carries the teams only: what My Queries' carrier said, or why it says nothing.
    pub(super) word: Option<Arc<Word>>,
    unsaid: Option<TeamLibraryError>,
    // My Queries, once a pull of the personal scope ended in this pass.
    own: Option<Own>,
    // The items of My Queries its server has as they are here.
    agreed: HashSet<(TeamLibraryKind, String)>,
    // What only a person can change before anything goes up to it.
    held_up: Option<String>,
    // A push to it was never answered, and it was not pulled since.
    unanswered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Own {
    Read,
    Unread,
    // The account syncs nothing personal.
    NoScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Writes,
    Reads,
    // No pull of it ended this time.
    Unread,
    Lost,
}

fn own(body: Option<&ScopesBody>, pulled: Option<&[ScopeName]>) -> Own {
    let mine = ScopeName::Personal;
    if body.is_some_and(|body| !body.scopes.iter().any(|info| info.scope == mine)) {
        Own::NoScope
    } else if pulled.is_some_and(|pulled| pulled.contains(&mine)) {
        Own::Read
    } else {
        Own::Unread
    }
}

fn named(kind: TeamLibraryKind, id: &str) -> (TeamLibraryKind, String) {
    (kind, id.to_lowercase())
}

impl Reading {
    fn new(reach: Reach, items: Vec<Placed>) -> Self {
        Self {
            reach,
            hidden: None,
            pull_only: false,
            items,
            asked: HashSet::new(),
            unsent: Vec::new(),
            refused: HashMap::new(),
            held: HashSet::new(),
            based: HashSet::new(),
            deleted: HashSet::new(),
            synced: Vec::new(),
            word: None,
            unsaid: None,
            own: None,
            agreed: HashSet::new(),
            held_up: None,
            unanswered: false,
        }
    }

    fn syncs(&mut self, kind: TeamLibraryKind, bases: &[BaseRow]) {
        self.synced.push(kind);
        let bases: HashMap<_, _> = bases
            .iter()
            .map(|base| (named(kind, &base.key.record_id), base))
            .collect();
        let agreed = self.items.iter().filter(|item| {
            bases
                .get(&named(item.kind, &item.id))
                .is_some_and(|base| item.agreed(base))
        });
        self.agreed.extend(agreed.map(|item| named(kind, &item.id)));
    }

    fn waits(&self) -> Verdict {
        self.held_up.clone().map_or(Verdict::Waits, Verdict::Blocked)
    }

    // Done stands for "it has the item", before the source is read.
    fn target(&self, place: LibraryPlace, row: &TeamLibraryMove) -> Verdict {
        let key = named(row.kind, &row.id);
        let item = placed::find(&self.items, row.kind, &row.id);
        match place {
            LibraryPlace::Personal => self.personal_target(&key, item),
            LibraryPlace::Team(_) => self.team_target(&key, item, row),
        }
    }

    // Only for a place whose last pull ended with this account able to read it, or that no pull brings.
    pub(super) fn seen(&self, kind: TeamLibraryKind, id: &str) -> Seen {
        let key = named(kind, id);
        let here = placed::find(&self.items, kind, id);
        if self.reach == Reach::Lost {
            return Seen::Gone;
        }
        if self.unsaid.is_some() {
            return Seen::Unknown;
        }
        // Nothing takes from this computer what only this computer keeps.
        if here.is_some_and(|item| item.standing == Standing::LocalOnly) {
            return Seen::Live;
        }
        let stays = self.word.is_some() || self.own.is_some_and(|own| own != Own::NoScope);
        let stays = (stays && !self.synced.contains(&kind)) || self.own == Some(Own::NoScope);
        if stays {
            // Turned on again, the last provider would still delete here what it left agreed.
            let unread = self.word.as_ref().is_some_and(|word| word.unread);
            return match here {
                Some(_) if unread || self.based.contains(&key) => Seen::Here,
                Some(_) => Seen::Live,
                None if unread => Seen::Unknown,
                None if self.deleted.contains(&key) => Seen::Gone,
                None => Seen::DeletedHere,
            };
        }
        if self.own == Some(Own::Unread)
            || self.reach == Reach::Unread
            || self.hidden.is_some()
            || self.held.contains(&key)
        {
            return Seen::Unknown;
        }
        match (here.is_some(), self.based.contains(&key)) {
            (true, true) => Seen::Live,
            (true, false) => Seen::Here,
            (false, true) => Seen::DeletedHere,
            (false, false) => Seen::Gone,
        }
    }

    // iCloud let go of it because this device had deleted it.
    pub(super) fn sent_deletion(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.word.as_ref().is_some_and(|word| {
            word.deleted_here
                .iter()
                .any(|key| key.kind.known() == personal_kind(kind) && library_ids_match(&key.record_id, id))
        })
    }

    pub(super) fn takes_writes(&self) -> bool {
        self.reach == Reach::Writes && !self.pull_only && self.hidden.is_none()
    }

    // With the category off, My Queries are on this computer by the person's own choice.
    fn personal_target(&self, key: &(TeamLibraryKind, String), item: Option<&Placed>) -> Verdict {
        let Some(item) = item else {
            return Verdict::refused(&TeamLibraryError::ItemGone);
        };
        if item.standing != Standing::Syncs && (self.unsaid.is_some() || self.synced.contains(&item.kind)) {
            return Verdict::blocked(&TeamLibraryError::OnlyOnThisComputer);
        }
        if let Some(unsaid) = &self.unsaid {
            return Verdict::blocked(unsaid);
        }
        if !self.synced.contains(&item.kind) {
            return Verdict::Done;
        }
        if let Some(code) = self.refused.get(key) {
            return Verdict::Refused {
                code: code.clone(),
                keeps: false,
            };
        }
        if self.agreed.contains(key) && !self.held.contains(key) {
            Verdict::Done
        } else if self.word.is_some() {
            Verdict::blocked(&TeamLibraryError::NotInIcloud)
        } else {
            self.waits()
        }
    }

    fn team_target(&self, key: &(TeamLibraryKind, String), item: Option<&Placed>, row: &TeamLibraryMove) -> Verdict {
        if self.reach == Reach::Lost {
            return Verdict::refused(&TeamLibraryError::UnknownTeam);
        }
        if let Some(code) = &self.hidden {
            return Verdict::Blocked(code.clone());
        }
        if self.reach == Reach::Unread {
            return self.waits();
        }
        let unsent = self
            .unsent
            .iter()
            .find(|unsent| unsent.kind == row.kind && library_ids_match(&unsent.key.record_id, &row.id));
        match unsent {
            Some(unsent) if unsent.state == UnsentState::Conflict => Verdict::blocked(&TeamLibraryError::InConflict),
            Some(unsent) if unsent.deletion => Verdict::refused(&TeamLibraryError::ItemGone),
            Some(Unsent {
                state: UnsentState::Refused { code },
                ..
            }) => Verdict::Refused {
                code: code.clone(),
                keeps: false,
            },
            Some(_) if self.reach == Reach::Reads => Verdict::refused(&TeamLibraryError::NotWritable),
            Some(_) if self.pull_only => Verdict::blocked(&TeamLibraryError::PullOnly),
            Some(_) => self.waits(),
            None if self.held.contains(key) => self.waits(),
            None => match (self.based.contains(key), item) {
                (true, Some(_)) => Verdict::Done,
                (false, None) => Verdict::refused(&TeamLibraryError::ItemGone),
                _ => self.waits(),
            },
        }
    }

    // A move the person took back before anyone knew whether this target has the copy.
    fn taken_back(&self, source: &Self, judged: &Judged) -> Verdict {
        if self.reach == Reach::Lost || !judged.has_source {
            return Verdict::Over;
        }
        if judged.in_doubt || self.reach == Reach::Unread {
            return self.waits();
        }
        if let Some(code) = &self.hidden {
            return Verdict::Blocked(code.clone());
        }
        // This device cannot read the copy to take back, and no pass changes that by itself.
        if self.held.contains(&named(judged.row.kind, &judged.row.id)) {
            let unreadable = || TeamLibraryError::Malformed { what: "item" }.code().to_owned();
            return Verdict::Blocked(self.held_up.clone().unwrap_or_else(unreadable));
        }
        if judged.target.is_none() {
            return Verdict::Over;
        }
        if let Some(code) = &source.hidden {
            return Verdict::Blocked(code.clone());
        }
        if source.reach == Reach::Unread {
            return Verdict::Waits;
        }
        if self.asked.contains(&named(judged.row.kind, &judged.row.id)) {
            return Verdict::blocked(&TeamLibraryError::InConflict);
        }
        if judged.can_take_back() {
            return Verdict::Undo;
        }
        if self.pull_only {
            return Verdict::blocked(&TeamLibraryError::PullOnly);
        }
        let why = if self.reach == Reach::Reads {
            TeamLibraryError::NotWritable
        } else {
            TeamLibraryError::ItemDiffers
        };
        Verdict::Refused {
            code: why.code().to_owned(),
            keeps: true,
        }
    }

    // What the source makes of what its target answered.
    fn settle(&self, judged: &Judged, arrived: Verdict) -> Verdict {
        if !judged.has_source {
            // The target's copy is the only one, whatever became of it.
            return match arrived {
                Verdict::Done | Verdict::Refused { .. } => Verdict::Over,
                waits => waits,
            };
        }
        if let Verdict::Refused { code, .. } = &arrived {
            // Whether the source is still there is not known, so the target's copy stays until it is.
            return if self.reach == Reach::Unread || self.hidden.is_some() {
                Verdict::Blocked(code.clone())
            } else {
                arrived
            };
        }
        if judged.target.is_none() {
            return arrived;
        }
        if let Some(code) = &self.hidden {
            return Verdict::Blocked(code.clone());
        }
        if self.asked.contains(&named(judged.row.kind, &judged.row.id)) {
            return Verdict::blocked(&TeamLibraryError::InConflict);
        }
        // A team this account cannot open shows no text to compare.
        if judged.differs() && !judged.target_hidden {
            return Verdict::Differs;
        }
        if arrived != Verdict::Done {
            return arrived;
        }
        match self.reach {
            Reach::Reads => Verdict::Refused {
                code: TeamLibraryError::NotWritable.code().to_owned(),
                keeps: true,
            },
            Reach::Unread | Reach::Lost => Verdict::Waits,
            Reach::Writes if self.pull_only => Verdict::blocked(&TeamLibraryError::PullOnly),
            Reach::Writes => Verdict::Done,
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
            let mut stays = None;
            for item in inside(held, &folder.row.id) {
                let other = judged
                    .iter()
                    .find(|other| {
                        (other.from == folder.from || other.to == folder.from) && other.row.names(item.kind, &item.id)
                    })
                    .map(|other| (other.from == folder.from, &other.verdict));
                match other {
                    Some((true, Verdict::Done)) => {}
                    Some((_, Verdict::Waits | Verdict::Blocked(_) | Verdict::Differs | Verdict::Undo)) => waits = true,
                    Some((true, Verdict::Refused { code, .. } | Verdict::Stays(Some(code)))) => {
                        stays = Some(Some(code.clone()));
                    }
                    _ => stays = Some(stays.flatten()),
                }
            }
            if waits {
                changed = Some((index, Verdict::Waits));
            } else if let Some(code) = stays {
                changed = Some((index, Verdict::Stays(code)));
            }
            if changed.is_some() {
                break;
            }
        }
        let Some((index, verdict)) = changed else { return };
        judged[index].verdict = verdict;
    }
}

impl ServiceSync {
    // Never fails for one move: what could not be ended now is ended after a later pass.
    pub(super) async fn settle_moves(&self, session: &Session, pulled: &[ScopeName]) -> Result<(), SyncError> {
        self.drop_outlived_notices().await?;
        let mut tries = 0;
        loop {
            tries += 1;
            if self.live_rows().await?.is_empty() {
                return Ok(());
            }
            self.team_commit_check()?;
            self.finish_saves().await?;
            let judged = self.judge(session.body.as_ref(), Some(pulled)).await?;
            match self.end_judged(&judged).await {
                Err(error) if store_changed(&error) && tries < TRIES => {}
                done => return done,
            }
        }
    }

    // Why a move ended says nothing once the item it kept is gone from its source.
    async fn drop_outlived_notices(&self) -> Result<(), SyncError> {
        let mut over = Vec::new();
        for row in self.move_rows().await?.into_iter().filter(|row| row.ended.is_some()) {
            let Some(from) = place(row.from.as_deref()) else {
                continue;
            };
            if placed::find(&self.placed_in(from).await?, row.kind, &row.id).is_none() {
                over.push(row);
            }
        }
        self.update_ledger(Ledger {
            over,
            ..Ledger::default()
        })
        .await
    }

    // `pulled` names the teams whose pull ended in this pass; None reads what the last pulls left.
    pub(super) async fn judge(
        &self,
        body: Option<&ScopesBody>,
        pulled: Option<&[ScopeName]>,
    ) -> Result<Vec<Judged>, SyncError> {
        let mut readings: HashMap<LibraryPlace, Reading> = HashMap::new();
        let mut judged = Vec::new();
        for row in self.live_rows().await? {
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
            let key = named(row.kind, &row.id);
            let from_copy = placed::find(&source.items, row.kind, &row.id).cloned();
            let is_new = !target.based.contains(&key);
            let mut one = Judged {
                from,
                to,
                has_source: from_copy.is_some() && source.reach != Reach::Lost,
                source: from_copy,
                target: placed::find(&target.items, row.kind, &row.id).cloned(),
                source_read: !matches!(source.reach, Reach::Lost | Reach::Unread) && source.hidden.is_none(),
                in_doubt: is_new
                    && target.reach != Reach::Lost
                    && !target.refused.contains_key(&key)
                    && (target.unanswered || target.reach == Reach::Unread),
                target_hidden: target.hidden.is_some(),
                removable: !target.asked.contains(&key)
                    && (to == LibraryPlace::Personal
                        || is_new
                        || (target.reach == Reach::Writes && !target.pull_only && target.hidden.is_none())),
                verdict: Verdict::Waits,
                row,
            };
            one.verdict = if one.row.undone {
                target.taken_back(source, &one)
            } else {
                source.settle(&one, target.target(to, &one.row))
            };
            judged.push(one);
        }
        let contents = readings
            .into_iter()
            .map(|(place, reading)| (place, reading.items))
            .collect();
        settle_folders(&mut judged, &contents);
        Ok(judged)
    }

    pub(super) async fn reading(
        &self,
        place: LibraryPlace,
        body: Option<&ScopesBody>,
        pulled: Option<&[ScopeName]>,
    ) -> Result<Reading, SyncError> {
        let scope = scope_of(place);
        let is_team = place != LibraryPlace::Personal;
        if let Some(carrier) = self.carrier().filter(|_| !is_team) {
            return self.carried_reading(carrier).await;
        }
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
        let hidden = match place {
            LibraryPlace::Team(team) if self.team_hidden(scope).await? => {
                Some(self.hidden_problem(team, self.problem(scope)).await?)
            }
            _ => None,
        };
        let pull_only = body
            .and_then(|body| body.scopes.iter().find(|info| info.scope == scope))
            .is_some_and(|info| is_team && !info.writable);
        let mut reading = Reading {
            hidden,
            pull_only,
            asked: self.asked_in(scope).await?,
            unsent: if is_team {
                self.team_diff(scope).await?
            } else {
                Vec::new()
            },
            own: (!is_team).then(|| own(body, pulled)),
            held_up: self.held_up(place, body).await?,
            unanswered: !pulled.is_some_and(|pulled| pulled.contains(&scope))
                && begin(&self.state).await?.get(&RowKey::Outbox(scope)).await?.is_some(),
            ..Reading::new(reach, self.placed_in(place).await?)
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
            let cut_short = if is_team {
                Vec::new()
            } else {
                self.removals_cut_short(record).await?
            };
            reading.deleted.extend(
                bases
                    .iter()
                    .filter(|base| !live(base))
                    .chain(&cut_short)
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
            if !is_team && self.categories().syncs(record) && !kind_off(policies, scope, record) {
                reading.syncs(kind, &bases);
            }
        }
        Ok(reading)
    }

    // My Queries while TablePro Sync leaves them out. A pass of iCloud writes them too, so what it said counts only while
    // it stands after they were read.
    async fn carried_reading(&self, carrier: &QueryCarrier) -> Result<Reading, SyncError> {
        carrier.wait_for_word();
        let word = carrier.word();
        let mut reading = Reading::new(Reach::Writes, self.placed_in(LibraryPlace::Personal).await?);
        reading.asked = self.asked_in(ScopeName::Personal).await?;
        let mut based = Vec::new();
        for kind in [TeamLibraryKind::Folder, TeamLibraryKind::Query] {
            if let Some(record) = personal_kind(kind) {
                based.push((kind, record, self.carried_bases(record).await?.unwrap_or_default()));
            }
        }
        let Some(word) = word.filter(|word| carrier.still_says(word)) else {
            reading.unsaid = Some(carrier.missing());
            return Ok(reading);
        };
        for (kind, record, bases) in based {
            reading.based.extend(
                bases
                    .iter()
                    .filter(|base| base.deleted.is_none())
                    .map(|base| named(kind, &base.key.record_id)),
            );
            if word.kinds.contains(&record) {
                reading.syncs(kind, &bases);
            } else {
                // One saved again since goes once TablePro Sync is on, as one that is agreed does.
                let cut_short = self.removals_cut_short(record).await?;
                reading
                    .based
                    .extend(cut_short.iter().map(|base| named(kind, &base.key.record_id)));
            }
            let of_kind = |key: &&RecordKey| key.kind.known() == Some(record);
            let unsure = word.unsure.iter().filter(of_kind);
            reading.held.extend(unsure.map(|key| named(kind, &key.record_id)));
            // Saved again since, it is in the bases too, until the next fetch.
            let deleted = word.deleted.iter().filter(of_kind);
            let deleted = deleted.map(|key| named(kind, &key.record_id));
            reading
                .deleted
                .extend(deleted.filter(|key| !reading.based.contains(key)));
            // What TablePro Sync deleted here before the person turned it off. An iCloud file from before a move to it can
            // still name the query, and says nothing newer.
            let tombstones = bases.iter().filter(|base| base.deleted.is_some());
            reading
                .deleted
                .extend(tombstones.map(|base| named(kind, &base.key.record_id)));
        }
        reading.word = Some(word);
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
            None => match self.scope_row(scope).await? {
                Some(row) if !listed(&row) => return Ok(Reach::Lost),
                row => row.and_then(|row| row.role),
            },
        };
        if pulled.is_some_and(|pulled| !pulled.contains(&scope)) || !self.team_pulled(scope).await? {
            return Ok(Reach::Unread);
        }
        Ok(if writes(role) { Reach::Writes } else { Reach::Reads })
    }

    async fn end_judged(&self, judged: &[Judged]) -> Result<(), SyncError> {
        self.end_refused(judged).await?;
        self.end_taken_back(judged).await?;
        let mut places: Vec<LibraryPlace> = Vec::new();
        for judged in judged.iter().filter(|judged| judged.verdict == Verdict::Done) {
            if !places.contains(&judged.from) {
                places.push(judged.from);
            }
        }
        for place in places {
            let done: Vec<&Judged> = judged
                .iter()
                .filter(|judged| judged.from == place && judged.verdict == Verdict::Done)
                .collect();
            let gone: Vec<(&Placed, LibraryPlace)> = done
                .iter()
                .filter_map(|judged| Some((judged.source.as_ref()?, judged.to)))
                .collect();
            let over = Ledger {
                over: done.iter().map(|judged| judged.row.clone()).collect(),
                ..Ledger::default()
            };
            self.remove(place, &gone, over).await?;
        }
        let over = judged
            .iter()
            .filter(|judged| matches!(judged.verdict, Verdict::Over | Verdict::Stays(None)))
            .map(|judged| judged.row.clone())
            .collect();
        self.update_ledger(Ledger {
            over,
            ..Ledger::default()
        })
        .await
    }

    // The queries first. A folder that still holds something waits while any move is being taken back, and is the
    // team's own after that.
    async fn end_taken_back(&self, judged: &[Judged]) -> Result<(), SyncError> {
        let ends = |judged: &&Judged| judged.verdict == Verdict::Undo;
        let (queries, mut folders): (Vec<&Judged>, Vec<&Judged>) = judged
            .iter()
            .filter(ends)
            .partition(|judged| judged.row.kind == TeamLibraryKind::Query);
        // Each folder is behind the one it is in.
        folders.reverse();
        let waits = judged.iter().any(|judged| judged.row.undone && !ends(&judged));
        for judged in queries.into_iter().chain(folders) {
            if self.holds_nothing(judged.to, judged.target.as_ref()).await? {
                self.take_back(judged, Ledger::over(&judged.row)).await?;
            } else if !waits {
                self.update_ledger(Ledger::over(&judged.row)).await?;
            }
        }
        Ok(())
    }

    // The queries first, then each folder once it is empty.
    async fn end_refused(&self, judged: &[Judged]) -> Result<(), SyncError> {
        let mut refused: Vec<(&Judged, &String, bool)> = judged
            .iter()
            .filter_map(|judged| match &judged.verdict {
                Verdict::Refused { code, keeps } => Some((judged, code, *keeps)),
                Verdict::Stays(Some(code)) => Some((judged, code, false)),
                _ => None,
            })
            .collect();
        loop {
            let mut left = Vec::new();
            let before = refused.len();
            for (judged, code, keeps) in refused {
                let ended = Ledger {
                    ended: vec![(judged.row.clone(), code.clone())],
                    ..Ledger::default()
                };
                if !keeps && judged.can_take_back() {
                    if self.holds_nothing(judged.to, judged.target.as_ref()).await? {
                        self.take_back(judged, ended).await?;
                    } else {
                        left.push((judged, code, keeps));
                    }
                } else {
                    self.update_ledger(ended).await?;
                }
            }
            if left.is_empty() {
                return Ok(());
            }
            refused = left;
            if refused.len() == before {
                break;
            }
        }
        let ended = refused
            .into_iter()
            .map(|(judged, code, _)| (judged.row.clone(), code.clone()))
            .collect();
        self.update_ledger(Ledger {
            ended,
            ..Ledger::default()
        })
        .await
    }

    pub(super) async fn holds_nothing(&self, place: LibraryPlace, item: Option<&Placed>) -> Result<bool, SyncError> {
        let Some(folder) = item.filter(|item| item.kind == TeamLibraryKind::Folder) else {
            return Ok(true);
        };
        let held = self.placed_in(place).await?;
        Ok(inside(&held, &folder.id).next().is_none())
    }

    // Only once `can_take_back` said so. A copy that never went up goes from the store alone, which needs no plan, key or
    // role.
    pub(super) async fn take_back(&self, judged: &Judged, ledger: Ledger) -> Result<(), SyncError> {
        let Some(target) = &judged.target else {
            return self.update_ledger(ledger).await;
        };
        if judged.in_doubt {
            return self.take_back_unsure(judged, target).await;
        }
        let scope = scope_of(judged.to);
        let sent = judged.to == LibraryPlace::Personal
            || self
                .bases_in(scope, kind_of(target.kind))
                .await?
                .iter()
                .any(|base| base.deleted.is_none() && library_ids_match(&base.key.record_id, &target.id));
        if sent {
            return self.remove(judged.to, &[(target, judged.from)], ledger).await;
        }
        let save = TeamLibrarySave {
            removed_items: vec![(target.kind, target.id.clone())],
            ..TeamLibrarySave::default()
        };
        let team = scope.wire();
        self.check_stop()?;
        self.store_write(move |store| store.save_with_ledger_blocking(&team, save, |held| ledger.write(held)))
            .await?;
        self.forget_refusal(scope, kind_of(target.kind), &target.id).await
    }

    // The copy goes from here, and the row waits for the pull that says whether it has to go from the target too.
    async fn take_back_unsure(&self, judged: &Judged, target: &Placed) -> Result<(), SyncError> {
        let undone = TeamLibraryMove {
            undone: true,
            ..judged.row.clone()
        };
        let ledger = Ledger {
            changed: vec![(judged.row.clone(), undone)],
            ..Ledger::default()
        };
        if judged.to == LibraryPlace::Personal {
            self.update_ledger(ledger).await?;
            return self.remove_personal(&[target]).await;
        }
        let save = TeamLibrarySave {
            removed_items: vec![(target.kind, target.id.clone())],
            ..TeamLibrarySave::default()
        };
        let team = scope_of(judged.to).wire();
        self.check_stop()?;
        self.store_write(move |store| store.save_with_ledger_blocking(&team, save, |held| ledger.write(held)))
            .await
    }

    // Each item goes from `place` because the place beside it has it.
    async fn remove(
        &self,
        place: LibraryPlace,
        gone: &[(&Placed, LibraryPlace)],
        ledger: Ledger,
    ) -> Result<(), SyncError> {
        let departed = Self::departing(place, gone);
        let items: Vec<&Placed> = gone.iter().map(|(item, _)| *item).collect();
        self.journal.pass_soon(PassReason::Person);
        if place == LibraryPlace::Personal {
            // Another file, so what goes is written down before it does.
            self.update_ledger(Ledger {
                departed,
                ..Ledger::default()
            })
            .await?;
            self.remove_personal(&items).await?;
            return self.update_ledger(ledger).await;
        }
        let planned: Vec<Planned> = items
            .iter()
            .map(|item| Planned::Delete {
                kind: item.kind,
                id: item.id.clone(),
            })
            .collect();
        let read = self.policy_read().await?;
        let ledger = Ledger { departed, ..ledger };
        self.write_planned(scope_of(place), &planned, &EnvelopeWrites::default(), ledger, &read)
            .await
    }

    // The app writes My Queries without the session lock, so each is read again right before it goes: one that changed,
    // or a folder something was put in, is judged again.
    pub(super) async fn remove_personal(&self, gone: &[&Placed]) -> Result<(), SyncError> {
        let held = self.placed_in(LibraryPlace::Personal).await?;
        let goes = |item: &Placed| gone.iter().any(|gone| gone.is(item.kind, &item.id));
        let changed = gone.iter().any(|gone| {
            placed::find(&held, gone.kind, &gone.id).is_some_and(|now| now.whole() != gone.whole())
                || (gone.kind == TeamLibraryKind::Folder && inside(&held, &gone.id).any(|item| !goes(item)))
        });
        if changed {
            return Err(AdapterError::Store {
                store: "saved_queries".to_owned(),
                detail: "a saved query changed since the move read it".to_owned(),
            }
            .into());
        }
        for kind in [TeamLibraryKind::Query, TeamLibraryKind::Folder] {
            let changes = gone
                .iter()
                .filter(|item| item.kind == kind && placed::find(&held, kind, &item.id).is_some())
                .map(|item| LocalChange::Delete {
                    record_id: item.id.clone(),
                })
                .collect();
            self.write_personal(kind, changes).await?;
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
