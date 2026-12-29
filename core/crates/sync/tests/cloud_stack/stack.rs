// The stack's side of the rehearsal: its team, its database and its server, through the node scripts beside the
// portal's.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use tablepro_account::Url;
use tablepro_keys::encoding::TeamId;
use tablepro_sync::api::ids::ScopeName;
use uuid::Uuid;

use crate::way_in::{Browser, Stack, User, node, random_hex};

// Every address the rehearsal reaches has to be this machine's: it makes teams, removes people and kills the server.
pub fn private_stack() -> Stack {
    let stack = Stack::from_env();
    for url in [
        stack.account_url.clone(),
        stack.api_url.clone(),
        variable("TABLEPRO_CLOUD_MAIL_URL"),
        variable("TABLEPRO_CLOUD_DATABASE_URL"),
    ] {
        let parsed = Url::parse(&url).expect("a URL");
        let host = parsed.host_str().unwrap_or_default().to_owned();
        assert!(
            host == "localhost" || host.ends_with(".localhost") || host == "127.0.0.1" || host == "[::1]",
            "{host} is not this machine, and the rehearsal runs only against a private stack"
        );
    }
    stack
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set; see core/docs/testing.md"))
}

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

// On the team's page of the portal, as the owner does it.
pub async fn remove_member(owner: &Browser, team: TeamId, member: &User) {
    let status = owner
        .portal("remove-member")
        .env("TABLEPRO_CLOUD_TEAM", ScopeName::Team(team).wire())
        .env("TABLEPRO_CLOUD_MEMBER_EMAIL", &member.email)
        .status()
        .await
        .expect("the browser ran");
    assert!(status.success(), "the member was not removed in the portal: {status}");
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

#[derive(Debug, Clone, Deserialize)]
pub struct StoredRecord {
    pub kind: String,
    pub record_id: String,
    pub fields: Value,
}

// The team's live records and key objects, oldest write first.
pub async fn stored(team: TeamId) -> Vec<StoredRecord> {
    let id = team.0.hyphenated().to_string();
    let records = answer("database.cjs", "records", &[("TABLEPRO_CLOUD_TEAM_ID", &id)]).await;
    serde_json::from_str(&records).expect("the team's records")
}

pub async fn kill_server() {
    variable("TABLEPRO_CLOUD_REPO");
    run("server.mjs", "stop", &[]).await;
}

pub async fn start_server() {
    run("server.mjs", "start", &[]).await;
}
