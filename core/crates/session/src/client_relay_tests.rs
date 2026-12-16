use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{LivenessPolicy, NetworkEndpoint, SafeModeLevel};
use tablepro_net::DirectTcpTransport;
use tablepro_ssh::{SshAuth, SshConfig, SshDestination};
use tablepro_test_support::{ConnectionScript, FakeConnection};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::fakes::{FakeConnector, FakeCredentialSource};
use crate::link::EstablishedConnection;
use crate::operation::DefaultDeadlines;
use crate::test_support::paused_tasks;
use crate::{RequestTarget, Session, SessionDeps};

const WAIT: Duration = Duration::from_secs(10);

// Answers each read with its name and what it read.
async fn server(name: &'static [u8]) -> NetworkEndpoint {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let tasks = paused_tasks();
    let each = tasks.clone();
    drop(tasks.spawn_task(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            drop(each.spawn_task(async move {
                let mut buffer = [0_u8; 64];
                while let Ok(read) = stream.read(&mut buffer).await {
                    if read == 0 {
                        return;
                    }
                    let mut reply = name.to_vec();
                    reply.extend_from_slice(&buffer[..read]);
                    if stream.write_all(&reply).await.is_err() {
                        return;
                    }
                }
            }));
        }
    }));
    NetworkEndpoint::new("127.0.0.1", port).unwrap()
}

fn through(endpoint: NetworkEndpoint) -> EstablishedConnection {
    EstablishedConnection {
        connection: Arc::new(FakeConnection::new(ConnectionScript::default())),
        ssh_session: None,
        ssh_transport: Some(Arc::new(DirectTcpTransport::new(endpoint, &LivenessPolicy::DESKTOP))),
    }
}

async fn relay(peer: RelayPeer) -> (ClientRelay, Arc<ConnectionLink>, CancellationToken) {
    let link = Arc::new(ConnectionLink::new(through(server(b"a:").await)));
    let ended = CancellationToken::new();
    let relay = ClientRelay::start(link.clone(), ended.clone(), peer, &paused_tasks()).unwrap();
    (relay, link, ended)
}

async fn dial(relay: &ClientRelay) -> TcpStream {
    TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap()
}

// What the server says back; empty once the relay closed the connection instead.
#[cfg(target_os = "linux")]
async fn ask(stream: &mut TcpStream, message: &[u8]) -> Vec<u8> {
    let _ = stream.write_all(message).await;
    let mut buffer = [0_u8; 64];
    let read = tokio::time::timeout(WAIT, stream.read(&mut buffer))
        .await
        .unwrap()
        .unwrap_or(0);
    buffer[..read].to_vec()
}

#[cfg(target_os = "linux")]
#[expect(
    clippy::disallowed_methods,
    reason = "a process of this user that is not the client; what it runs does not matter"
)]
fn another_process() -> std::process::Child {
    std::process::Command::new("sleep")
        .arg("30")
        .stdin(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_connection_the_client_opens_reaches_the_server() {
    let (relay, _link, _ended) = relay(RelayPeer::Process).await;
    relay.admit(std::process::id());

    let mut client = dial(&relay).await;

    assert_eq!(ask(&mut client, b"ping").await, b"a:ping");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_connection_opened_before_the_client_is_known_waits_for_it() {
    let (relay, _link, _ended) = relay(RelayPeer::Process).await;
    let mut client = dial(&relay).await;
    client.write_all(b"early").await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;

    relay.admit(std::process::id());

    let mut buffer = [0_u8; 64];
    let read = tokio::time::timeout(WAIT, client.read(&mut buffer))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buffer[..read], b"a:early");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_process_that_is_not_the_client_is_refused() {
    let (relay, _link, _ended) = relay(RelayPeer::Process).await;
    let mut other = another_process();
    relay.admit(other.id());

    let mut client = dial(&relay).await;
    let answer = ask(&mut client, b"ping").await;

    let _ = other.kill();
    let _ = other.wait();
    assert!(answer.is_empty(), "{answer:?}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_user_relay_takes_any_process_of_this_user() {
    let (relay, _link, _ended) = relay(RelayPeer::User).await;
    let mut other = another_process();
    relay.admit(other.id());

    let mut client = dial(&relay).await;
    let answer = ask(&mut client, b"ping").await;

    let _ = other.kill();
    let _ = other.wait();
    assert_eq!(answer, b"a:ping");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_replaced_link_ends_its_connections_and_the_next_reaches_the_new_one() {
    let (relay, link, _ended) = relay(RelayPeer::Process).await;
    relay.admit(std::process::id());
    let mut first = dial(&relay).await;
    assert_eq!(ask(&mut first, b"1").await, b"a:1");

    let (_, retired) = link.replace(through(server(b"b:").await));
    drop(retired);

    assert!(ask(&mut first, b"2").await.is_empty());
    let mut second = dial(&relay).await;
    assert_eq!(ask(&mut second, b"3").await, b"b:3");
}

#[tokio::test]
async fn the_relay_is_lost_when_its_session_ends_and_not_when_its_owner_drops_it() {
    let (ended_relay, _link, ended) = relay(RelayPeer::Process).await;
    let lost = ended_relay.lost();
    ended.cancel();
    assert!(tokio::time::timeout(WAIT, lost).await.unwrap());

    let (dropped, _link, _ended) = relay(RelayPeer::Process).await;
    let lost = dropped.lost();
    drop(dropped);
    assert!(!tokio::time::timeout(WAIT, lost).await.unwrap());
}

// The runtime goes before the relay's task ever ran on it.
#[test]
fn a_relay_whose_runtime_shut_down_before_it_ran_is_lost() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let endpoint = NetworkEndpoint::new("127.0.0.1", 5432).unwrap();
    let link = Arc::new(ConnectionLink::new(through(endpoint)));
    let tasks = Tasks::new(runtime.handle().clone());
    let relay = ClientRelay::start(link, CancellationToken::new(), RelayPeer::Process, &tasks).unwrap();

    drop(runtime);

    let after = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let lost = after.block_on(async { tokio::time::timeout(WAIT, relay.lost()).await });
    assert_eq!(lost, Ok(true));
}

#[tokio::test]
async fn a_connection_past_those_waiting_for_their_check_is_closed_at_once() {
    let (relay, _link, _ended) = relay(RelayPeer::Process).await;
    let mut waiting = Vec::new();
    for _ in 0..PENDING_LIMIT {
        waiting.push(dial(&relay).await);
    }

    closes(&relay).await;
    drop(waiting);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_connection_past_those_it_carries_is_closed_at_once() {
    let (relay, _link, _ended) = relay(RelayPeer::Process).await;
    relay.admit(std::process::id());
    let mut carried = Vec::new();
    for _ in 0..CARRIED_LIMIT {
        let mut client = dial(&relay).await;
        assert_eq!(ask(&mut client, b"up").await, b"a:up");
        carried.push(client);
    }

    let mut past = dial(&relay).await;

    assert!(ask(&mut past, b"up").await.is_empty());
    drop(carried);
}

// Closed at once rather than waiting the 10 s a connection gives its client.
async fn closes(relay: &ClientRelay) {
    let mut stream = dial(relay).await;
    let mut buffer = [0_u8; 8];
    let read = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer)).await;
    assert!(matches!(read, Ok(Ok(0) | Err(_))), "{read:?}");
}

// The client could still dial while it ends, so another program must not get the port before it exited.
#[tokio::test]
async fn a_relay_its_session_ended_keeps_its_port_until_the_client_exits() {
    let (relay, _link, ended) = relay(RelayPeer::Process).await;
    let port = relay.port();
    let hold = relay.client_hold();
    let lost = relay.lost();

    ended.cancel();
    assert!(tokio::time::timeout(WAIT, lost).await.unwrap());
    closes(&relay).await;
    drop(relay);
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_ok());

    drop(hold);
    refuses(port).await;
}

#[tokio::test]
async fn the_clients_exit_stops_the_relay_as_its_owner_would() {
    let (relay, _link, _ended) = relay(RelayPeer::Process).await;
    let port = relay.port();
    let lost = relay.lost();

    drop(relay.client_hold());

    assert!(!tokio::time::timeout(WAIT, lost).await.unwrap());
    closes(&relay).await;
    drop(relay);
    refuses(port).await;
}

#[tokio::test]
async fn a_dropped_relay_closes_its_port() {
    let (relay, _link, _ended) = relay(RelayPeer::Process).await;
    let port = relay.port();

    drop(relay);

    refuses(port).await;
}

async fn refuses(port: u16) {
    let refused = async {
        while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(WAIT, refused).await.unwrap();
}

fn deps() -> SessionDeps {
    SessionDeps {
        connector: Arc::new(FakeConnector::new([])),
        credentials: Arc::new(FakeCredentialSource::new()),
        deadlines: Arc::new(DefaultDeadlines::new(LivenessPolicy::DESKTOP)),
        tasks: paused_tasks(),
        prompter: None,
    }
}

fn tunnelled(level: SafeModeLevel) -> Arc<Session> {
    let mut request = FakeConnector::network_request("db.internal", 5432).unwrap();
    request.safe_mode = level;
    if let RequestTarget::Network { ssh, .. } = &mut request.target {
        *ssh = Some(SshConfig {
            destination: SshDestination::new("bastion.example.com", None, None).unwrap(),
            jump_hosts: Vec::new(),
            auth: SshAuth::Agent,
        });
    }
    let (pending, _) = FakeConnector::pending_session(request, ConnectionScript::default());
    Session::start(pending, deps())
}

#[tokio::test]
async fn only_an_open_session_with_a_tunnel_and_not_read_only_opens_a_relay() {
    let (direct, _) = FakeConnector::pending_session(FakeConnector::request().unwrap(), ConnectionScript::default());
    let direct = Session::start(direct, deps());
    let read_only = tunnelled(SafeModeLevel::ReadOnly);
    let tunnelled = tunnelled(SafeModeLevel::Silent);

    let refused = direct.open_client_relay(RelayPeer::Process).err();
    let guarded = read_only.open_client_relay(RelayPeer::Process).err();
    let relay = tunnelled.open_client_relay(RelayPeer::User).unwrap();
    let lost = relay.lost();
    drop(tunnelled.begin_shutdown());

    assert_eq!(refused, Some(ClientRelayError::NoTunnel));
    assert_eq!(guarded, Some(ClientRelayError::ReadOnly));
    assert_ne!(relay.port(), 0);
    assert!(tokio::time::timeout(WAIT, lost).await.unwrap());
    assert_eq!(
        tunnelled.open_client_relay(RelayPeer::User).err(),
        Some(ClientRelayError::Closed)
    );
}
