// The three checks after every step: whoever should read an item reads its exact text, nobody else opens it, and the
// server's database holds no word of it.

use std::collections::BTreeMap;

use secrecy::ExposeSecret;
use serde_json::Value;
use tablepro_keys::encoding::{AccountId, TeamId, Version};
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{TeamFlows, TeamKeys};
use tablepro_sync::api::team_encryption::{
    TeamConversion, TeamConversionPhase, TeamEncryption, TeamItemDecision, TeamUndecidedItem,
};
use tablepro_sync::api::team_library::{TeamLibraryControl, TeamLibraryTeam, TeamPublish};

use crate::computer::Computer;
use crate::in_hand::{self, Opened};
use crate::library::{Contents, Library, Secrets, key};
use crate::old_app::{facade_changes, scope_changes};
use crate::stack::{StoredRecord, in_the_database, portal_answers, stored};

// Someone who reads nothing of the team, and the newest version of its key they ever held: a copy sealed under that one
// was theirs to read, and one under a later version never is.
pub struct KeptOut<'a> {
    pub computer: &'a Computer,
    pub held: u32,
    // A lost computer keeps the copies it had, which nobody can take back, and its person goes on with newer keys.
    pub lost: bool,
}

pub struct Step<'a> {
    pub name: &'a str,
    pub reads: &'a [&'a Computer],
    pub kept_out: &'a [KeptOut<'a>],
}

pub async fn check(team: TeamId, library: &Library, step: Step<'_>) {
    let name = step.name;
    settle(step.reads).await;
    shows(name, team, library, step.reads).await;
    let records = stored(team).await;
    for reader in step.reads {
        reader.note_account_keys().await;
        let (_, keys) = reader.noted_account_keys();
        let opened = in_hand::open(reader.origin(), team, &records, &keys);
        assert_eq!(
            on_the_server(&records, &opened),
            library.stored(),
            "{name}: what the server's rows say with {}'s keys",
            reader.user.email
        );
    }
    for person in step.kept_out {
        reads_nothing(name, team, library, person, &records).await;
    }
    let found = in_the_database(&library.marks()).await;
    assert!(found.is_empty(), "{name}: the database holds {found:?}");
}

// Of a team that is not encrypted yet, only the secrets are, and the server keeps what a deleted item said. That
// the rest is found says the search finds it.
pub async fn check_unencrypted(team: TeamId, library: &Library, name: &str, reads: &[&Computer]) {
    settle(reads).await;
    shows(name, team, library, reads).await;
    let clear: BTreeMap<String, Value> = stored(team)
        .await
        .into_iter()
        .filter(|record| !record.deleted)
        .filter_map(|record| Some((item_key(&record.kind, &record.record_id)?, record.fields)))
        .collect();
    let expected: BTreeMap<String, Value> = library
        .stored()
        .into_iter()
        .map(|(id, (fields, _))| (id, fields))
        .collect();
    assert_eq!(clear, expected, "{name}: what the server's rows say");
    let found = in_the_database(&[library.mark.clone(), library.secret_mark.clone()]).await;
    for place in ["public.sync_records", "pg_dump"] {
        assert!(
            found.contains(&format!("{place} {}", library.mark)),
            "{name}: the search of {place} misses what the server holds"
        );
    }
    assert!(
        !found.iter().any(|line| line.ends_with(&library.secret_mark)),
        "{name}: the database holds {found:?}"
    );
}

pub async fn shows(name: &str, team: TeamId, library: &Library, computers: &[&Computer]) {
    let expected = library.shown();
    for computer in computers {
        assert_eq!(
            contents(computer, team).await,
            expected,
            "{name}: what {} reads",
            computer.user.email
        );
    }
}

fn item_key(kind: &str, id: &str) -> Option<String> {
    let kind = match kind {
        "library_connection" => TeamLibraryKind::Connection,
        "library_folder" => TeamLibraryKind::Folder,
        "library_query" => TeamLibraryKind::Query,
        _ => return None,
    };
    Some(key(kind, id))
}

// Every row has to open, a deletion's too, and each item is read with its connection's secrets.
fn on_the_server(records: &[StoredRecord], opened: &Opened) -> Contents {
    let mut contents = Contents::new();
    for record in records.iter().filter(|record| !record.kind.starts_with("key.")) {
        let row = in_hand::name(record);
        let text = opened.texts.get(&row).unwrap_or_else(|| panic!("{row} does not open"));
        let (Some(item), Some(fields)) = (item_key(&record.kind, &record.record_id), &text.fields) else {
            continue;
        };
        let envelopes = format!("secret_envelope {}/{}/", record.kind, record.record_id.to_lowercase());
        let secrets = opened.texts.iter().filter_map(|(row, text)| {
            let kind = row.strip_prefix(&envelopes)?;
            let secret = text.fields.as_ref()?.as_str().expect("a secret's text");
            Some((kind.to_owned(), secret.to_owned()))
        });
        contents.insert(item, (fields.clone(), secrets.collect()));
    }
    contents
}

// Each hears of what the others wrote in the pass before, and takes the connections a teammate changed.
pub async fn settle(computers: &[&Computer]) {
    for _ in 0..3 {
        for computer in computers {
            computer.pass().await;
            computer.approve_all().await;
        }
    }
}

pub async fn team_seen(computer: &Computer, team: TeamId) -> Option<TeamLibraryTeam> {
    let teams = computer.sync().team_library().await.expect("the teams");
    teams.into_iter().find(|seen| seen.team == team)
}

pub async fn contents(computer: &Computer, team: TeamId) -> Contents {
    let mut read = Contents::new();
    let Some(seen_team) = team_seen(computer, team).await else {
        return read;
    };
    for item in seen_team.items {
        let item = item.item;
        let secrets = match item.kind {
            TeamLibraryKind::Connection => secrets(computer, team, &item.id).await,
            TeamLibraryKind::Folder | TeamLibraryKind::Query => Secrets::new(),
        };
        let id = key(item.kind, &item.id);
        assert!(
            read.insert(id.clone(), (item.fields, secrets)).is_none(),
            "{} has {id} twice",
            computer.user.email
        );
    }
    read
}

async fn secrets(computer: &Computer, team: TeamId, connection: &str) -> Secrets {
    computer
        .sync()
        .team_connection_secrets(team, connection.to_owned())
        .await
        .expect("the connection's secrets")
        .into_iter()
        .map(|secret| (secret.kind.to_string(), secret.value.expose_secret().to_owned()))
        .collect()
}

async fn reads_nothing(name: &str, team: TeamId, library: &Library, person: &KeptOut<'_>, records: &[StoredRecord]) {
    let computer = person.computer;
    let who = &computer.user.email;
    // A computer whose device row or keys went answers an error, and shows nothing either.
    let _ = computer.try_pass().await;
    if !person.lost {
        shows_nothing(name, team, library, computer).await;
    }

    // Even with a copy of the database in hand, and whatever a rotation wrapped to them.
    let (av, keys) = computer.noted_account_keys();
    let named = in_hand::named_in(records, computer.account_id(), person.lost.then_some(av));
    assert!(
        named.iter().all(|version| *version <= person.held),
        "{name}: versions {named:?} of the key are wrapped to {who}"
    );
    let opened = in_hand::open(computer.origin(), team, records, &keys);
    assert!(
        opened.versions.iter().all(|version| *version <= person.held),
        "{name}: {who} reaches versions {:?} of the key",
        opened.versions
    );
    let theirs: Vec<&String> = opened
        .texts
        .iter()
        .filter(|(_, text)| text.kv > person.held)
        .map(|(row, _)| row)
        .collect();
    assert!(theirs.is_empty(), "{name}: {who} opens {theirs:?}");
    let later = records
        .iter()
        .filter(|record| in_hand::is_sealed(record))
        .filter(|record| record.fields["kv"].as_u64() > Some(u64::from(person.held)))
        .count();
    assert!(later > 0, "{name}: the server holds nothing {who} never had the key of");
}

// What the server tells someone of the team, asked for with the sign-in they still have.
pub async fn answers_to(person: &Computer, team: TeamId) -> Vec<(String, u16, String)> {
    let mut answers = Vec::new();
    for path in ["/sync/scopes".to_owned(), scope_changes(team), facade_changes(team)] {
        let (status, body) = person.get(&path).await;
        answers.push((path, status, body.to_string()));
    }
    let portal = format!("/api/teams/{}/library", ScopeName::Team(team).wire());
    let calls = [format!("GET {portal}"), format!("GET {portal}/status")];
    for (call, answer) in calls.iter().zip(portal_answers(&person.browser, &calls).await) {
        let said = answer
            .strip_prefix(call.as_str())
            .expect("the call it answers")
            .trim_start();
        let (status, body) = said.split_once(' ').expect("a status");
        answers.push((call.clone(), status.parse().expect("a status"), body.to_owned()));
    }
    answers
}

// The same calls answer a member and refuse someone who was one.
pub async fn is_a_member(person: &Computer, team: TeamId) {
    let answers = answers_to(person, team).await;
    let statuses: Vec<u16> = answers.iter().map(|(_, status, _)| *status).collect();
    // The two that serve items in the clear are over for everyone.
    assert_eq!(statuses, [200, 200, 410, 409, 200], "{answers:?}");
    assert!(answers[0].2.contains(&ScopeName::Team(team).wire()), "{answers:?}");
}

pub async fn is_turned_away(person: &Computer, team: TeamId) {
    let answers = answers_to(person, team).await;
    let statuses: Vec<u16> = answers.iter().map(|(_, status, _)| *status).collect();
    assert_eq!(statuses, [200, 404, 404, 404, 404], "{answers:?}");
    assert!(!answers[0].2.contains(&ScopeName::Team(team).wire()), "{answers:?}");
}

async fn shows_nothing(name: &str, team: TeamId, library: &Library, computer: &Computer) {
    let who = &computer.user.email;
    let teams = computer.sync().team_library().await.expect("the teams");
    for seen in teams.iter().filter(|seen| seen.team == team) {
        assert!(seen.items.is_empty(), "{name}: {who} still sees {:?}", seen.items);
    }
    for connection in &library.connections {
        let id = connection.id.hyphenated().to_string();
        let secrets = computer.sync().team_connection_secrets(team, id).await;
        assert!(
            secrets.is_ok_and(|secrets| secrets.is_empty()),
            "{name}: {who} still opens a secret"
        );
    }
}

pub fn went_up(published: &TeamPublish) {
    assert_eq!(
        (published.unsent, published.conflicts, published.problem.as_deref()),
        (0, 0, None),
        "{published:?}"
    );
    assert_eq!(published.secrets_left_out, None);
}

pub async fn keys(computer: &Computer, team: TeamId) -> TeamKeys {
    computer.keys().team_keys(team).await.expect("the team's keys")
}

pub async fn version(computer: &Computer, team: TeamId) -> u32 {
    keys(computer, team).await.version.map_or(0, Version::get)
}

pub async fn encryption(computer: &Computer, team: TeamId) -> Option<TeamEncryption> {
    team_seen(computer, team).await.and_then(|seen| seen.encryption)
}

pub async fn conversion(owner: &Computer, team: TeamId) -> TeamConversion {
    owner
        .sync()
        .team_conversion(team)
        .await
        .expect("the conversion")
        .expect("a team being encrypted")
}

// The conversion runs in the passes, one push of old items at a time.
pub async fn convert_to_the_end(owner: &Computer, team: TeamId) {
    let undecided = convert_until_asked(owner, team).await;
    assert!(undecided.is_empty(), "{undecided:?}");
}

// Up to what only the owner can answer, or the end when nothing is.
pub async fn convert_until_asked(owner: &Computer, team: TeamId) -> Vec<TeamUndecidedItem> {
    for _ in 0..20 {
        owner.pass().await;
        let view = conversion(owner, team).await;
        match view.phase {
            TeamConversionPhase::WaitingForDecisions => return view.undecided,
            TeamConversionPhase::Done => {
                owner.pass().await;
                assert_eq!(encryption(owner, team).await, Some(TeamEncryption::Sealed));
                return Vec::new();
            }
            _ => {}
        }
    }
    panic!("the conversion never ended: {:?}", conversion(owner, team).await);
}

pub async fn decide(owner: &Computer, team: TeamId, item: &TeamUndecidedItem, keep: bool) {
    let decision = TeamItemDecision {
        kind: item.kind.clone(),
        id: item.id.clone(),
        digest: item.digest.clone(),
        keep,
    };
    owner
        .sync()
        .decide_team_items(team, vec![decision])
        .await
        .expect("the owner's answer");
}

// Everyone the owner is shown before turning it on, whom the start names back.
pub async fn at_risk(owner: &Computer, team: TeamId) -> Vec<AccountId> {
    let ready = owner
        .sync()
        .team_encryption_readiness(team)
        .await
        .expect("the readiness");
    assert!(ready.blockers.is_empty(), "{:?}", ready.blockers);
    ready.people.into_iter().map(|person| person.account).collect()
}
