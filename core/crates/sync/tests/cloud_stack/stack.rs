// The stack's side of the rehearsal: its team, its database and its server, through the node scripts beside the
// portal's.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use tablepro_keys::encoding::TeamId;
use tablepro_sync::api::ids::ScopeName;
use uuid::Uuid;

use crate::way_in::{Browser, User, node, random_hex};

async fn run(script: &str, step: &str, variables: &[(&str, &str)]) {
    let status = node(script)
        .arg(step)
        .envs(variables.iter().copied())
        .status()
        .await
        .expect("node ran");
    assert!(status.success(), "{script} {step} failed: {status}");
}

async fn answer(script: &str, step: &str, variables: &[(&str, &str)]) -> String {
    let output = scratch();
    let written = output.display().to_string();
    let mut all = variables.to_vec();
    all.push(("TABLEPRO_CLOUD_OUTPUT", &written));
    run(script, step, &all).await;
    taken(&output)
}

fn scratch() -> PathBuf {
    std::env::temp_dir().join(format!("tablepro-rehearsal-{}", random_hex(8)))
}

fn taken(output: &Path) -> String {
    let text = std::fs::read_to_string(output).expect("the script's answer");
    std::fs::remove_file(output).expect("the script's answer, removed");
    text
}

// The owner's team, with each of the others as an editor.
pub async fn team_of(owner: &User, editors: &[&User]) -> TeamId {
    let members: Vec<String> = editors.iter().map(|user| format!("{} editor", user.email)).collect();
    let team = answer(
        "seed.cjs",
        "team",
        &[
            ("TABLEPRO_CLOUD_EMAIL", &owner.email),
            ("TABLEPRO_CLOUD_MEMBER_EMAIL", &members.join("\n")),
        ],
    )
    .await;
    TeamId(Uuid::parse_str(team.trim()).expect("the team's id"))
}

pub async fn end_plan(owner: &User) {
    run("seed.cjs", "end-plan", &[("TABLEPRO_CLOUD_EMAIL", &owner.email)]).await;
}

pub enum MemberChange {
    Removed,
    Role(&'static str),
    // The member becomes the owner.
    Owner,
}

// On the team's page of the portal, by whoever `browser` is signed in as.
pub async fn change_member(browser: &Browser, team: TeamId, member: &User, change: MemberChange) {
    let (step, role) = match change {
        MemberChange::Removed => ("remove-member", ""),
        MemberChange::Role(role) => ("member-role", role),
        MemberChange::Owner => ("transfer-team", ""),
    };
    let status = browser
        .portal(step)
        .env("TABLEPRO_CLOUD_TEAM", ScopeName::Team(team).wire())
        .env("TABLEPRO_CLOUD_MEMBER_EMAIL", &member.email)
        .env("TABLEPRO_CLOUD_MEMBER_ROLE", role)
        .status()
        .await
        .expect("the browser ran");
    assert!(status.success(), "{step} failed in the portal: {status}");
}

// What the portal's own calls answer, a line each.
pub async fn portal_answers(person: &Browser, calls: &[String]) -> Vec<String> {
    let output = scratch();
    let status = person
        .portal("call")
        .env("TABLEPRO_CLOUD_CALLS", calls.join("\n"))
        .env("TABLEPRO_CLOUD_OUTPUT", &output)
        .status()
        .await
        .expect("the browser ran");
    assert!(status.success(), "the portal was not asked: {status}");
    taken(&output).lines().map(str::to_owned).collect()
}

// `table needle` for every table that holds one, and `pg_dump needle` for a dump of the whole database: in the clear, in
// hex or in base64.
pub async fn in_the_database(needles: &[String]) -> Vec<String> {
    let found = answer(
        "database.cjs",
        "scan",
        &[("TABLEPRO_CLOUD_NEEDLES", &needles.join("\n"))],
    )
    .await;
    found.lines().map(str::to_owned).collect()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StoredRecord {
    pub kind: String,
    pub record_id: String,
    pub fields: Value,
    pub deleted: bool,
}

// The team's live records and key objects, oldest write first.
pub async fn stored(team: TeamId) -> Vec<StoredRecord> {
    let id = team.0.hyphenated().to_string();
    let records = answer("database.cjs", "records", &[("TABLEPRO_CLOUD_TEAM_ID", &id)]).await;
    serde_json::from_str(&records).expect("the team's records")
}

// The same of the account's own scope.
pub async fn stored_of(user: &User) -> Vec<StoredRecord> {
    let email = [("TABLEPRO_CLOUD_EMAIL", user.email.as_str())];
    let records = answer("database.cjs", "account-records", &email).await;
    serde_json::from_str(&records).expect("the account's records")
}

// The server's word that the team was never encrypted, over the encrypted rows it still has.
pub async fn library_off(team: TeamId) {
    let id = team.0.hyphenated().to_string();
    run("database.cjs", "library-off", &[("TABLEPRO_CLOUD_TEAM_ID", &id)]).await;
}

pub struct Backup(tempfile::TempDir);

impl Backup {
    pub async fn taken() -> Self {
        let backup = Self(tempfile::tempdir().expect("a temporary directory"));
        run("database.cjs", "backup", &[("TABLEPRO_CLOUD_BACKUP", &backup.file())]).await;
        backup
    }

    fn file(&self) -> String {
        self.0.path().join("backup.dump").display().to_string()
    }
}

// A killed server. One left behind by a step that failed starts again, so the next test finds the stack as it was.
#[must_use]
pub struct ServerDown {
    started: bool,
}

pub async fn kill_server() -> ServerDown {
    run("server.mjs", "stop", &[]).await;
    ServerDown { started: false }
}

impl ServerDown {
    pub async fn start(self) {
        self.start_with(&[]).await;
    }

    // Where only these teams may turn encryption on.
    pub async fn start_open_to(self, team: TeamId) {
        let team = ScopeName::Team(team).wire();
        self.start_with(&[("TABLEPRO_CLOUD_SEALED_LIBRARY_TEAMS", &team)]).await;
    }

    async fn start_with(mut self, variables: &[(&str, &str)]) {
        run("server.mjs", "start", variables).await;
        self.started = true;
    }

    // As an operator restores it, with a new sync epoch before the server starts.
    pub async fn restore(&self, backup: &Backup) {
        run("database.cjs", "restore", &[("TABLEPRO_CLOUD_BACKUP", &backup.file())]).await;
        run("server.mjs", "new-epoch", &[]).await;
    }
}

impl Drop for ServerDown {
    fn drop(&mut self) {
        if self.started {
            return;
        }
        // It says so itself when the server does not start.
        let _ = node("server.mjs").arg("start").as_std_mut().status();
    }
}

// Starts the server again with the stack's own settings when a test that gave it others ends, or fails.
pub struct SettingsPutBack;

impl Drop for SettingsPutBack {
    fn drop(&mut self) {
        for step in ["stop", "start"] {
            let _ = node("server.mjs").arg(step).as_std_mut().status();
        }
    }
}
