use std::sync::Arc;

use tablepro_core::LivenessPolicy;
use tablepro_session::connect::SshTunnel;
use tablepro_session::fakes::{FakeConnector, FakeCredentialSource};
use tablepro_session::runtime::Tasks;
use tablepro_session::{ConnectRequest, CredentialSource, DefaultDeadlines, Session, SessionDeps};
use tablepro_test_support::ConnectionScript;

// A session of a network server whose connection answers from `script`.
pub(crate) fn started(script: ConnectionScript) -> (Arc<Session>, Tasks) {
    let request = FakeConnector::network_request("db.example", 5432).expect("a request");
    started_with(request, script, Arc::new(FakeCredentialSource::new()))
}

// A session of `request`, whose connection answers from `script` and whose reconnects read `credentials`.
pub(crate) fn started_with(
    request: ConnectRequest,
    script: ConnectionScript,
    credentials: Arc<dyn CredentialSource>,
) -> (Arc<Session>, Tasks) {
    started_through(request, script, credentials, None, FakeConnector::new([]))
}

// As started_with, with the connection running through `tunnel`, and its reconnects answered by `connector`.
#[expect(
    clippy::disallowed_methods,
    reason = "a test is already inside its own runtime; production code takes the handle from AppRuntime"
)]
pub(crate) fn started_through(
    request: ConnectRequest,
    script: ConnectionScript,
    credentials: Arc<dyn CredentialSource>,
    tunnel: Option<Arc<dyn SshTunnel>>,
    connector: FakeConnector,
) -> (Arc<Session>, Tasks) {
    let tasks = Tasks::new(tokio::runtime::Handle::current());
    let (pending, _) = FakeConnector::pending_session_through(request, script, tunnel);
    let session = Session::start(
        pending,
        SessionDeps {
            connector: Arc::new(connector),
            credentials,
            deadlines: Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)),
            tasks: tasks.clone(),
            prompter: None,
        },
    );
    (session, tasks)
}
