// The three checks after every step: whoever should read an item reads its exact text, nobody else opens it, and the
// server's database holds no word of it.

use secrecy::ExposeSecret;
use tablepro_keys::encoding::{AccountId, TeamId, Version};
use tablepro_keys::envelope::EnvelopeId;
use tablepro_records::envelope::SecretKind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::ids::KindName;
use tablepro_sync::api::key_flows::{RecordToOpen, TeamFlows, TeamKeys};
use tablepro_sync::api::team_encryption::{TeamConversion, TeamConversionPhase, TeamEncryption};
use tablepro_sync::api::team_library::{TeamLibraryControl, TeamLibraryTeam, TeamPublish};

use crate::computer::Computer;
use crate::library::{Contents, Library, key, seen};
use crate::stack::{StoredRecord, in_the_database, stored};

// Someone who reads nothing of the team, and the newest version of its key they ever held: a copy sealed under that one
// was theirs to read, and one under a later version never is.
pub struct KeptOut<'a> {
    pub computer: &'a Computer,
    pub held: u64,
    // A lost computer keeps the copies it had, which nobody can take back.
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
    let expected = library.contents();
    for reader in step.reads {
        let read = contents(reader, team).await;
        assert_eq!(read, expected, "{name}: what {} reads", reader.user.email);
    }
    let records = stored(team).await;
    for person in step.kept_out {
        reads_nothing(name, team, library, person, &records).await;
    }
    let found = in_the_database(&[library.mark.clone(), library.password_mark.clone()]).await;
    assert!(found.is_empty(), "{name}: the database holds {found:?}");
}

// Of a team that is not encrypted yet, only the passwords are. That the rest is found says the search finds it.
pub async fn check_unencrypted(team: TeamId, library: &Library, name: &str, reads: &[&Computer]) {
    settle(reads).await;
    let expected = library.contents();
    for reader in reads {
        let read = contents(reader, team).await;
        assert_eq!(read, expected, "{name}: what {} reads", reader.user.email);
    }
    let found = in_the_database(&[library.mark.clone(), library.password_mark.clone()]).await;
    for place in ["public.sync_records", "pg_dump"] {
        assert!(
            found.contains(&format!("{place} {}", library.mark)),
            "{name}: the search of {place} misses what the server holds"
        );
    }
    assert!(
        !found.iter().any(|line| line.ends_with(&library.password_mark)),
        "{name}: the database holds {found:?}"
    );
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
        let password = match item.kind {
            TeamLibraryKind::Connection => password(computer, team, &item.id).await,
            TeamLibraryKind::Folder | TeamLibraryKind::Query => None,
        };
        let id = key(item.kind, &item.id);
        assert!(
            read.insert(id.clone(), seen(item.kind, &item.fields, password))
                .is_none(),
            "{} has {id} twice",
            computer.user.email
        );
    }
    read
}

async fn password(computer: &Computer, team: TeamId, connection: &str) -> Option<String> {
    computer
        .sync()
        .team_connection_secrets(team, connection.to_owned())
        .await
        .expect("the connection's secrets")
        .into_iter()
        .find(|secret| secret.kind == SecretKind::Password)
        .map(|secret| secret.value.expose_secret().to_owned())
}

async fn reads_nothing(name: &str, team: TeamId, library: &Library, person: &KeptOut<'_>, records: &[StoredRecord]) {
    let computer = person.computer;
    let who = &computer.user.email;
    // A computer whose device row or keys went answers an error, and shows nothing either.
    let _ = computer.try_pass().await;
    if !person.lost {
        shows_nothing(name, team, library, computer).await;
    }
    // Even with a copy of the database in hand.
    let mut tried = 0;
    for record in records
        .iter()
        .filter(|record| kv(record).is_some_and(|kv| kv > person.held))
    {
        assert!(
            !opens(computer, team, record).await,
            "{name}: {who} opens {} {}",
            record.kind,
            record.record_id
        );
        tried += 1;
    }
    assert!(tried > 0, "{name}: the server holds nothing {who} never had the key of");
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
            "{name}: {who} still opens a password"
        );
    }
}

// The team key version a stored item or password is sealed under; None for the key objects.
fn kv(record: &StoredRecord) -> Option<u64> {
    let sealed = record.kind.starts_with("library_") || record.kind == "secret_envelope";
    sealed.then(|| record.fields["kv"].as_u64()).flatten()
}

async fn opens(computer: &Computer, team: TeamId, record: &StoredRecord) -> bool {
    if record.kind == "secret_envelope" {
        let id = EnvelopeId::parse(&record.record_id).expect("an envelope's id");
        return computer
            .keys()
            .open_held_team_envelope(team, id, record.fields.clone())
            .await
            .is_ok();
    }
    let copy = RecordToOpen {
        kind: KindName::parse(&record.kind).expect("a kind"),
        wire_id: record.record_id.clone(),
        fields: record.fields.clone(),
    };
    computer
        .keys()
        .open_team_records(team, vec![copy])
        .await
        .is_ok_and(|opened| opened.records.iter().any(Result::is_ok))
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

pub async fn version(computer: &Computer, team: TeamId) -> u64 {
    keys(computer, team).await.version.map_or(0, number)
}

fn number(version: Version) -> u64 {
    u64::from(version.get())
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
    for _ in 0..20 {
        owner.pass().await;
        let view = conversion(owner, team).await;
        assert!(view.undecided.is_empty(), "{view:?}");
        if view.phase == TeamConversionPhase::Done {
            owner.pass().await;
            assert_eq!(encryption(owner, team).await, Some(TeamEncryption::Sealed));
            return;
        }
    }
    panic!("the conversion never ended: {:?}", conversion(owner, team).await);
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
