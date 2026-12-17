use std::sync::Weak;

use tablepro_test_support::ConnectionScript;

use super::*;
use crate::fakes::{FakeConnector, FakeCredentialSource, FakeEstablish, FakeShellTunnel};
use crate::health::{MonitorSignal, SessionHealth};
use crate::operation::DefaultDeadlines;
use crate::session::SessionDeps;
use crate::test_support::paused_tasks;

const SIZE: PtySize = PtySize {
    cols: 120,
    rows: 40,
    pixel_width: 960,
    pixel_height: 640,
};

fn started(tunnel: Option<Arc<FakeShellTunnel>>, script: ConnectionScript, reconnects: FakeConnector) -> Arc<Session> {
    let (pending, _) = FakeConnector::pending_session_through(
        FakeConnector::request().unwrap(),
        script,
        tunnel.map(|tunnel| tunnel as Arc<dyn SshTunnel>),
    );
    Session::start(
        pending,
        SessionDeps {
            connector: Arc::new(reconnects),
            credentials: Arc::new(FakeCredentialSource::new()),
            deadlines: Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)),
            tasks: paused_tasks(),
            prompter: None,
        },
    )
}

fn tunnelled() -> (Arc<Session>, Arc<FakeShellTunnel>) {
    let tunnel = FakeShellTunnel::new();
    let session = started(
        Some(tunnel.clone()),
        ConnectionScript::default(),
        FakeConnector::new([]),
    );
    (session, tunnel)
}

async fn opened(session: &Arc<Session>) -> SshShell {
    session.open_ssh_shell(SIZE, || true).await.unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_shell_opens_on_the_connection_s_own_tunnel_at_the_size_asked_for() {
    let (session, tunnel) = tunnelled();

    let shell = opened(&session).await;

    let shells = tunnel.shells();
    assert_eq!(shells.len(), 1);
    assert_eq!(shells[0].0, SIZE);
    assert!(!shells[0].1.is_closed());
    drop(shell);
    assert!(shells[0].1.is_closed(), "a shell let go stayed open");
}

#[tokio::test(start_paused = true)]
async fn a_session_that_may_not_open_one_says_why_and_asks_nobody() {
    let refused = async |session: &Arc<Session>| {
        session
            .open_ssh_shell(SIZE, || panic!("asked the caller"))
            .await
            .unwrap_err()
    };
    let direct = started(None, ConnectionScript::default(), FakeConnector::new([]));
    assert_eq!(refused(&direct).await, SessionShellError::NoTunnel);

    let tunnel = FakeShellTunnel::new();
    let read_only = ConnectionScript {
        read_only: true,
        ..ConnectionScript::default()
    };
    let read_only = started(Some(tunnel.clone()), read_only, FakeConnector::new([]));
    assert_eq!(refused(&read_only).await, SessionShellError::ReadOnly);
    assert!(tunnel.shells().is_empty());

    let (closed, tunnel) = tunnelled();
    closed.begin_shutdown().await.unwrap();
    assert_eq!(refused(&closed).await, SessionShellError::Closed);
    assert!(tunnel.shells().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_last_word_before_the_shell_is_the_session_s_then_the_caller_s() {
    let (session, tunnel) = tunnelled();
    let refused = session.open_ssh_shell(SIZE, || false).await.unwrap_err();
    assert_eq!(refused, SessionShellError::Shell(SshShellError::NotPermitted));

    let closing = Arc::clone(&session);
    tunnel.before_permit(move || drop(closing.begin_shutdown()));
    let refused = session
        .open_ssh_shell(SIZE, || panic!("asked the caller of a closed session"))
        .await
        .unwrap_err();
    assert_eq!(refused, SessionShellError::Closed);
    assert!(tunnel.shells().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_s_refusal_keeps_its_code() {
    let (session, tunnel) = tunnelled();
    tunnel.refuse(SshShellError::ShellRefused);

    let refused = session.open_ssh_shell(SIZE, || true).await.unwrap_err();

    assert_eq!(refused.code(), "ssh_shell.refused");
}

#[tokio::test(start_paused = true)]
async fn a_disconnect_ends_the_shell_and_reports_it_lost() {
    let (session, tunnel) = tunnelled();
    let shell = opened(&session).await;

    session.begin_shutdown().await.unwrap();

    assert!(shell.end.clone().lost().await);
    assert!(tunnel.shells()[0].1.is_closed());
}

#[tokio::test(start_paused = true)]
async fn a_lost_ssh_session_ends_the_shell_even_when_the_shell_exits_first() {
    let (session, tunnel) = tunnelled();
    let shell = opened(&session).await;
    tunnel.close();
    assert!(shell.end.clone().lost().await);
    assert!(tunnel.shells()[0].1.is_closed());

    let (session, tunnel) = tunnelled();
    let shell = opened(&session).await;
    let lost = shell.end.clone().lost();
    drop(shell.hold);
    tokio::time::sleep(LOSS_WAIT / 2).await;
    tunnel.close();
    assert!(lost.await, "ssh's exit hid the lost session");
}

// Only ssh's own 255, or no status at all, waits to see whether the session went with it.
#[tokio::test(start_paused = true)]
async fn a_reported_exit_stands_even_when_the_ssh_session_ends_right_after() {
    for (code, signal, lost) in [
        (Some(0), None, false),
        (Some(7), None, false),
        (None, Some(15), false),
        (Some(255), None, true),
    ] {
        let (session, tunnel) = tunnelled();
        let shell = opened(&session).await;
        let ended = shell.end.clone().lost();
        tunnel.shells()[0].1.end(code, signal);

        drop(shell.hold);
        tunnel.close();

        assert_eq!(ended.await, lost, "{code:?} {signal:?}");
    }
}

// The terminal lets the shell go a moment after it exited, and the session may end in that moment.
#[tokio::test(start_paused = true)]
async fn a_reported_exit_stands_when_the_session_ends_before_the_terminal_lets_the_shell_go() {
    let (session, tunnel) = tunnelled();
    let shell = opened(&session).await;
    tunnel.shells()[0].1.end(Some(0), None);
    tunnel.close();
    assert!(
        !shell.end.clone().lost().await,
        "a closed tunnel hid the shell's own exit"
    );

    let (session, tunnel) = tunnelled();
    let shell = opened(&session).await;
    tunnel.shells()[0].1.end(Some(0), None);
    session.begin_shutdown().await.unwrap();
    assert!(!shell.end.clone().lost().await, "a disconnect hid the shell's own exit");
    drop(shell.hold);

    let (session, tunnel) = tunnelled();
    let shell = opened(&session).await;
    tunnel.shells()[0].1.end(Some(255), None);
    tunnel.close();
    assert!(shell.end.clone().lost().await, "ssh's 255 hid the lost session");
}

#[tokio::test(start_paused = true)]
async fn a_shell_that_exits_by_itself_is_not_lost_and_lets_the_tunnel_go() {
    let (session, tunnel) = tunnelled();
    let shell = opened(&session).await;
    let held = Arc::strong_count(&tunnel);
    let lost = shell.end.clone().lost();

    drop(shell.hold);

    assert!(!lost.await);
    tokio::task::yield_now().await;
    assert_eq!(Arc::strong_count(&tunnel), held - 1);
}

// The database restarting is the reason to have the shell open.
#[tokio::test(start_paused = true)]
async fn a_shell_opens_and_stays_while_the_database_is_away() {
    let tunnel = FakeShellTunnel::new();
    let session = started(
        Some(tunnel.clone()),
        ConnectionScript::default(),
        FakeConnector::new([]).always(FakeEstablish::UntilCancelled),
    );
    let mut health = session.health();
    let before = opened(&session).await;

    session.signal(MonitorSignal::RetryNow);
    health
        .wait_for(|health| matches!(health, SessionHealth::Reconnecting { .. }))
        .await
        .unwrap();
    let during = opened(&session).await;

    assert_eq!(tunnel.shells().len(), 2);
    assert!(tunnel.shells().iter().all(|(_, shell)| !shell.is_closed()));
    drop((before, during));
}

#[tokio::test(start_paused = true)]
async fn a_shell_holds_its_ssh_session_past_a_reconnect_and_no_longer_than_it_runs() {
    let session = started(
        Some(FakeShellTunnel::new()),
        ConnectionScript::default(),
        FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
    );
    let old: Weak<dyn SshTunnel> = Arc::downgrade(&session.shell_tunnel().unwrap());
    let shell = opened(&session).await;
    let mut changes = session.link_changes();

    session.signal(MonitorSignal::RetryNow);
    changes.changed().await.unwrap();
    tokio::time::sleep(LivenessPolicy::DESKTOP.close_timeout).await;

    assert!(old.upgrade().is_some(), "the reconnect ended the shell's SSH session");
    let lost = shell.end.clone().lost();
    drop(shell.hold);
    assert!(!lost.await);
    tokio::task::yield_now().await;
    assert!(old.upgrade().is_none(), "the shell's exit left its SSH session up");
}
