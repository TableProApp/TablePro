use std::time::Instant;

use tokio::io::AsyncWriteExt;

use super::super::packet::HANDSHAKE;
use super::*;

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

async fn listener(ports: RangeInclusive<u16>, allowed: IpAddr) -> Listener {
    Listener::open(ports, Bind::Address(LOCAL), HashSet::from([allowed]))
        .await
        .unwrap()
}

async fn dial(port: u16, greeting: &[u8]) -> TcpStream {
    let mut stream = TcpStream::connect((LOCAL, port)).await.unwrap();
    stream.write_all(greeting).await.unwrap();
    stream
}

// A connection that never says anything does not hold the port, and the real one still gets in.
#[tokio::test]
async fn the_first_peer_that_greets_is_kept() {
    let listener = listener(47_100..=47_199, LOCAL).await;
    let _silent = dial(listener.port(), b"").await;
    let _real = dial(listener.port(), HANDSHAKE).await;
    let started = Instant::now();

    let accepted = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await;

    assert!(accepted.is_ok());
    assert!(started.elapsed() < HANDSHAKE_LIMIT);
}

#[tokio::test]
async fn a_peer_from_another_address_is_closed_and_named() {
    let listener = listener(47_200..=47_299, IpAddr::V4(Ipv4Addr::new(10, 9, 8, 7))).await;
    let rejected = listener.rejected();
    let _peer = dial(listener.port(), HANDSHAKE).await;

    let accepted = tokio::time::timeout(Duration::from_millis(500), listener.accept()).await;

    assert!(accepted.is_err());
    assert_eq!(*rejected.lock().unwrap(), ["127.0.0.1"]);
}

#[tokio::test]
async fn a_port_in_use_is_passed_over_and_a_full_range_has_none() {
    // Below the ports a system gives to outgoing connections, which start at 32768 on Linux.
    let taken = listener(20_000..=31_999, LOCAL).await;
    let port = taken.port();

    let other = Listener::open(port..=port + 1, Bind::Address(LOCAL), HashSet::new()).await;
    assert_eq!(other.map(|other| other.port()), Some(port + 1));
    let none = Listener::open(port..=port, Bind::Address(LOCAL), HashSet::new()).await;
    assert!(none.is_none());
}

#[test]
fn ports_are_picked_once_each_from_the_range() {
    let picked = some_of(4_000..=4_999);
    assert_eq!(picked.len(), PORT_ATTEMPTS);
    assert_eq!(picked.iter().collect::<HashSet<_>>().len(), PORT_ATTEMPTS);
    assert!(picked.iter().all(|port| (4_000..=4_999).contains(port)));
    assert_eq!(some_of(15_400..=15_400), [15_400]);
}
