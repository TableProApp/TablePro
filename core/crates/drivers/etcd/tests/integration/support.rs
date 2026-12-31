//! What the etcd integration modules share: a target over the fixture's
//! address, one-line calls, and a sink that keeps what it gets.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use secrecy::SecretString;
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    EditorSession, EditorSessionOptions, LivenessPolicy, NetworkEndpoint, NetworkTarget, ResultEvent, ResultSink,
    RunOptions, RunSummary, SinkFlow, TlsConfig, Transport, UserSql, Value, WorkspaceSettings,
};
use tablepro_driver_etcd::EtcdDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::EtcdFixture;
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const CALL: Duration = Duration::from_secs(30);

pub fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

/// A key prefix no other test uses, so tests sharing a server never meet.
pub fn unique(prefix: &str) -> String {
    let suffix = uuid_like();
    format!("/tp/{prefix}/{suffix}")
}

fn uuid_like() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("{nanos:x}")
}

pub fn direct(host: &str, port: u16, liveness: &LivenessPolicy) -> Arc<dyn Transport> {
    let endpoint = NetworkEndpoint::new(host, port).expect("a valid endpoint");
    Arc::new(DirectTcpTransport::new(endpoint, liveness))
}

pub fn no_auth() -> Credentials {
    Credentials::Password {
        username: String::new(),
        password: SecretString::from(String::new()),
    }
}

pub fn options_over(
    transport: Arc<dyn Transport>,
    credentials: Credentials,
    tls: TlsConfig,
    settings: WorkspaceSettings,
    liveness: LivenessPolicy,
) -> ConnectOptions {
    ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport,
            credentials,
            database: None,
            tls,
            options: Default::default(),
        }),
        workspace_settings: settings,
        liveness,
        environment: ConnectEnvironment::new("test"),
    }
}

pub async fn start() -> EtcdFixture {
    EtcdFixture::start().await.expect("an etcd container")
}

pub fn fixture_options(fixture: &EtcdFixture) -> ConnectOptions {
    let liveness = test_liveness();
    options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        no_auth(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        liveness,
    )
}

pub async fn connect(fixture: &EtcdFixture) -> Arc<dyn Connection> {
    EtcdDriver
        .connect(fixture_options(fixture), CancellationToken::new())
        .await
        .expect("a connection")
}

pub async fn editor(connection: &dyn Connection) -> Arc<dyn EditorSession> {
    connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .expect("an editor session")
}

pub async fn run(session: &dyn EditorSession, text: &str) -> (RunSummary, Vec<ResultEvent>) {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let summary = session
        .run(
            UserSql::new(text),
            RunOptions::new(CancellationToken::new()),
            Box::new(Keep(kept.clone())),
        )
        .await
        .expect("the session ran the text");
    let events = std::mem::take(&mut *kept.lock().unwrap_or_else(PoisonError::into_inner));
    (summary, events)
}

pub fn rows(events: &[ResultEvent]) -> Vec<Vec<Value>> {
    events
        .iter()
        .filter_map(|event| match event {
            ResultEvent::Rows(batch) => Some(batch.rows().collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

struct Keep(Arc<Mutex<Vec<ResultEvent>>>);

#[async_trait]
impl ResultSink for Keep {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(event);
        SinkFlow::Continue
    }
}
