// Moves, edits, publishes, undo, answers, refusals, lost keys, two devices that act on the same queries, long stretches
// offline and a death between two files, in any order (0157). No text a person saved disappears from every place unless
// they picked another over it. Once everything is let go, each query is readable on both devices, is sent or reported,
// and is nowhere it was taken back from.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_storage::saved_queries::SavedQuery;
use tablepro_storage::{TeamLibraryDeparted, TeamLibraryItem};
use tablepro_sync::api::cloudkit::CloudKitFailure;
use tablepro_sync::api::control::SyncControl;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::{Row, RowRange, Standing, Table};
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryCopy, QueryMove, QueryMoveAnswer, QueryMoveKeep, QueryMoveSeen, QueryMoveState, QueryMoveStatus,
    TeamEdit, TeamLibraryControl, TeamPublish, TeamQuery,
};
use tablepro_sync_testing::service::ScopeOwner;
use tablepro_sync_testing::{FakeCloudKit, FakeServer};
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
    // The way back of the other device's move, or on to the third place.
    Counter,
    Undo,
    Answer,
    Dismiss,
    EditMine,
    EditTheirs,
    EditInPlace,
    Deleted,
    HoldPushes,
    Offline,
    Limit,
    LoseRole,
    LoseKey,
    Lapse,
    LoseAnswer,
    Cut,
    Release,
    Pass,
    // The other device's pass, right after one scope of this device's was pulled.
    Between,
    Restart,
    Publish,
}

const HOLDS: [Action; 11] = [
    Action::HoldPushes,
    Action::HoldPushes,
    Action::Offline,
    Action::Offline,
    Action::Limit,
    Action::LoseAnswer,
    Action::LoseAnswer,
    Action::LoseRole,
    Action::LoseKey,
    Action::Lapse,
    Action::Cut,
];

const ENDS: [Action; 4] = [Action::Undo, Action::Answer, Action::Answer, Action::Dismiss];

const MEANWHILE: [Action; 31] = [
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
    Action::LoseKey,
    Action::LoseKey,
    Action::LoseKey,
    Action::Move,
    Action::Counter,
    Action::Counter,
    Action::Counter,
    Action::Counter,
    Action::Pass,
    Action::Pass,
    Action::Between,
    Action::Between,
    Action::Restart,
    Action::Publish,
    Action::Publish,
];

const QUERIES: std::ops::Range<u128> = 3..6;
// Its connection is in the team and not on this person's list, so its copy in My Queries never syncs.
const LINKED: u128 = 5;
const CONNECTION: u128 = 8;
// On this person's list, on both devices.
const SHARED: u128 = 9;
const ROWS: [&str; 2] = ["dev_mac", "dev_mini"];

type Step = (Action, usize, u128);

// Something holds a move back, the moved query changes meanwhile, and the hold goes. Even odds for every action would
// almost never line that up.
fn round(dice: &mut Dice) -> Vec<(Action, usize)> {
    let who = usize::from(dice.roll(3) == 0);
    let mut round: Vec<(Action, usize)> = dice.pick(&HOLDS).map(|hold| (hold, who)).into_iter().collect();
    round.push((Action::Move, who));
    if dice.roll(3) == 0 {
        round.extend(dice.pick(&ENDS).map(|end| (end, who)));
    }
    for _ in 0..dice.roll(4) {
        let Some(action) = dice.pick(&MEANWHILE) else { continue };
        let by = match action {
            Action::Counter => 1 - who,
            _ if dice.roll(3) == 0 => 1 - who,
            _ => who,
        };
        round.push((action, by));
        // The person looks at the moves once a copy went out of sight.
        if matches!(action, Action::LoseKey | Action::Deleted) {
            round.extend(dice.pick(&ENDS).map(|end| (end, who)));
        }
    }
    if dice.roll(4) > 0 {
        round.push((Action::Release, who));
    }
    round.push((Action::Pass, usize::from(dice.roll(3) == 0)));
    round
}

fn places() -> [LibraryPlace; 3] {
    [MINE, ours(), LibraryPlace::Team(other_team())]
}

fn at(status: &QueryMoveStatus) -> impl Fn(u128) -> bool {
    let item = status.item.clone();
    move |n| item.kind == QUERY && item.id.to_lowercase() == lower(n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Member {
    Name,
    Query,
    Keyword,
}

// What an edit put in one member of a query, so a mark missing everywhere is an edit someone lost. An edit of the same
// member of My Queries on two devices that did not see each other keeps the last one that went up (0051), so one of
// `any_of` is enough.
#[derive(Debug, Clone)]
struct Mark {
    any_of: Vec<String>,
    n: u128,
    member: Member,
    // The team whose copy it was written in.
    team: Option<TeamId>,
}

impl Mark {
    fn is_in(&self, text: &str) -> bool {
        self.any_of.iter().any(|mark| text.contains(mark.as_str()))
    }
}

fn says(name: &str, query: &str, keyword: Option<&str>) -> String {
    format!("{name}|{query}|{}", keyword.unwrap_or_default())
}

fn personal_says(query: &SavedQuery) -> String {
    says(&query.name, &query.query, query.keyword.as_deref())
}

fn team_says(fields: &Value) -> String {
    let text = |name: &str| fields[name].as_str();
    says(
        text("name").unwrap_or_default(),
        text("query").unwrap_or_default(),
        text("keyword"),
    )
}

fn copy_says(copy: &QueryCopy) -> String {
    says(&copy.name, &copy.query, copy.keyword.as_deref())
}

struct World {
    server: Arc<FakeServer>,
    cloud: Option<Arc<FakeCloudKit>>,
    dir: tempfile::TempDir,
    macs: Vec<Mac>,
    cut: Arc<AtomicBool>,
    dice: Dice,
    marks: Vec<Mark>,
    // Each place a query was taken back from.
    taken_back: BTreeSet<(u128, usize)>,
    // What the person was told of, on which device and of which place: a copy kept in both, or a notice they read. A new
    // move between those places starts over.
    dismissed: BTreeSet<(u128, usize, usize)>,
    // Both devices moved these, so a copy taken back by one can be the one the other put there.
    shared: BTreeSet<u128>,
    movers: BTreeSet<(u128, usize)>,
    ran: Ran,
    keys_lost: bool,
}

// What one seed got done, so a run that never met the case it is for does not pass for one that did.
#[derive(Debug, Clone, Copy, Default)]
struct Ran {
    finished: u32,
    came_back: u32,
}

fn index(place: LibraryPlace) -> usize {
    places().iter().position(|held| *held == place).unwrap()
}

fn know_connection(mac: &Mac) {
    mac.standings.set(uuid(SHARED), Standing::Syncs);
}

async fn sync(mac: &Mac) {
    // A failure an earlier pass did not meet ends the first one.
    if mac.icloud_pass().await.is_err() {
        mac.icloud_pass().await.unwrap();
    }
    mac.device.sync().await;
}

async fn my_queries(mac: &Mac) -> Vec<SavedQuery> {
    mac.saved.saved_queries().contents().await.unwrap().queries
}

fn items_in(mac: &Mac, team: TeamId) -> Vec<TeamLibraryItem> {
    let held = mac.store.team_blocking(&ScopeName::Team(team).wire()).unwrap();
    held.map(|held| held.items).unwrap_or_default()
}

impl World {
    async fn new(seed: u64) -> Self {
        let server = team_server(Role::Editor);
        server.add_team(other_team(), &[(account(), Role::Editor)]);
        let mut linked = json!({"name": "Q5", "query": "mark5;", "sort_order": 0});
        linked["connection_client_id"] = json!(lower(CONNECTION));
        plant(&server, team(), Kind::LibraryQuery, LINKED, linked);
        let dir = tempfile::tempdir().unwrap();
        // Some of the people keep their own queries in iCloud, whose engine runs passes of its own.
        let cloud = (seed % 3 == 2).then(|| Arc::new(FakeCloudKit::signed_in("_user")));
        let (mac, cut) = Mac::cut_between_files(&server, cloud.as_ref(), ROWS[0], dir.path()).await;
        let held = (3..5).map(|n| personal_query(n, &format!("Q{n}"), &format!("mark{n};"), Some(1)));
        save(&mac, vec![personal_folder(1, "Reports", None)], held.collect()).await;
        sync(&mac).await;
        let mini = match &cloud {
            Some(cloud) => Mac::on_icloud(&server, cloud, ROWS[1], dir.path()).await,
            None => Mac::new(&server, ROWS[1], dir.path()).await,
        };
        sync(&mini).await;
        let macs = vec![mac, mini];
        macs.iter().for_each(know_connection);
        let marks = QUERIES.map(|n| Mark {
            any_of: vec![format!("mark{n};")],
            n,
            member: Member::Query,
            team: None,
        });
        Self {
            server,
            cloud,
            dir,
            macs,
            cut,
            dice: Dice(seed),
            marks: marks.collect(),
            taken_back: BTreeSet::new(),
            dismissed: BTreeSet::new(),
            shared: BTreeSet::new(),
            movers: BTreeSet::new(),
            ran: Ran::default(),
            keys_lost: false,
        }
    }

    // The text of each copy on this device, whether or not the account opens the team now.
    async fn copies(mac: &Mac, n: u128) -> Vec<(LibraryPlace, String)> {
        let mut out: Vec<(LibraryPlace, String)> = my_queries(mac)
            .await
            .iter()
            .filter(|query| query.id == uuid(n))
            .map(|query| (MINE, personal_says(query)))
            .collect();
        for team in [team(), other_team()] {
            let items = items_in(mac, team);
            let named = items.iter().find(|item| item.kind == QUERY && item.id == lower(n));
            out.extend(named.map(|item| (LibraryPlace::Team(team), team_says(&item.fields))));
        }
        out
    }

    // Shown to the person: in My Queries, in a team this account opens, or in a question.
    async fn readable(&self, who: usize, n: u128) -> bool {
        let mac = &self.macs[who];
        let teams = mac.device.sync.team_library().await.unwrap();
        let open = mac.device.sync.conflicts().await.unwrap();
        my_queries(mac).await.iter().any(|query| query.id == uuid(n))
            || teams
                .iter()
                .flat_map(|team| &team.items)
                .any(|held| held.item.id == lower(n))
            || open.iter().any(|row| row.key.record_id == lower(n))
    }

    async fn move_one(&mut self, who: usize, n: u128, counter: bool) {
        let held = Self::copies(&self.macs[who], n).await;
        let held: Vec<LibraryPlace> = held.into_iter().map(|(place, _)| place).collect();
        let named = if self.dice.roll(4) == 0 {
            (FOLDER, 1)
        } else {
            (QUERY, n)
        };
        let theirs = moves(&self.macs[1 - who]).await;
        let last = theirs.iter().find(|status| at(status)(n)).map(|status| status.to);
        let from = last
            .filter(|place| counter && held.contains(place))
            .or(self.dice.pick(&held));
        let (Some(from), Some(to)) = (from, self.dice.pick(&places())) else {
            return;
        };
        self.go(who, moving(from, to, &[named]), named == (FOLDER, 1), n).await;
    }

    async fn go(&mut self, who: usize, request: QueryMove, is_folder: bool, n: u128) {
        let (to, ends) = (request.to, [index(request.from), index(request.to)]);
        let before = self.dismissed.clone();
        let mut held = Vec::new();
        for n in QUERIES {
            held.push((n, Self::copies(&self.macs[who], n).await));
        }
        for n in QUERIES.filter(|held| is_folder || *held == n) {
            self.taken_back.remove(&(n, index(to)));
            for place in ends {
                self.dismissed.remove(&(n, who, place));
            }
            self.movers.insert((n, who));
            if self.movers.contains(&(n, 1 - who)) {
                self.shared.insert(n);
            }
        }
        if let Ok(moved) = self.macs[who].device.sync.move_queries(request).await {
            self.ran.finished += moved.moved;
            let kept = |n: &u128| moved.kept_both.iter().any(|item| item.id == lower(*n));
            self.know(who, ends, kept);
        }
        // A move that began nothing leaves the person where they were.
        let open = moves(&self.macs[who]).await;
        for (n, held) in held {
            if held == Self::copies(&self.macs[who], n).await && !open.iter().any(|status| at(status)(n)) {
                self.dismissed
                    .extend(before.iter().filter(|(told, by, _)| (*told, *by) == (n, who)));
            }
        }
    }

    async fn a_move(&mut self, who: usize) -> Option<QueryMoveStatus> {
        let open = moves(&self.macs[who]).await;
        self.dice.pick(&open)
    }

    fn took_back(&mut self, status: &QueryMoveStatus) {
        let is = at(status);
        self.taken_back
            .extend(QUERIES.filter(|n| is(*n)).map(|n| (n, index(status.to))));
    }

    async fn undo_one(&mut self, who: usize) {
        let Some(open) = self.a_move(who).await else { return };
        let back = QueryMove {
            items: vec![open.item.clone()],
            ..moving(open.to, open.from, &[])
        };
        // Ended by the first pass of the call, this is a new move of the query the other way.
        self.taken_back
            .retain(|(n, place)| !(at(&open)(*n) && *place == index(open.from)));
        if let Ok(done) = self.macs[who].device.sync.move_queries(back).await {
            if !done.kept_both.is_empty() {
                self.told(who, &open);
            } else if done.moved > 0 {
                self.took_back(&open);
                // Back where it never syncs from, as the person asked.
                if open.from == MINE && at(&open)(LINKED) {
                    self.dismissed.insert((LINKED, who, index(MINE)));
                }
            }
        }
    }

    // Told that a copy stays in both places, or that a move ended, so an undo owes nothing more.
    fn told(&mut self, who: usize, status: &QueryMoveStatus) {
        let is = at(status);
        self.taken_back
            .retain(|(n, place)| !(is(*n) && *place == index(status.to)));
        self.know(who, [index(status.from), index(status.to)], |n| is(*n));
    }

    fn know(&mut self, who: usize, places: [usize; 2], is: impl Fn(&u128) -> bool) {
        for n in QUERIES.filter(is) {
            self.dismissed.extend(places.map(|place| (n, who, place)));
        }
    }

    async fn read_notices(&mut self) {
        for who in 0..2 {
            for status in moves(&self.macs[who]).await {
                match status.state {
                    QueryMoveState::Refused { kept_both: true, .. } => self.told(who, &status),
                    QueryMoveState::CameBack => {
                        let is = at(&status);
                        self.ran.came_back += u32::from(QUERIES.into_iter().any(&is));
                        self.taken_back.retain(|(n, _)| !is(*n));
                        self.know(who, [index(status.from), index(status.to)], |n| is(*n));
                    }
                    _ => {}
                }
            }
        }
    }

    // The text the person gives up goes from the marks.
    fn picked(&mut self, kept: &str, dropped: &str) {
        self.marks.retain(|mark| mark.is_in(kept) || !mark.is_in(dropped));
    }

    async fn answer(&mut self, who: usize, open: &QueryMoveStatus, keep: QueryMoveKeep) {
        let (seen, texts) = match &open.state {
            QueryMoveState::Differs { source, target, .. } => {
                let seen = QueryMoveSeen {
                    source: source.digest.clone(),
                    target: target.digest.clone(),
                };
                (Some(seen), Some((copy_says(source), copy_says(target))))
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
        let done = self.macs[who].device.sync.answer_query_move(answer).await;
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
            (Ok(true), QueryMoveKeep::Source) => self.told(who, open),
            _ => {}
        }
    }

    async fn dismiss(&mut self, who: usize, open: &QueryMoveStatus) {
        self.macs[who]
            .device
            .sync
            .dismiss_query_move(open.item.clone(), open.from, open.to)
            .await
            .unwrap();
        self.told(who, open);
        self.taken_back.retain(|(n, _)| !at(open)(*n));
    }

    // A keyword takes the place of the last one.
    fn marked(&mut self, mark: Mark) {
        // An edit of a copy someone takes back keeps it.
        if let Some(team) = mark.team {
            self.taken_back.remove(&(mark.n, index(LibraryPlace::Team(team))));
        }
        if mark.member == Member::Keyword {
            self.marks
                .retain(|held| !(held.n == mark.n && held.member == Member::Keyword));
        }
        self.marks.push(mark);
    }

    // The other device wrote the same member of its copy in My Queries, and neither saw the other's text.
    async fn unseen(&mut self, who: usize, n: u128, member: Member, mine: &str) -> Vec<String> {
        let other = Self::copies(&self.macs[1 - who], n).await;
        let Some((_, other)) = other.into_iter().find(|(place, _)| *place == MINE) else {
            return Vec::new();
        };
        let is_apart = |mark: &Mark| mark.n == n && mark.member == member && mark.is_in(&other) && !mark.is_in(mine);
        let apart: Vec<Mark> = self.marks.iter().filter(|mark| is_apart(mark)).cloned().collect();
        self.marks.retain(|mark| !is_apart(mark));
        apart.into_iter().flat_map(|mark| mark.any_of).collect()
    }

    async fn edit_mine(&mut self, who: usize, n: u128, mark: String) {
        let store = self.macs[who].saved.saved_queries().clone();
        let held = store.contents().await.unwrap();
        let Some(query) = held.queries.iter().find(|query| query.id == uuid(n)).cloned() else {
            return;
        };
        let member = match self.dice.roll(8) {
            0 | 1 => Member::Name,
            2 => Member::Keyword,
            3 => {
                let connection = query.connection_id.is_none().then(|| uuid(SHARED));
                if n != LINKED {
                    let edited = SavedQuery {
                        connection_id: connection,
                        ..query
                    };
                    save(&self.macs[who], Vec::new(), vec![edited]).await;
                }
                return;
            }
            4 => {
                let folder = held.folders.first().map(|folder| folder.id);
                let folder = folder.filter(|_| query.folder_id.is_none());
                store.set_folder(uuid(n), folder).await.unwrap();
                return;
            }
            _ => Member::Query,
        };
        let mut any_of = self.unseen(who, n, member, &personal_says(&query)).await;
        match member {
            Member::Name => store.rename(uuid(n), &format!("{}{mark}", query.name)).await.unwrap(),
            Member::Keyword => store.set_keyword(uuid(n), Some(&mark)).await.unwrap(),
            Member::Query => {
                let sql = format!("{}{mark}", query.query);
                store.set_query(uuid(n), &sql).await.unwrap();
            }
        }
        any_of.push(mark);
        self.marked(Mark {
            any_of,
            n,
            member,
            team: None,
        });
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
            self.marked(Mark {
                any_of: vec![mark],
                n,
                member: Member::Query,
                team: Some(team),
            });
        }
    }

    async fn edit_in_place(&mut self, who: usize, n: u128, mark: String) {
        let into = self.dice.team();
        let items = items_in(&self.macs[who], into);
        let Some(held) = items.iter().find(|item| item.kind == QUERY && item.id == lower(n)) else {
            return;
        };
        let opened = as_team_query(n, &held.fields);
        let (member, edited) = match self.dice.roll(8) {
            0 | 1 => {
                let name = format!("{}{mark}", opened.name);
                (Some(Member::Name), TeamQuery { name, ..opened.clone() })
            }
            2 => {
                let keyword = Some(mark.clone());
                (
                    Some(Member::Keyword),
                    TeamQuery {
                        keyword,
                        ..opened.clone()
                    },
                )
            }
            3 if n != LINKED => {
                let connection = opened.connection.is_none().then(|| uuid(SHARED));
                (
                    None,
                    TeamQuery {
                        connection,
                        ..opened.clone()
                    },
                )
            }
            4 => {
                let folder = items.iter().find(|item| item.kind == FOLDER).map(|_| uuid(1));
                let folder = folder.filter(|_| opened.folder.is_none());
                (
                    None,
                    TeamQuery {
                        folder,
                        ..opened.clone()
                    },
                )
            }
            _ => {
                let query = format!("{}{mark}", opened.query);
                (
                    Some(Member::Query),
                    TeamQuery {
                        query,
                        ..opened.clone()
                    },
                )
            }
        };
        let edit = TeamEdit {
            opened: Some(opened),
            edited,
        };
        let sync = &self.macs[who].device.sync;
        let saved = sync.save_team_queries(into, Vec::new(), vec![edit]).await;
        let Some(member) = member else { return };
        let is_there = self.texts().await.contains(mark.as_str());
        assert!(is_there || saved.is_err(), "Q{n} was saved without {mark}: {saved:?}");
        // A save that met a dead state file still has the text, so what the stores say decides.
        if is_there {
            self.marked(Mark {
                any_of: vec![mark],
                n,
                member,
                team: Some(into),
            });
        }
    }

    // A teammate deletes the team's copy while My Queries has one too, and this device hears of it. An answer given before
    // that takes back the copy in My Queries, as if the move had never begun.
    async fn deleted(&mut self, who: usize, n: u128) {
        let held: Vec<TeamId> = [team(), other_team()]
            .into_iter()
            .filter(|team| sql_in(&self.server, *team, n).is_some())
            .collect();
        let Some(team) = self.dice.pick(&held) else { return };
        let open = self.macs[who].device.sync.team_library().await.unwrap();
        if !open.iter().any(|held| held.team == team) {
            return;
        }
        let copies = Self::copies(&self.macs[who], n).await;
        let mine = copies.iter().find(|(place, _)| *place == MINE);
        // Gone from the other device's My Queries, the team's copy is the moved one, and deleting that deletes the query.
        let other = Self::copies(&self.macs[1 - who], n).await;
        if n != LINKED && !other.iter().any(|(place, _)| *place == MINE) {
            return;
        }
        let stored = self
            .server
            .stored(ScopeOwner::Team(team), "library_query", &lower(n))
            .and_then(|row| row.fields);
        if let (Some((_, mine)), Some(theirs)) = (mine, stored) {
            let mine = mine.clone();
            self.server
                .delete_as_user(ScopeOwner::Team(team), "library_query", &lower(n));
            self.picked(&mine, &team_says(&theirs));
            for _ in 0..2 {
                let _ = self.macs[who].device.pass().await;
            }
        }
    }

    async fn publish_everything(&mut self, who: usize) {
        let into = self.dice.team();
        let mac = &self.macs[who];
        let held = mac.saved.saved_queries().contents().await.unwrap();
        let folders = held.folders.iter().map(|_| folder(1, "Reports", None)).collect();
        let queries: Vec<TeamQuery> = held
            .queries
            .iter()
            .map(|held| TeamQuery {
                query: held.query.clone(),
                keyword: held.keyword.clone(),
                folder: held.folder_id,
                connection: held.connection_id,
                ..query(held.id.as_u128(), &held.name, None)
            })
            .collect();
        let owner = ScopeOwner::Team(into);
        let theirs = |n: u128| self.server.stored(owner, "library_query", &lower(n))?.fields;
        let over: Vec<(u128, String, String)> = queries
            .iter()
            .filter_map(|held| {
                let n = held.id.as_u128();
                let mine = says(&held.name, &held.query, held.keyword.as_deref());
                Some((n, mine, team_says(&theirs(n)?)))
            })
            .collect();
        let sync = &mac.device.sync;
        let done = sync.publish_team_saved_queries(into, folders, queries.clone()).await;
        // This call sends its whole copy of a query that is not moving, over the team's.
        let left: Vec<String> = match &done {
            Ok(TeamPublish { left_out, .. }) => left_out.iter().map(|item| item.id.to_lowercase()).collect(),
            Err(_) => Vec::new(),
        };
        let sent = |n: u128| queries.iter().any(|query| query.id == uuid(n)) && !left.contains(&lower(n));
        self.marks.retain(|mark| mark.team != Some(into) || !sent(mark.n));
        for (_, mine, theirs) in over.iter().filter(|(n, ..)| sent(*n)) {
            self.marks.retain(|mark| mark.is_in(mine) || !mark.is_in(theirs));
        }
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
                let copies = Self::copies(mac, n).await;
                let text = says(&sent.name, &sent.query, sent.keyword.as_deref());
                let there = copies
                    .iter()
                    .any(|(place, says)| *place == LibraryPlace::Team(into) && *says == text);
                assert!(there, "Q{n} was neither published nor named into {into:?}: {done:?}");
            }
        }
    }

    // In My Queries, on the server, in the stores here, in a question, or in what a deletion keeps.
    async fn texts(&self) -> String {
        let mut all: Vec<String> = Vec::new();
        for team in [team(), other_team()] {
            let owner = ScopeOwner::Team(team);
            all.extend(
                QUERIES
                    .filter_map(|n| self.server.stored(owner, "library_query", &lower(n)))
                    .filter(|row| row.deleted.is_none())
                    .filter_map(|row| row.fields)
                    .map(|fields| team_says(&fields)),
            );
        }
        for mac in &self.macs {
            // Also a query My Queries put beside another one, under an id of its own.
            all.extend(my_queries(mac).await.iter().map(personal_says));
            for n in QUERIES {
                all.extend(Self::copies(mac, n).await.into_iter().map(|(_, says)| says));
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
                            .map(|side| team_says(&side)),
                    );
                }
            }
            let locals = mac.store.locals_blocking().unwrap();
            let asked = locals.iter().flat_map(|local| &local.questions);
            all.extend(asked.filter_map(|question| question.mine.as_ref().map(team_says)));
            let departed = mac.store.departed_blocking().unwrap();
            all.extend(departed.iter().map(|gone| team_says(&gone.fields)));
        }
        all.join("\n")
    }

    fn lose_keys(&mut self, lost: bool) {
        self.keys_lost = lost;
        for mac in &self.macs {
            *mac.device.keys.team_opens.lock().unwrap() = Some(!lost);
        }
    }

    async fn hold(&mut self, who: usize, action: Action) {
        let mac = &self.macs[who];
        match action {
            Action::HoldPushes => carry_pushes(mac, 0),
            Action::Offline => mac.device.wire.offline.store(true, Ordering::SeqCst),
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
                let _ = self.macs[who].device.pass().await;
            }
            Action::Lapse => self.server.set_lapsed(true),
            Action::LoseAnswer => mac.device.wire.lose_next_answer(),
            Action::Cut => self.cut.store(true, Ordering::SeqCst),
            _ => {
                self.let_go(who);
                // The other device is offline for longer, some of the time.
                if self.dice.roll(3) > 0 {
                    self.let_go(1 - who);
                }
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

    // The two engines run on their own, so either can be the only one that ran.
    async fn pass(&mut self, who: usize) {
        let mac = &self.macs[who];
        if mac.icloud.is_some() && !mac.device.wire.offline.load(Ordering::SeqCst) {
            let one = self.dice.roll(3);
            // iCloud's changes are in the store by then, and this device's never get there.
            if let Some(cloud) = self.cloud.as_ref().filter(|_| self.dice.roll(3) == 0) {
                cloud.fail_next_modify(CloudKitFailure::Network);
            }
            if one != 0 {
                let _ = mac.icloud_pass().await;
            }
            if one == 1 {
                return;
            }
        }
        let _ = mac.device.pass().await;
    }

    fn let_go(&self, who: usize) {
        let wire = &self.macs[who].device.wire;
        carry_pushes(&self.macs[who], usize::MAX);
        wire.offline.store(false, Ordering::SeqCst);
        wire.lose_next_answer.store(false, Ordering::SeqCst);
    }

    // One scope of a device's pass is pulled before the other device's pass, and the rest after it.
    async fn between(&mut self, who: usize) {
        let scope = match self.dice.pick(&places()) {
            Some(LibraryPlace::Team(team)) => ScopeName::Team(team),
            _ => ScopeName::Personal,
        };
        let (one, other) = (&self.macs[who].device, &self.macs[1 - who].device);
        let (reached, release) = one.wire.hold_next_pull(scope);
        let mut pass = std::pin::pin!(one.pass());
        tokio::select! {
            _ = &mut pass => {}
            () = reached.notified() => {
                let _ = other.pass().await;
                release.notify_one();
                let _ = pass.await;
            }
        }
        // A pass that never pulled the scope leaves the hold to a later one.
        release.notify_one();
    }

    async fn step(&mut self, (action, who, n): Step, mark: String) {
        match action {
            Action::Move => self.move_one(who, n, false).await,
            Action::Counter => self.move_one(who, n, true).await,
            Action::Undo => self.undo_one(who).await,
            Action::Answer | Action::Dismiss => {
                let Some(open) = self.a_move(who).await else { return };
                let n = QUERIES.into_iter().find(|n| at(&open)(*n));
                let before = match n {
                    Some(n) => self.readable(who, n).await,
                    None => false,
                };
                if action == Action::Dismiss {
                    self.dismiss(who, &open).await;
                } else if matches!(open.state, QueryMoveState::Differs { .. }) && self.dice.roll(2) == 0 {
                    self.answer(who, &open, QueryMoveKeep::Target).await;
                } else {
                    self.answer(who, &open, QueryMoveKeep::Source).await;
                }
                if let Some(n) = n.filter(|_| before) {
                    assert!(
                        self.readable(who, n).await,
                        "Q{n} shows nowhere after {action:?} of {open:?}"
                    );
                }
            }
            Action::EditMine => self.edit_mine(who, n, mark).await,
            Action::EditTheirs => self.edit_theirs(n, mark),
            Action::EditInPlace => self.edit_in_place(who, n, mark).await,
            Action::Deleted => self.deleted(who, n).await,
            Action::Publish => self.publish_everything(who).await,
            Action::Pass => {
                self.pass(who).await;
            }
            Action::Between => self.between(who).await,
            hold => self.hold(who, hold).await,
        }
    }

    async fn restart(mut self, who: usize) -> Self {
        self.cut.store(false, Ordering::SeqCst);
        let mac = self.macs.remove(who);
        let mac = mac.reopen(&self.server, ROWS[who], self.dir.path()).await;
        know_connection(&mac);
        self.macs.insert(who, mac);
        self.lose_keys(self.keys_lost);
        self
    }

    async fn passes(&self) {
        for _ in 0..4 {
            for mac in &self.macs {
                sync(mac).await;
            }
        }
    }

    async fn at_rest(&mut self, said: &str) {
        self.hold(0, Action::Release).await;
        self.let_go(1);
        self.passes().await;
        self.read_notices().await;
        for n in QUERIES {
            let home = if n == LINKED { ours() } else { MINE };
            let copies = Self::copies(&self.macs[0], n).await;
            self.ran.finished += u32::from(!copies.is_empty() && copies.iter().all(|(place, _)| *place != home));
        }
        for who in 0..2 {
            self.device_at_rest(who, said).await;
        }
        for who in 0..2 {
            // A deletion of a copy someone edited meanwhile is a question, and waits for its answer.
            let asked = self.macs[who].device.sync.conflicts().await.unwrap();
            let watched = self.macs[who].store.departed_blocking().unwrap();
            let unasked = |gone: &&TeamLibraryDeparted| !asked.iter().any(|row| row.key.record_id == gone.id);
            assert_eq!(
                watched.iter().find(unasked),
                None,
                "device {who} still watches a deletion, {said}"
            );
            for status in moves(&self.macs[who]).await {
                let is_over = matches!(status.state, QueryMoveState::Refused { .. } | QueryMoveState::CameBack);
                if is_over || !status.has_source {
                    self.dismiss(who, &status).await;
                } else {
                    self.answer(who, &status, QueryMoveKeep::Source).await;
                }
            }
        }
        self.passes().await;
        self.lost(said).await;
        for who in 0..2 {
            let left = moves(&self.macs[who]).await;
            assert!(left.is_empty(), "no way out of {left:?} on device {who}, {said}");
        }
        self.moves_again(said).await;
    }

    async fn device_at_rest(&mut self, who: usize, said: &str) {
        let mac = &self.macs[who];
        let open = moves(mac).await;
        let unsent = mac.device.sync.unsent_team_edits().await.unwrap();
        let asked = mac.device.sync.conflicts().await.unwrap();
        for n in QUERIES {
            let copies = Self::copies(mac, n).await;
            let elsewhere = Self::copies(&self.macs[1 - who], n).await;
            // On this computer alone, the linked query shows on the other one.
            let kept_there = n == LINKED && copies.is_empty() && elsewhere.iter().any(|(place, _)| *place == MINE);
            assert!(
                self.readable(who, n).await || kept_there,
                "Q{n} shows nowhere on device {who}, {said}"
            );
            let moving = open.iter().any(|status| at(status)(n));
            let told = moving
                || unsent.iter().any(|edit| edit.item.id == lower(n))
                || asked.iter().any(|row| row.key.record_id == lower(n));
            for (place, text) in &copies {
                let sent = match place {
                    LibraryPlace::Team(team) => {
                        let row = self.server.stored(ScopeOwner::Team(*team), "library_query", &lower(n));
                        row.filter(|row| row.deleted.is_none())
                            .and_then(|row| row.fields)
                            .is_some_and(|fields| team_says(&fields) == *text)
                    }
                    LibraryPlace::Personal => elsewhere.contains(&(MINE, text.clone())),
                };
                let told = told || self.dismissed.contains(&(n, who, index(*place)));
                assert!(
                    sent || told,
                    "Q{n} in {place:?} is on device {who} alone and nobody says so, {said}"
                );
            }
            for place in places() {
                let back = self.taken_back.contains(&(n, index(place))) && !self.shared.contains(&n);
                let there = copies.iter().any(|(held, _)| *held == place);
                // The last copy stays, whatever the person asked.
                let others = copies.len() > 1;
                assert!(
                    !(back && there && others && !moving),
                    "Q{n} is still in {place:?}, {said}"
                );
            }
        }
    }

    async fn lost(&self, said: &str) {
        let texts = self.texts().await;
        let lost: Vec<&Mark> = self.marks.iter().filter(|mark| !mark.is_in(&texts)).collect();
        assert!(lost.is_empty(), "{said} lost {lost:?}\n{texts}");
    }

    // Nothing the round left behind holds back a plain move.
    async fn moves_again(&mut self, said: &str) {
        let mac = &self.macs[0];
        let asked = mac.device.sync.conflicts().await.unwrap();
        for n in QUERIES {
            let copies = Self::copies(mac, n).await;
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
            let done = mac.device.sync.move_queries(request).await.unwrap();
            assert_eq!(done.moved, 1, "Q{n} does not move from {from:?}: {done:?}, {said}");
            self.ran.finished += 1;
        }
    }
}

fn as_team_query(n: u128, fields: &Value) -> TeamQuery {
    let text = |name: &str| fields[name].as_str().map(str::to_owned);
    let id = |name: &str| fields[name].as_str().and_then(|id| uuid::Uuid::parse_str(id).ok());
    TeamQuery {
        query: text("query").unwrap_or_default(),
        keyword: text("keyword"),
        folder: id("folder_client_id"),
        connection: id("connection_client_id"),
        ..query(n, &text("name").unwrap_or_default(), None)
    }
}

async fn run_of(seed: u64) -> Ran {
    let mut world = World::new(seed).await;
    let mut done: Vec<Step> = Vec::new();
    for _ in 0..5 {
        let n = QUERIES.start + u128::from(world.dice.roll(3));
        for (action, who) in round(&mut world.dice) {
            done.push((action, who, n));
            let said = format!("seed {seed} after {done:?}");
            if action == Action::Restart {
                world = world.restart(who).await;
            } else {
                world.step((action, who, n), format!("s{};", done.len())).await;
            }
            world.read_notices().await;
            world.lost(&said).await;
        }
    }
    let said = format!("seed {seed} after {done:?}");
    world.at_rest(&said).await;
    world.ran
}

// `MOVE_SEEDS=1000 cargo test -p tablepro-sync --test team_library no_order` runs more of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_order_of_moves_edits_answers_and_failures_loses_a_text_or_hides_a_query() {
    let count = std::env::var("MOVE_SEEDS").map_or(60, |count| count.parse().unwrap());
    let mut seeds = 0..count;
    let mut runs: JoinSet<Ran> = JoinSet::new();
    let (mut good, mut idle, mut came_back) = (0, 0, 0);
    loop {
        while runs.len() < 8
            && let Some(seed) = seeds.next()
        {
            runs.spawn(run_of(seed));
        }
        let Some(run) = runs.join_next().await else { break };
        // A bad seed said why as it failed, and the others still run.
        if let Ok(ran) = run {
            good += 1;
            idle += u32::from(ran.finished == 0);
            came_back += ran.came_back;
        }
    }
    println!("{good} of {count} seeds are good, {idle} finished no move, {came_back} notices of a query put back");
    assert_eq!((good, idle), (count, 0));
    assert!(came_back > 0, "no seed put a query back");
}
