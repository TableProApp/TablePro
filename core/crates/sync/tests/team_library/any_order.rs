// Moves, edits, publishes, undo, answers, refusals, lost keys, a second device and a death between two files, in any
// order (0157). No text a person wrote disappears from every place unless they picked another over it. Once everything
// is let go, each query is readable here, is sent or reported, and is nowhere it was taken back from.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_sync::api::control::SyncControl;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::{Row, RowRange, Table};
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryMove, QueryMoveAnswer, QueryMoveKeep, QueryMoveState, QueryMoveStatus, TeamEdit,
    TeamLibraryControl, TeamPublish, TeamQuery,
};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;
use tokio::task::JoinSet;

use crate::harness::account;
use crate::moves::{
    FOLDER, MINE, QUERY, carry_pushes, moves, moving, other_team, ours, personal_folder, personal_query, plant, save,
    sql_in,
};
use crate::support::{Mac, folder, lower, query, team, team_server, uuid};

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> Option<T> {
        let sides = u64::try_from(from.len()).ok().filter(|sides| *sides > 0)?;
        from.get(usize::try_from(self.roll(sides)).ok()?).cloned()
    }

    fn team(&mut self) -> TeamId {
        if self.roll(2) == 0 { team() } else { other_team() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Move,
    Undo,
    Answer,
    Dismiss,
    EditMine,
    EditTheirs,
    EditInPlace,
    Deleted,
    HoldPushes,
    Limit,
    LoseRole,
    LoseKey,
    Lapse,
    LoseAnswer,
    Cut,
    Release,
    Pass,
    Restart,
    Publish,
    MiniMove,
    MiniPass,
}

const HOLDS: [Action; 9] = [
    Action::HoldPushes,
    Action::HoldPushes,
    Action::Limit,
    Action::LoseAnswer,
    Action::LoseAnswer,
    Action::LoseRole,
    Action::LoseKey,
    Action::Lapse,
    Action::Cut,
];

const ENDS: [Action; 4] = [Action::Undo, Action::Answer, Action::Answer, Action::Dismiss];

const MEANWHILE: [Action; 29] = [
    Action::EditMine,
    Action::EditMine,
    Action::EditTheirs,
    Action::EditTheirs,
    Action::EditInPlace,
    Action::EditInPlace,
    Action::EditInPlace,
    Action::Undo,
    Action::Undo,
    Action::Answer,
    Action::Answer,
    Action::Answer,
    Action::Dismiss,
    Action::Deleted,
    Action::Deleted,
    Action::Deleted,
    Action::Deleted,
    Action::LoseKey,
    Action::LoseKey,
    Action::LoseKey,
    Action::LoseKey,
    Action::Move,
    Action::Pass,
    Action::Pass,
    Action::Restart,
    Action::Publish,
    Action::Publish,
    Action::MiniMove,
    Action::MiniPass,
];

const QUERIES: std::ops::Range<u128> = 3..6;
// Its connection is in the team and not on this person's list, so its copy in My Queries never syncs.
const LINKED: u128 = 5;
const CONNECTION: u128 = 8;

// Something holds a move back, the moved query changes meanwhile, and the hold goes. Even odds for every action would
// almost never line that up.
fn round(dice: &mut Dice) -> Vec<Action> {
    let mut round: Vec<Action> = dice.pick(&HOLDS).into_iter().collect();
    round.push(Action::Move);
    if dice.roll(3) == 0 {
        round.extend(dice.pick(&ENDS));
    }
    for _ in 0..dice.roll(4) {
        let action = dice.pick(&MEANWHILE);
        round.extend(action);
        // The person looks at the moves once a copy went out of sight.
        if matches!(action, Some(Action::LoseKey | Action::Deleted)) {
            round.extend(dice.pick(&ENDS));
        }
    }
    if dice.roll(4) > 0 {
        round.push(Action::Release);
    }
    round.push(Action::Pass);
    round
}

fn places() -> [LibraryPlace; 3] {
    [MINE, ours(), LibraryPlace::Team(other_team())]
}

fn at(status: &QueryMoveStatus) -> impl Fn(u128) -> bool {
    let item = status.item.clone();
    move |n| item.kind == QUERY && item.id.to_lowercase() == lower(n)
}

// What an edit added to a query's text, so a mark missing everywhere is an edit someone lost. One written in a team also
// names the copy it is in.
type Mark = (String, Option<(TeamId, u128)>);

struct World {
    server: Arc<FakeServer>,
    dir: tempfile::TempDir,
    mac: Mac,
    mini: Mac,
    cut: Arc<AtomicBool>,
    dice: Dice,
    marks: Vec<Mark>,
    // Each place a query was taken back from.
    taken_back: BTreeSet<(u128, usize)>,
    // What the person was told of: a copy kept in both places, or a notice they read.
    dismissed: BTreeSet<u128>,
    finished: u32,
    keys_lost: bool,
}

fn index(place: LibraryPlace) -> usize {
    places().iter().position(|held| *held == place).unwrap()
}

impl World {
    async fn new(seed: u64) -> Self {
        let server = team_server(Role::Editor);
        server.add_team(other_team(), &[(account(), Role::Editor)]);
        let mut linked = json!({"name": "Q5", "query": "mark5;", "sort_order": 0});
        linked["connection_client_id"] = json!(lower(CONNECTION));
        plant(&server, team(), Kind::LibraryQuery, LINKED, linked);
        let dir = tempfile::tempdir().unwrap();
        let (mac, cut) = Mac::cut_between_files(&server, "dev_mac", dir.path()).await;
        let held = (3..5).map(|n| personal_query(n, &format!("Q{n}"), &format!("mark{n};"), Some(1)));
        save(&mac, vec![personal_folder(1, "Reports", None)], held.collect()).await;
        mac.device.sync().await;
        let mini = Mac::new(&server, "dev_mini", dir.path()).await;
        mini.device.sync().await;
        Self {
            server,
            dir,
            mac,
            mini,
            cut,
            dice: Dice(seed),
            marks: QUERIES.map(|n| (format!("mark{n};"), None)).collect(),
            taken_back: BTreeSet::new(),
            dismissed: BTreeSet::new(),
            finished: 0,
            keys_lost: false,
        }
    }

    // The text of each copy on this device, whether or not the account opens the team now.
    async fn copies(mac: &Mac, n: u128) -> Vec<(LibraryPlace, String)> {
        let mine = mac.saved.saved_queries().contents().await.unwrap().queries;
        let mut out: Vec<(LibraryPlace, String)> = mine
            .into_iter()
            .filter(|query| query.id == uuid(n))
            .map(|query| (MINE, query.query))
            .collect();
        for place in places() {
            let LibraryPlace::Team(team) = place else { continue };
            let held = mac.store.team_blocking(&ScopeName::Team(team).wire()).unwrap();
            let items = held.map(|held| held.items).unwrap_or_default();
            let named = items.iter().find(|item| item.kind == QUERY && item.id == lower(n));
            out.extend(named.map(|item| (place, item.fields["query"].as_str().unwrap_or_default().to_owned())));
        }
        out
    }

    // Shown to the person: in My Queries, in a team this account opens, or in a question.
    async fn readable(&self, n: u128) -> bool {
        let mine = self.mac.saved.saved_queries().contents().await.unwrap().queries;
        let teams = self.mac.device.sync.team_library().await.unwrap();
        let open = self.mac.device.sync.conflicts().await.unwrap();
        mine.iter().any(|query| query.id == uuid(n))
            || teams
                .iter()
                .flat_map(|team| &team.items)
                .any(|held| held.item.id == lower(n))
            || open.iter().any(|row| row.key.record_id == lower(n))
    }

    async fn move_one(&mut self, n: u128, by_mini: bool) {
        let held = Self::copies(&self.mac, n).await;
        let held: Vec<LibraryPlace> = held.into_iter().map(|(place, _)| place).collect();
        let named = if self.dice.roll(4) == 0 {
            (FOLDER, 1)
        } else {
            (QUERY, n)
        };
        let (Some(from), Some(to)) = (self.dice.pick(&held), self.dice.pick(&places())) else {
            return;
        };
        let (mac, other) = if by_mini {
            (&self.mini, &self.mac)
        } else {
            (&self.mac, &self.mini)
        };
        // Two devices that move one query at once can each delete the copy the other counts on (#5787).
        if other
            .store
            .moves_blocking()
            .unwrap()
            .iter()
            .any(|row| row.ended.is_none())
        {
            return;
        }
        for n in QUERIES.filter(|n| named.0 == FOLDER || *n == named.1) {
            let has = |copies: Vec<(LibraryPlace, String)>| copies.iter().any(|(place, _)| *place == to);
            let sent = matches!(to, LibraryPlace::Team(team) if sql_in(&self.server, team, n).is_some());
            if (sent || has(Self::copies(mac, n).await)) && !has(Self::copies(other, n).await) {
                return;
            }
        }
        if named.0 == FOLDER {
            self.taken_back.retain(|(_, place)| *place != index(to));
        } else {
            self.taken_back.remove(&(n, index(to)));
        }
        let done = mac.device.sync.move_queries(moving(from, to, &[named])).await;
        if let Ok(moved) = done {
            self.finished += moved.moved;
            let kept = |n: &u128| moved.kept_both.iter().any(|item| item.id == lower(*n));
            self.dismissed.extend(QUERIES.filter(kept));
        }
    }

    async fn a_move(&mut self) -> Option<QueryMoveStatus> {
        let open = moves(&self.mac).await;
        self.dice.pick(&open)
    }

    fn took_back(&mut self, status: &QueryMoveStatus) {
        let is = at(status);
        self.taken_back
            .extend(QUERIES.filter(|n| is(*n)).map(|n| (n, index(status.to))));
    }

    async fn undo_one(&mut self) {
        let Some(open) = self.a_move().await else { return };
        let back = QueryMove {
            items: vec![open.item.clone()],
            ..moving(open.to, open.from, &[])
        };
        // Ended by the first pass of the call, this is a new move of the query the other way.
        self.taken_back
            .retain(|(n, place)| !(at(&open)(*n) && *place == index(open.from)));
        if let Ok(done) = self.mac.device.sync.move_queries(back).await {
            if !done.kept_both.is_empty() {
                self.told(&open);
            } else if done.moved > 0 {
                self.took_back(&open);
                // Back where it never syncs from, as the person asked.
                if open.from == MINE && at(&open)(LINKED) {
                    self.dismissed.insert(LINKED);
                }
            }
        }
    }

    // Told that a copy stays in both places, or that a move ended, so an undo owes nothing more.
    fn told(&mut self, status: &QueryMoveStatus) {
        let is = at(status);
        self.taken_back
            .retain(|(n, place)| !(is(*n) && *place == index(status.to)));
        self.dismissed.extend(QUERIES.filter(|n| is(*n)));
    }

    async fn read_notices(&mut self) {
        for status in moves(&self.mac).await {
            if matches!(status.state, QueryMoveState::Refused { kept_both: true, .. }) {
                self.told(&status);
            }
        }
    }

    // The text the person gives up goes from the marks.
    fn picked(&mut self, kept: &str, dropped: &str) {
        self.marks
            .retain(|(mark, _)| kept.contains(mark.as_str()) || !dropped.contains(mark.as_str()));
    }

    async fn answer(&mut self, open: &QueryMoveStatus, keep: QueryMoveKeep) {
        let (seen, texts) = match &open.state {
            QueryMoveState::Differs { source, target, .. } => {
                let seen = tablepro_sync::api::team_library::QueryMoveSeen {
                    source: source.digest.clone(),
                    target: target.digest.clone(),
                };
                (Some(seen), Some((source.query.clone(), target.query.clone())))
            }
            _ => (None, None),
        };
        let answer = QueryMoveAnswer {
            item: open.item.clone(),
            from: open.from,
            to: open.to,
            seen,
            keep,
        };
        let done = self.mac.device.sync.answer_query_move(answer).await;
        match (done, keep) {
            (Ok(false), QueryMoveKeep::Source) => {
                self.took_back(open);
                if let Some((source, target)) = texts {
                    self.picked(&source, &target);
                }
            }
            (Ok(_), QueryMoveKeep::Target) => {
                if let Some((source, target)) = texts {
                    self.picked(&target, &source);
                }
            }
            (Ok(true), QueryMoveKeep::Source) => self.told(open),
            _ => {}
        }
    }

    async fn dismiss(&mut self, open: &QueryMoveStatus) {
        self.mac
            .device
            .sync
            .dismiss_query_move(open.item.clone(), open.from, open.to)
            .await
            .unwrap();
        self.told(open);
        self.taken_back.retain(|(n, _)| !at(open)(*n));
    }

    async fn edit_mine(&mut self, n: u128, mark: String) {
        let store = self.mac.saved.saved_queries();
        let held = store.contents().await.unwrap();
        if let Some(query) = held.queries.iter().find(|query| query.id == uuid(n)) {
            let sql = format!("{}{mark}", query.query);
            store.set_query(uuid(n), &sql).await.unwrap();
            self.marks.push((mark, None));
        }
    }

    fn edit_theirs(&mut self, n: u128, mark: String) {
        let team = self.dice.team();
        let owner = ScopeOwner::Team(team);
        if let Some(sql) = sql_in(&self.server, team, n)
            && let Some(mut fields) = self
                .server
                .stored(owner, "library_query", &lower(n))
                .and_then(|row| row.fields)
        {
            fields["query"] = json!(format!("{sql}{mark}"));
            plant(&self.server, team, Kind::LibraryQuery, n, fields);
            self.marks.push((mark, Some((team, n))));
        }
    }

    async fn edit_in_place(&mut self, n: u128, mark: String) {
        let into = self.dice.team();
        let held = self.mac.store.team_blocking(&ScopeName::Team(into).wire()).unwrap();
        let items = held.map(|held| held.items).unwrap_or_default();
        let Some(held) = items.iter().find(|item| item.kind == QUERY && item.id == lower(n)) else {
            return;
        };
        let opened = as_team_query(n, &held.fields);
        let edited = TeamQuery {
            query: format!("{}{mark}", opened.query),
            ..opened.clone()
        };
        let edit = TeamEdit {
            opened: Some(opened),
            edited,
        };
        // A save that met a dead state file still has the text, so what the stores say decides.
        let _ = self
            .mac
            .device
            .sync
            .save_team_queries(into, Vec::new(), vec![edit])
            .await;
        if self.texts().await.contains(mark.as_str()) {
            self.marks.push((mark, Some((into, n))));
        }
    }

    // A teammate deletes the team's copy while My Queries has one too, and this device hears of it. An answer given before
    // that takes back the copy in My Queries, as if the move had never begun.
    async fn deleted(&mut self, n: u128) {
        let held: Vec<TeamId> = [team(), other_team()]
            .into_iter()
            .filter(|team| sql_in(&self.server, *team, n).is_some())
            .collect();
        let Some(team) = self.dice.pick(&held) else { return };
        let open = self.mac.device.sync.team_library().await.unwrap();
        if !open.iter().any(|held| held.team == team) {
            return;
        }
        let copies = Self::copies(&self.mac, n).await;
        let mine = copies.iter().find(|(place, _)| *place == MINE);
        // Gone from the other device's My Queries, the team's copy is the moved one, and deleting that deletes the query.
        let other = Self::copies(&self.mini, n).await;
        if n != LINKED && !other.iter().any(|(place, _)| *place == MINE) {
            return;
        }
        if let (Some((_, mine)), Some(theirs)) = (mine, sql_in(&self.server, team, n)) {
            let mine = mine.clone();
            self.server
                .delete_as_user(ScopeOwner::Team(team), "library_query", &lower(n));
            self.picked(&mine, &theirs);
            for _ in 0..2 {
                let _ = self.mac.device.pass().await;
            }
        }
    }

    async fn publish_everything(&mut self) {
        let into = self.dice.team();
        let held = self.mac.saved.saved_queries().contents().await.unwrap();
        let folders = held.folders.iter().map(|_| folder(1, "Reports", None)).collect();
        let queries: Vec<TeamQuery> = held
            .queries
            .iter()
            .map(|held| TeamQuery {
                query: held.query.clone(),
                folder: held.folder_id,
                connection: held.connection_id,
                ..query(held.id.as_u128(), &held.name, None)
            })
            .collect();
        let sync = &self.mac.device.sync;
        let done = sync.publish_team_saved_queries(into, folders, queries.clone()).await;
        // This call sends its whole copy of a query that is not moving, over the team's.
        let left: Vec<String> = match &done {
            Ok(TeamPublish { left_out, .. }) => left_out.iter().map(|item| item.id.to_lowercase()).collect(),
            Err(_) => Vec::new(),
        };
        let sent = |n: u128| queries.iter().any(|query| query.id == uuid(n)) && !left.contains(&lower(n));
        self.marks
            .retain(|(_, by)| by.is_none_or(|(team, n)| team != into || !sent(n)));
        self.taken_back
            .retain(|(n, place)| *place != index(LibraryPlace::Team(into)) || !sent(*n));
        // A question holds the copy back from the store.
        if done.as_ref().is_ok_and(|done| done.conflicts == 0) {
            for sent in queries
                .iter()
                .filter(|query| !left.contains(&lower(query.id.as_u128())))
            {
                let n = sent.id.as_u128();
                // Deleted there by this device, whose own deletion was never answered: the same text again is no edit.
                let into_owner = ScopeOwner::Team(into);
                let row = self.server.stored(into_owner, "library_query", &lower(n));
                if row.is_some_and(|row| row.deleted.is_some()) {
                    continue;
                }
                let copies = Self::copies(&self.mac, n).await;
                let there = copies
                    .iter()
                    .any(|(place, sql)| *place == LibraryPlace::Team(into) && *sql == sent.query);
                assert!(there, "Q{n} was neither published nor named into {into:?}: {done:?}");
            }
        }
    }

    // In My Queries, on the server, in the stores here, or in a question.
    async fn texts(&self) -> String {
        let mut all: Vec<String> = Vec::new();
        for team in [team(), other_team()] {
            all.extend(QUERIES.filter_map(|n| sql_in(&self.server, team, n)));
        }
        for mac in [&self.mac, &self.mini] {
            for n in QUERIES {
                all.extend(Self::copies(mac, n).await.into_iter().map(|(_, sql)| sql));
            }
            // The app lists no question of a team whose key is lost, so the state file answers.
            for team in [team(), other_team()] {
                let range = RowRange::Scope(Table::Conflicts, ScopeName::Team(team));
                let rows = mac.device.state.begin().await.unwrap().scan(&range).await.unwrap();
                for row in rows {
                    let Row::Conflict(row) = row else { continue };
                    all.extend(
                        [row.mine, row.theirs]
                            .into_iter()
                            .flatten()
                            .map(|side| side.to_string()),
                    );
                }
            }
            let locals = mac.store.locals_blocking().unwrap();
            let asked = locals.iter().flat_map(|local| &local.questions);
            all.extend(asked.filter_map(|question| question.mine.as_ref().map(ToString::to_string)));
        }
        all.join("\n")
    }

    fn lose_keys(&mut self, lost: bool) {
        self.keys_lost = lost;
        for mac in [&self.mac, &self.mini] {
            *mac.device.keys.team_opens.lock().unwrap() = Some(!lost);
        }
    }

    async fn hold(&mut self, action: Action) {
        match action {
            Action::HoldPushes => carry_pushes(&self.mac, 0),
            Action::Limit => self.server.limit_items(team(), Some(0)),
            Action::LoseRole => {
                self.server.set_role(other_team(), account(), None);
                // What an unread answer left there is out of reach.
                let gone = index(LibraryPlace::Team(other_team()));
                self.taken_back.retain(|(_, place)| *place != gone);
            }
            Action::LoseKey => {
                self.server.set_sealed_library(true);
                self.server.set_library(team(), Some(LibraryState::Sealed));
                self.lose_keys(true);
                let _ = self.mac.device.pass().await;
            }
            Action::Lapse => self.server.set_lapsed(true),
            Action::LoseAnswer => self.mac.device.wire.lose_next_answer(),
            Action::Cut => self.cut.store(true, Ordering::SeqCst),
            _ => {
                carry_pushes(&self.mac, usize::MAX);
                self.mac.device.wire.lose_next_answer.store(false, Ordering::SeqCst);
                self.server.limit_items(team(), None);
                self.server.set_role(other_team(), account(), Some(Role::Editor));
                self.server.set_library(team(), None);
                self.server.set_sealed_library(false);
                self.server.set_lapsed(false);
                self.lose_keys(false);
                self.cut.store(false, Ordering::SeqCst);
            }
        }
    }

    async fn step(&mut self, action: Action, n: u128, mark: String) {
        match action {
            Action::Move => self.move_one(n, false).await,
            Action::MiniMove => self.move_one(n, true).await,
            Action::Undo => self.undo_one().await,
            Action::Answer | Action::Dismiss => {
                let Some(open) = self.a_move().await else { return };
                let n = QUERIES.into_iter().find(|n| at(&open)(*n));
                let before = match n {
                    Some(n) => self.readable(n).await,
                    None => false,
                };
                if action == Action::Dismiss {
                    self.dismiss(&open).await;
                } else if matches!(open.state, QueryMoveState::Differs { .. }) && self.dice.roll(2) == 0 {
                    self.answer(&open, QueryMoveKeep::Target).await;
                } else {
                    self.answer(&open, QueryMoveKeep::Source).await;
                }
                if let Some(n) = n.filter(|_| before) {
                    assert!(
                        self.readable(n).await,
                        "Q{n} shows nowhere after {action:?} of {open:?}"
                    );
                }
            }
            Action::EditMine => self.edit_mine(n, mark).await,
            Action::EditTheirs => self.edit_theirs(n, mark),
            Action::EditInPlace => self.edit_in_place(n, mark).await,
            Action::Deleted => self.deleted(n).await,
            Action::Publish => self.publish_everything().await,
            Action::Pass => {
                let _ = self.mac.device.pass().await;
            }
            Action::MiniPass => {
                let _ = self.mini.device.pass().await;
            }
            hold => self.hold(hold).await,
        }
    }

    async fn restart(mut self) -> Self {
        self.cut.store(false, Ordering::SeqCst);
        self.mac = self.mac.reopen(&self.server, "dev_mac", self.dir.path()).await;
        self.lose_keys(self.keys_lost);
        self
    }

    async fn passes(&self) {
        for _ in 0..3 {
            self.mac.device.sync().await;
            self.mini.device.sync().await;
        }
    }

    async fn at_rest(&mut self, said: &str) {
        self.hold(Action::Release).await;
        self.passes().await;
        for n in QUERIES {
            let home = if n == LINKED { ours() } else { MINE };
            let copies = Self::copies(&self.mac, n).await;
            self.finished += u32::from(!copies.is_empty() && copies.iter().all(|(place, _)| *place != home));
        }
        let open = moves(&self.mac).await;
        let unsent = self.mac.device.sync.unsent_team_edits().await.unwrap();
        let asked = self.mac.device.sync.conflicts().await.unwrap();
        for n in QUERIES {
            assert!(self.readable(n).await, "Q{n} shows nowhere, {said}");
            let copies = Self::copies(&self.mac, n).await;
            let moving = open.iter().any(|status| at(status)(n));
            let told = moving
                || self.dismissed.contains(&n)
                || unsent.iter().any(|edit| edit.item.id == lower(n))
                || asked.iter().any(|row| row.key.record_id == lower(n));
            let elsewhere = Self::copies(&self.mini, n).await;
            for (place, sql) in &copies {
                let sent = match place {
                    LibraryPlace::Team(team) => sql_in(&self.server, *team, n).as_ref() == Some(sql),
                    LibraryPlace::Personal => elsewhere.contains(&(MINE, sql.clone())),
                };
                assert!(
                    sent || told,
                    "Q{n} in {place:?} is here alone and nobody says so, {said}"
                );
            }
            for place in places() {
                let back = self.taken_back.contains(&(n, index(place)));
                let there = copies.iter().any(|(held, _)| *held == place);
                // The last copy stays, whatever the person asked.
                let others = copies.len() > 1;
                assert!(
                    !(back && there && others && !moving),
                    "Q{n} is still in {place:?}, {said}"
                );
            }
        }
        for status in &open {
            if matches!(status.state, QueryMoveState::Refused { .. }) || !status.has_source {
                self.dismiss(status).await;
            } else {
                self.answer(status, QueryMoveKeep::Source).await;
            }
        }
        self.passes().await;
        let left = moves(&self.mac).await;
        assert!(left.is_empty(), "no way out of {left:?}, {said}");
        self.moves_again(said).await;
    }

    // Nothing the round left behind holds back a plain move.
    async fn moves_again(&mut self, said: &str) {
        let asked = self.mac.device.sync.conflicts().await.unwrap();
        for n in QUERIES {
            let copies = Self::copies(&self.mac, n).await;
            let free = [ours(), LibraryPlace::Team(other_team())]
                .into_iter()
                .find(|to| !copies.iter().any(|(place, _)| place == to));
            let (Some((from, _)), Some(to)) = (copies.first(), free) else {
                continue;
            };
            if asked.iter().any(|row| row.key.record_id == lower(n)) {
                continue;
            }
            let request = moving(*from, to, &[(QUERY, n)]);
            let done = self.mac.device.sync.move_queries(request).await.unwrap();
            assert_eq!(done.moved, 1, "Q{n} does not move from {from:?}: {done:?}, {said}");
            self.finished += 1;
        }
    }
}

fn as_team_query(n: u128, fields: &Value) -> TeamQuery {
    let text = |name: &str| fields[name].as_str().map(str::to_owned);
    let id = |name: &str| fields[name].as_str().and_then(|id| uuid::Uuid::parse_str(id).ok());
    TeamQuery {
        query: text("query").unwrap_or_default(),
        folder: id("folder_client_id"),
        connection: id("connection_client_id"),
        ..query(n, &text("name").unwrap_or_default(), None)
    }
}

async fn run_of(seed: u64) -> u32 {
    let mut world = World::new(seed).await;
    let mut done = Vec::new();
    for _ in 0..5 {
        let n = QUERIES.start + u128::from(world.dice.roll(3));
        for action in round(&mut world.dice) {
            done.push((action, n));
            let said = format!("seed {seed} after {done:?}");
            if action == Action::Restart {
                world = world.restart().await;
            } else {
                world.step(action, n, format!("s{};", done.len())).await;
            }
            world.read_notices().await;
            let texts = world.texts().await;
            let lost: Vec<&Mark> = world
                .marks
                .iter()
                .filter(|(mark, _)| !texts.contains(mark.as_str()))
                .collect();
            assert!(lost.is_empty(), "{said} lost {lost:?}\n{texts}");
        }
    }
    let said = format!("seed {seed} after {done:?}");
    world.at_rest(&said).await;
    world.finished
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_order_of_moves_edits_answers_and_failures_loses_a_text_or_hides_a_query() {
    let mut runs: JoinSet<(u64, u32)> = JoinSet::new();
    for seed in 0..60 {
        runs.spawn(async move { (seed, run_of(seed).await) });
    }
    while let Some(run) = runs.join_next().await {
        let (seed, finished) = run.unwrap();
        assert!(finished > 0, "no move finished with seed {seed}");
    }
}
