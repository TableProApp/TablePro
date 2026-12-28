// Moves, edits, publishes, undo, refusals and restarts in any order (0157): no text a person wrote disappears from every
// place. Choices are left out, since they are the one thing that may take a copy away.

use std::sync::Arc;

use serde_json::json;
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::control::SyncControl;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{LibraryPlace, QueryMove, TeamEdit, TeamLibraryControl, TeamQuery};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use crate::harness::account;
use crate::moves::{
    FOLDER, MINE, QUERY, carry_pushes, mac_with, mine, moving, other_team, ours, personal_folder, personal_query,
    plant, rows, save, sql_in,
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

    fn pick<T: Copy>(&mut self, from: &[T]) -> Option<T> {
        let sides = u64::try_from(from.len()).ok().filter(|sides| *sides > 0)?;
        from.get(usize::try_from(self.roll(sides)).ok()?).copied()
    }
}

#[derive(Debug, Clone, Copy)]
enum Action {
    Move,
    Undo,
    EditMine,
    EditTheirs,
    EditInPlace,
    HoldPushes,
    Limit,
    LoseRole,
    Lapse,
    LoseAnswer,
    Release,
    Pass,
    Restart,
    Publish,
}

const HOLDS: [Action; 6] = [
    Action::HoldPushes,
    Action::HoldPushes,
    Action::Limit,
    Action::LoseAnswer,
    Action::LoseRole,
    Action::Lapse,
];

const MEANWHILE: [Action; 14] = [
    Action::EditMine,
    Action::EditMine,
    Action::EditTheirs,
    Action::EditTheirs,
    Action::EditInPlace,
    Action::EditInPlace,
    Action::Undo,
    Action::Undo,
    Action::Undo,
    Action::Move,
    Action::Pass,
    Action::Pass,
    Action::Restart,
    Action::Publish,
];

// Something holds a move back, the moved query changes meanwhile, and the hold goes. Even odds for every action would
// almost never line that up.
fn round(dice: &mut Dice) -> Vec<Action> {
    let mut round: Vec<Action> = dice.pick(&HOLDS).into_iter().collect();
    round.push(Action::Move);
    for _ in 0..dice.roll(4) {
        round.extend(dice.pick(&MEANWHILE));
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

async fn holding(mac: &Mac, kind: TeamLibraryKind, n: u128) -> Vec<LibraryPlace> {
    let mine = mac.saved.saved_queries().contents().await.unwrap();
    let stored = mac.store.teams_blocking().unwrap();
    let holds = |place: &LibraryPlace| match place {
        LibraryPlace::Personal if kind == QUERY => mine.queries.iter().any(|query| query.id == uuid(n)),
        LibraryPlace::Personal => mine.folders.iter().any(|folder| folder.id == uuid(n)),
        LibraryPlace::Team(team) => stored
            .iter()
            .filter(|held| held.team_id == ScopeName::Team(*team).wire())
            .any(|held| held.items.iter().any(|item| item.kind == kind && item.id == lower(n))),
    };
    places().into_iter().filter(holds).collect()
}

async fn move_one(mac: &Mac, dice: &mut Dice, n: u128) {
    let item = if dice.roll(4) == 0 { (FOLDER, 1) } else { (QUERY, n) };
    let from = dice.pick(&holding(mac, item.0, item.1).await);
    if let (Some(from), Some(to)) = (from, dice.pick(&places())) {
        let _ = mac.device.sync.move_queries(moving(from, to, &[item])).await;
    }
}

async fn undo_one(mac: &Mac, dice: &mut Dice) {
    let open = mac.device.sync.query_moves().await.unwrap();
    let open: Vec<_> = open.iter().collect();
    if let Some(open) = dice.pick(&open) {
        let back = QueryMove {
            items: vec![open.item.clone()],
            ..moving(open.to, open.from, &[])
        };
        let _ = mac.device.sync.move_queries(back).await;
    }
}

// What an edit added to a query's text, so a mark missing everywhere is an edit someone lost. One written in a team also
// names the copy it is in.
type Mark = (String, Option<(TeamId, u128)>);

async fn edit_mine(mac: &Mac, n: u128, mark: String) -> Option<Mark> {
    let held = mac.saved.saved_queries().contents().await.unwrap();
    let query = held.queries.iter().find(|query| query.id == uuid(n))?;
    let sql = format!("{}{mark}", query.query);
    mac.saved.saved_queries().set_query(uuid(n), &sql).await.unwrap();
    Some((mark, None))
}

fn edit_theirs(server: &FakeServer, team: TeamId, n: u128, mark: String) -> Option<Mark> {
    let sql = sql_in(server, team, n)?;
    let mut fields = server
        .stored(ScopeOwner::Team(team), "library_query", &lower(n))?
        .fields?;
    fields["query"] = json!(format!("{sql}{mark}"));
    plant(server, team, Kind::LibraryQuery, n, fields);
    Some((mark, Some((team, n))))
}

async fn edit_in_place(mac: &Mac, n: u128, mark: String) -> Option<Mark> {
    // An edit over an open question takes the place of the side it had.
    if !mac.device.sync.conflicts().await.unwrap().is_empty() {
        return None;
    }
    let held = mac.items(QUERY);
    let (_, fields) = held.iter().find(|(id, _)| *id == lower(n))?;
    let opened = TeamQuery {
        query: fields["query"].as_str()?.to_owned(),
        ..query(n, fields["name"].as_str()?, Some(1))
    };
    let edited = TeamQuery {
        query: format!("{}{mark}", opened.query),
        ..opened.clone()
    };
    let edit = TeamEdit {
        opened: Some(opened),
        edited,
    };
    let saved = mac.device.sync.save_team_queries(team(), Vec::new(), vec![edit]).await;
    saved
        .is_ok_and(|saved| saved.edits > 0)
        .then(|| (mark, Some((team(), n))))
}

async fn publish_everything(mac: &Mac, into: TeamId, marks: &mut Vec<Mark>) {
    let held = mac.saved.saved_queries().contents().await.unwrap();
    // This call sends its whole copy of a query that is not moving, over the team's.
    let sent = |n: u128| {
        held.queries.iter().any(|held| held.id == uuid(n)) && !rows(mac).iter().any(|row| row.names(QUERY, &lower(n)))
    };
    marks.retain(|(_, by)| by.is_none_or(|(team, n)| team != into || !sent(n)));
    let folders = held.folders.iter().map(|_| folder(1, "Reports", None)).collect();
    let queries = held
        .queries
        .iter()
        .map(|held| TeamQuery {
            id: held.id,
            name: held.name.clone(),
            query: held.query.clone(),
            keyword: held.keyword.clone(),
            folder: held.folder_id,
            connection: None,
            sort_order: 0,
        })
        .collect();
    let _ = mac.device.sync.publish_team_saved_queries(into, folders, queries).await;
}

// In My Queries, on the server, in the store here, or in a question.
async fn texts(server: &FakeServer, mac: &Mac) -> String {
    let mut all: Vec<String> = mine(mac).await.into_iter().map(|(_, sql)| sql).collect();
    for team in [team(), other_team()] {
        all.extend((3..5).filter_map(|n| sql_in(server, team, n)));
    }
    let stored = mac.store.teams_blocking().unwrap();
    all.extend(
        stored
            .iter()
            .flat_map(|team| &team.items)
            .map(|item| item.fields.to_string()),
    );
    let open = mac.device.sync.conflicts().await.unwrap();
    all.extend(
        open.iter()
            .flat_map(|row| [&row.mine, &row.theirs])
            .flatten()
            .map(ToString::to_string),
    );
    all.join("\n")
}

async fn step(
    server: &Arc<FakeServer>,
    mac: &Mac,
    dice: &mut Dice,
    (action, n): (Action, u128),
    mark: String,
) -> Option<Mark> {
    match action {
        Action::Move => move_one(mac, dice, n).await,
        Action::Undo => undo_one(mac, dice).await,
        Action::EditMine => return edit_mine(mac, n, mark).await,
        Action::EditTheirs => {
            let team = if dice.roll(2) == 0 { team() } else { other_team() };
            return edit_theirs(server, team, n, mark);
        }
        Action::EditInPlace => return edit_in_place(mac, n, mark).await,
        Action::HoldPushes => carry_pushes(mac, 0),
        Action::Limit => server.limit_items(team(), Some(0)),
        Action::LoseRole => server.set_role(other_team(), account(), None),
        Action::Lapse => server.set_lapsed(true),
        Action::LoseAnswer => mac.device.wire.lose_next_answer(),
        Action::Release => {
            carry_pushes(mac, usize::MAX);
            server.limit_items(team(), None);
            server.set_role(other_team(), account(), Some(Role::Editor));
            server.set_lapsed(false);
        }
        Action::Pass => {
            let _ = mac.device.pass().await;
        }
        Action::Restart | Action::Publish => {}
    }
    None
}

#[tokio::test]
async fn no_order_of_moves_edits_publishes_refusals_and_restarts_loses_a_text() {
    for seed in 0..60 {
        let mut dice = Dice(seed);
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let mut mac = mac_with(&server, dir.path()).await;
        let mut marks: Vec<Mark> = (3..5).map(|n| (format!("mark{n};"), None)).collect();
        let held = (3..5).map(|n| personal_query(n, &format!("Q{n}"), &format!("mark{n};"), Some(1)));
        save(&mac, vec![personal_folder(1, "Reports", None)], held.collect()).await;
        let mut done = Vec::new();
        for _ in 0..5 {
            let n = 3 + u128::from(dice.roll(2));
            for action in round(&mut dice) {
                done.push((action, n));
                match action {
                    Action::Restart => mac = mac.reopen(&server, "dev_mac", dir.path()).await,
                    Action::Publish => {
                        let into = if dice.roll(2) == 0 { team() } else { other_team() };
                        publish_everything(&mac, into, &mut marks).await;
                    }
                    _ => {
                        let mark = format!("s{};", done.len());
                        marks.extend(step(&server, &mac, &mut dice, (action, n), mark).await);
                    }
                }
                let texts = texts(&server, &mac).await;
                let lost: Vec<&Mark> = marks
                    .iter()
                    .filter(|(mark, _)| !texts.contains(mark.as_str()))
                    .collect();
                assert!(lost.is_empty(), "seed {seed} lost {lost:?} after {done:?}\n{texts}");
            }
        }
    }
}
