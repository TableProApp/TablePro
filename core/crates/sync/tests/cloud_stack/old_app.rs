// An app from before encrypted libraries, on a second computer of a member: it signs in as any app does and sends what
// such a build sends, which is `/v2/teams/{team}/library/changes` and `/v2/sync` with no `TablePro-Sealed-Library`.

use std::sync::Arc;

use secrecy::ExposeSecret;
use serde_json::{Value, json};
use tablepro_account::{Account, AppClient};
use tablepro_keys::encoding::TeamId;
use tablepro_sync::api::ids::ScopeName;

use crate::library::Library;
use crate::way_in::{App, Browser, Machine, MemoryKeyring, Stack, User, sign_in};

const BEFORE_ENCRYPTION: App = App {
    client: AppClient::WINDOWS,
    name: "TablePro for Windows",
    version: "0.9.0",
    os: "Windows 11",
};

// What this build says of itself on every sync call.
pub const THIS_BUILD: &[(&str, &str)] = &[
    ("TablePro-Sealed-Library", "1"),
    ("TablePro-Sealed-Records", "1"),
    ("TablePro-Key-Suites", "tp1"),
];

pub async fn ask(
    account: &Account,
    headers: &[(&str, &str)],
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
) -> (u16, Value) {
    let token = account.access_token().await.expect("an access token");
    let mut request = account
        .http_client()
        .request(method, format!("{}{path}", token.api))
        .bearer_auth(token.token.expose_secret());
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    if let Some(body) = body {
        request = request.json(body);
    }
    let answer = request.send().await.expect("an answer");
    let status = answer.status().as_u16();
    let text = answer.text().await.expect("the body");
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

pub struct OldApp {
    account: Account,
    // The browser step names the machine, and the account's file lives in its folder.
    _machine: Machine,
}

pub fn scope_changes(team: TeamId) -> String {
    format!("/sync/scopes/{}/changes", ScopeName::Team(team).wire())
}

pub fn facade_changes(team: TeamId) -> String {
    format!("/teams/{}/library/changes?limit=500", ScopeName::Team(team).wire())
}

impl OldApp {
    pub async fn signed_in(stack: &Stack, user: &Arc<User>) -> Self {
        let machine = Machine::running(BEFORE_ENCRYPTION, "Old");
        let browser = Browser::new(user, &machine, false);
        let account = machine.account(stack, Arc::new(MemoryKeyring::default()), browser.clone());
        sign_in(&account, &browser).await.expect("signed in");
        Self {
            account,
            _machine: machine,
        }
    }

    async fn ask(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> (u16, Value) {
        ask(&self.account, &[], method, path, body).await
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        self.ask(reqwest::Method::GET, path, None).await
    }

    pub async fn push(&self, team: TeamId, changes: &[Value]) -> (u16, Value) {
        let path = format!("/teams/{}/library/changes", ScopeName::Team(team).wire());
        self.ask(reqwest::Method::POST, &path, Some(&json!({ "changes": changes })))
            .await
    }

    // The library as the team had it before encryption, written by this app alone.
    pub async fn publishes(&self, team: TeamId, library: &Library) {
        let folders = library.folders.iter().map(crate::library::Folder::pushed);
        let connections = library.connections.iter().map(crate::library::Connection::pushed);
        let queries = library.queries.iter().map(crate::library::Query::pushed);
        let changes: Vec<Value> = folders.chain(connections).chain(queries).collect();
        // The most one push takes.
        for part in changes.chunks(500) {
            let (status, body) = self.push(team, part).await;
            assert_eq!(status, 200, "{body}");
            let applied = body["results"]
                .as_array()
                .expect("a result per change")
                .iter()
                .filter(|result| result["status"] == "applied")
                .count();
            assert_eq!(applied, part.len(), "{body}");
        }
    }

    pub async fn deletes_query(&self, team: TeamId, id: uuid::Uuid) {
        let change =
            json!({"kind": "query", "client_id": id.hyphenated().to_string(), "op": "delete", "base_version": 1});
        let (status, body) = self.push(team, &[change]).await;
        assert_eq!(
            (status, &body["results"][0]["status"]),
            (200, &json!("applied")),
            "{body}"
        );
    }

    // Before the start the two reads `is_shut_out` makes answer the library, so a wrong path cannot pass for a refusal.
    pub async fn is_let_in(&self, team: TeamId, mark: &str) {
        let scope = ScopeName::Team(team).wire();
        let (_, scopes) = self.get("/sync/scopes").await;
        assert!(scopes.to_string().contains(&scope), "{scopes}");
        for path in [scope_changes(team), facade_changes(team)] {
            let (status, body) = self.get(&path).await;
            assert_eq!(status, 200, "{path}: {body}");
            assert!(body.to_string().contains(mark), "{path}: {body}");
        }
    }

    // Everything it asks is refused, and no refusal says a word of the library.
    pub async fn is_shut_out(&self, step: &str, team: TeamId, library: &Library) {
        let scope = ScopeName::Team(team).wire();
        let (status, scopes) = self.get("/sync/scopes").await;
        assert_eq!(status, 200, "{step}: {scopes}");
        assert!(
            !scopes.to_string().contains(&scope),
            "{step}: it is still told of the team"
        );
        let mut said = scopes.to_string();

        let pulled = self.get(&scope_changes(team)).await;
        assert_eq!(pulled.0, 404, "{step}: {}", pulled.1);

        let listed = self.get(&facade_changes(team)).await;
        assert_eq!(listed.0, 410, "{step}: {}", listed.1);
        assert!(listed.1.to_string().contains("library_sealed"), "{step}: {}", listed.1);

        let mut written = Library::new();
        written.add_query("Written by an old app", None);
        let push = self.push(team, &[written.queries[0].pushed()]).await;
        assert_eq!(push.0, 503, "{step}: {}", push.1);
        assert!(push.1.to_string().contains("library_sealed"), "{step}: {}", push.1);

        for (_, body) in [pulled, listed, push] {
            said.push_str(&body.to_string());
        }
        assert!(!said.contains(&library.mark), "{step}: a refusal says a word of it");
        let kept = crate::stack::in_the_database(&[written.mark]).await;
        assert!(kept.is_empty(), "{step}: the refused item is in {kept:?}");
    }
}
