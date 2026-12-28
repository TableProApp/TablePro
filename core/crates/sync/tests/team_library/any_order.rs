// Moves, edits, publishes, undo, refusals and restarts in any order (0157): no text a person wrote disappears from every
// place. Choices are left out, since they are the one thing that may take a copy away.

use std::sync::Arc;

use serde_json::json;
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_sync::api::control::SyncControl;
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{LibraryPlace, TeamEdit, TeamLibraryControl, TeamQuery};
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

    fn place(&mut self) -> LibraryPlace {
        match self.roll(3) {
            0 => MINE,
            1 => ours(),
            _ => LibraryPlace::Team(other_team()),
        }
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
        all.extend((3..6).filter_map(|n| sql_in(server, team, n)));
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

async fn step(server: &Arc<FakeServer>, mac: &Mac, dice: &mut Dice, action: u64, mark: String) -> Option<Mark> {
    let n = 3 + u128::from(dice.roll(3));
    match action {
        3 => return edit_mine(mac, n, mark).await,
        4 => return edit_theirs(server, if dice.roll(2) == 0 { team() } else { other_team() }, n, mark),
        5 => return edit_in_place(mac, n, mark).await,
        6 => server.limit_items(team(), (dice.roll(2) == 0).then_some(0)),
        7 => carry_pushes(mac, if dice.roll(2) == 0 { 0 } else { usize::MAX }),
        8 => server.set_role(other_team(), account(), (dice.roll(2) == 0).then_some(Role::Editor)),
        9 => server.set_lapsed(dice.roll(2) == 0),
        10 => mac.device.wire.lose_next_answer(),
        _ => {
            let item = if dice.roll(3) == 0 { (FOLDER, 1) } else { (QUERY, n) };
            let request = moving(dice.place(), dice.place(), &[item]);
            let _ = mac.device.sync.move_queries(request).await;
        }
    }
    None
}

#[tokio::test]
async fn no_order_of_moves_edits_publishes_refusals_and_restarts_loses_a_text() {
    for seed in 0..40 {
        let mut dice = Dice(seed);
        let server = team_server(Role::Editor);
        let dir = tempfile::tempdir().unwrap();
        let mut mac = mac_with(&server, dir.path()).await;
        let mut marks: Vec<Mark> = (3..6).map(|n| (format!("mark{n};"), None)).collect();
        let held = (3..6).map(|n| personal_query(n, &format!("Q{n}"), &format!("mark{n};"), Some(1)));
        save(&mac, vec![personal_folder(1, "Reports", None)], held.collect()).await;
        let mut done = Vec::new();
        for at in 0..18 {
            let action = dice.roll(14);
            done.push(action);
            match action {
                12 => mac = mac.reopen(&server, "dev_mac", dir.path()).await,
                13 => {
                    let into = if dice.roll(2) == 0 { team() } else { other_team() };
                    publish_everything(&mac, into, &mut marks).await;
                }
                _ => marks.extend(step(&server, &mac, &mut dice, action, format!("s{at};")).await),
            }
            if dice.roll(2) == 0 {
                let _ = mac.device.pass().await;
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
