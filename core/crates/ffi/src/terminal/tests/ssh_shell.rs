// A shell on a session's SSH host, which the test plays: what the app is offered, what it draws, types and resizes,
// and how each end reaches it.

use tablepro_core::SshFailure;
use tablepro_session::fakes::FakeShellTunnel;
use tablepro_session::{MonitorSignal, SessionHealth};
use tablepro_ssh::SshShellError;

use super::*;

fn on_bastion(script: ConnectionScript, reconnects: FakeConnector) -> (DatabaseSession, Arc<FakeShellTunnel>) {
    let tunnel = FakeShellTunnel::new();
    let (session, tasks) = started_through(
        tunnelled("postgres"),
        script,
        Arc::new(FakeCredentialSource::new()),
        Some(tunnel.clone()),
        reconnects,
    );
    (DatabaseSession::new(session, tasks), tunnel)
}

fn online() -> (DatabaseSession, Arc<FakeShellTunnel>) {
    on_bastion(ConnectionScript::default(), FakeConnector::new([]))
}

async fn opened(session: &DatabaseSession) -> (Arc<TerminalSession>, Receiver<String>) {
    let (wake, wakes) = listener();
    let opened = session
        .open_ssh_shell_terminal(sample_ssh_shell(false), wake, None)
        .await
        .unwrap();
    (opened, wakes)
}

async fn refused(session: &DatabaseSession, cancel: Option<Arc<CancelToken>>) -> String {
    session
        .open_ssh_shell_terminal(sample_ssh_shell(false), listener().0, cancel)
        .await
        .expect_err("a refusal")
        .code()
        .to_owned()
}

async fn until_shown(session: &TerminalSession, wakes: &Receiver<String>, text: &str) {
    let deadline = Instant::now() + WAIT;
    loop {
        let shown = session.text(TerminalTextRange::Viewport).await.unwrap();
        if shown.contains(text) {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        wakes
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("{text:?} never showed: {shown:?}"));
        session.drain_events();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_on_the_ssh_host_is_drawn_typed_into_and_resized_as_any_terminal() {
    let (session, tunnel) = online();
    let offer = session.terminal_ssh_shell().unwrap().expect("an offer");
    assert_eq!(offer.destination, "deploy@bastion");
    assert_eq!(offer.gate, TerminalCliGate::Run);

    let (terminal, wakes) = opened(&session).await;
    let (size, shell) = tunnel.shells().remove(0);
    assert_eq!((size.cols, size.rows), (80, 24));
    shell.print("tp-prompt$ ");
    until_shown(&terminal, &wakes, "tp-prompt$").await;
    assert!(terminal.write_text("uptime\r".to_owned()));
    assert_eq!(shell.typed(WAIT).unwrap(), b"uptime\r");
    terminal
        .resize(TerminalSize {
            cols: 132,
            rows: 40,
            cell_width_px: 8,
            cell_height_px: 16,
        })
        .unwrap();

    let last = shell.sizes().last().map(|size| (size.cols, size.rows));
    assert_eq!(last, Some((132, 40)));
    assert_eq!(terminal.pid(), 0);
    assert_eq!(terminal.local_working_directory(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_that_exits_is_told_from_one_its_connection_took() {
    let (session, tunnel) = online();
    let (exited, wakes) = opened(&session).await;
    tunnel.shells()[0].1.end(Some(3), None);
    let (events, _) = until_exit(&exited, &wakes);
    assert!(
        matches!(events.last(), Some(TerminalEvent::Exited { exit_code: Some(3), .. })),
        "{events:?}"
    );
    assert!(!exited.connection_lost().await);

    let (disconnected, wakes) = opened(&session).await;
    session.session().begin_shutdown().await.unwrap();
    until_exit(&disconnected, &wakes);
    assert!(disconnected.connection_lost().await);

    let (session, tunnel) = online();
    let (dropped, wakes) = opened(&session).await;
    tunnel.close();
    until_exit(&dropped, &wakes);
    assert!(dropped.connection_lost().await);

    let (local, wakes) = sh("exit 0");
    until_exit(&local, &wakes);
    assert!(!local.connection_lost().await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reconnecting_session_still_offers_and_opens_one() {
    let (session, tunnel) = on_bastion(
        ConnectionScript::default(),
        FakeConnector::new([]).always(FakeEstablish::UntilCancelled),
    );
    let mut health = session.session().health();
    session.session().signal(MonitorSignal::RetryNow);
    health
        .wait_for(|health| matches!(health, SessionHealth::Reconnecting { .. }))
        .await
        .unwrap();

    assert!(session.terminal_ssh_shell().unwrap().is_some());
    let (_terminal, _) = opened(&session).await;

    assert_eq!(tunnel.shells().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn safe_mode_the_tunnel_and_the_session_decide_before_any_shell_starts() {
    let (session, tunnel) = online();
    session.session().set_safe_mode(SafeModeLevel::Alert);
    assert_eq!(
        session.terminal_ssh_shell().unwrap().unwrap().gate,
        TerminalCliGate::Confirm { asks_for_proof: false }
    );
    assert_eq!(refused(&session, None).await, "terminal.not_confirmed");
    let confirmed = session
        .open_ssh_shell_terminal(sample_ssh_shell(true), listener().0, None)
        .await;
    assert!(confirmed.is_ok());
    assert_eq!(tunnel.shells().len(), 1);

    session.session().begin_shutdown().await.unwrap();
    assert_eq!(session.terminal_ssh_shell().unwrap(), None);
    assert_eq!(refused(&session, None).await, "ffi.session_closed");
    assert_eq!(tunnel.shells().len(), 1, "a refusal still opened a shell");

    let script = ConnectionScript {
        read_only: true,
        ..ConnectionScript::default()
    };
    let (read_only, tunnel) = on_bastion(script, FakeConnector::new([]));
    assert_eq!(
        read_only.terminal_ssh_shell().unwrap().unwrap().gate,
        TerminalCliGate::Refuse
    );
    assert_eq!(refused(&read_only, None).await, "terminal.read_only_connection");
    assert!(tunnel.shells().is_empty());

    let (session, tasks) = started_with(
        FakeConnector::network_request("db.example", 5432).unwrap(),
        ConnectionScript::default(),
        Arc::new(FakeCredentialSource::new()),
    );
    let direct = DatabaseSession::new(session, tasks);
    assert_eq!(direct.terminal_ssh_shell().unwrap(), None);
    assert_eq!(refused(&direct, None).await, "ssh_shell.no_tunnel");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_size_the_terminal_refuses_starts_no_shell_on_the_server() {
    let (session, tunnel) = online();
    let mut open = sample_ssh_shell(false);
    open.size.rows = 0;

    let refused = session.open_ssh_shell_terminal(open, listener().0, None).await;

    assert_eq!(refused.expect_err("a refusal").code(), "terminal.invalid_size");
    assert!(tunnel.shells().is_empty());
}

// The level and the call are asked again right before the shell starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_while_the_server_answers_stops_the_shell_and_says_why() {
    let (session, tunnel) = online();
    let changing = Arc::clone(session.session());
    tunnel.before_permit(move || {
        changing.set_safe_mode(SafeModeLevel::Alert);
    });
    assert_eq!(refused(&session, None).await, "terminal.not_confirmed");
    session.session().set_safe_mode(SafeModeLevel::Silent);

    let cancel = CancelToken::new();
    let cancelling = Arc::clone(&cancel);
    tunnel.before_permit(move || cancelling.cancel());
    assert_eq!(refused(&session, Some(cancel)).await, "cancelled");

    assert!(tunnel.shells().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_s_refusal_and_a_failed_ssh_session_reach_the_app_with_their_codes() {
    let (session, tunnel) = online();
    tunnel.refuse(SshShellError::ShellRefused);
    assert_eq!(refused(&session, None).await, "ssh_shell.refused");

    let failure = SshFailure::MasterExited {
        status: Some(255),
        detail: "gone".into(),
    };
    let code = failure.code();
    tunnel.refuse(SshShellError::Transport(failure.into()));
    assert_eq!(refused(&session, None).await, code);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_terminal_closes_the_shell() {
    let (session, tunnel) = online();
    let (terminal, wakes) = opened(&session).await;

    terminal.close();
    until_exit(&terminal, &wakes);

    assert!(tunnel.shells()[0].1.is_closed());
    assert!(!terminal.connection_lost().await);
}
