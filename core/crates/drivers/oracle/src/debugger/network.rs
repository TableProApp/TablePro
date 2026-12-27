use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tokio::net::{UdpSocket, lookup_host};

use super::jdwp::Bind;

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const LOOKUP_LIMIT: Duration = Duration::from_secs(5);

pub(super) async fn addresses(host: &str) -> HashSet<IpAddr> {
    if host.is_empty() {
        return HashSet::new();
    }
    match tokio::time::timeout(LOOKUP_LIMIT, lookup_host((host, 0))).await {
        Ok(Ok(found)) => found.map(|address| address.ip().to_canonical()).collect(),
        Ok(Err(_)) | Err(_) => HashSet::new(),
    }
}

// Where a connection from `host` can come from. This computer reaches itself over either loopback address, whichever one
// the database was named by.
pub(super) async fn peers(host: &str) -> HashSet<IpAddr> {
    let mut peers = addresses(host).await;
    if peers.iter().any(IpAddr::is_loopback) {
        peers.extend([LOOPBACK, IpAddr::V6(Ipv6Addr::LOCALHOST)]);
    }
    peers
}

// The address this computer reaches `host` from. A connected UDP socket picks the route and sends nothing. A server on
// the same network can reach it. Behind NAT, a VPN or a container, another one may be needed.
pub(super) async fn address_toward(host: &str, port: u16) -> Option<IpAddr> {
    let found = tokio::time::timeout(LOOKUP_LIMIT, lookup_host((host, port)))
        .await
        .ok()?
        .ok()?;
    for server in found {
        let any = match server.ip() {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        };
        let Ok(socket) = UdpSocket::bind((any, 0)).await else {
            continue;
        };
        if socket.connect(server).await.is_ok()
            && let Ok(local) = socket.local_addr()
        {
            return Some(without_loopback_v6(local.ip().to_canonical()));
        }
    }
    None
}

// `localhost` routes over ::1 first, and a container's connection arrives on 127.0.0.1.
fn without_loopback_v6(address: IpAddr) -> IpAddr {
    match address.is_loopback() {
        true => LOOPBACK,
        false => address,
    }
}

async fn is_ours(address: IpAddr) -> bool {
    !address.is_unspecified() && UdpSocket::bind((address, 0)).await.is_ok()
}

// Where to listen: the debugger host when it names this computer, else the address it reaches the database from, else
// everywhere.
pub(super) async fn bind_for(debugger_host: &str, database_host: &str, database_port: u16) -> Bind {
    let mut named: Vec<IpAddr> = addresses(debugger_host).await.into_iter().collect();
    named.sort_unstable_by_key(|address| (*address != LOOPBACK, *address));
    for address in named {
        if is_ours(address).await {
            return Bind::Address(address);
        }
    }
    address_toward(database_host, database_port)
        .await
        .map_or(Bind::Everywhere, Bind::Address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_loopback_route_listens_on_127_0_0_1() {
        assert_eq!(address_toward("localhost", 1521).await, Some(LOOPBACK));
        assert_eq!(bind_for("localhost", "localhost", 1521).await, Bind::Address(LOOPBACK));
        assert_eq!(bind_for("", "localhost", 1521).await, Bind::Address(LOOPBACK));
        assert_eq!(bind_for("192.0.2.1", "127.0.0.1", 1521).await, Bind::Address(LOOPBACK));
    }

    #[tokio::test]
    async fn a_database_on_this_computer_connects_back_over_either_loopback() {
        let both = HashSet::from([LOOPBACK, IpAddr::V6(Ipv6Addr::LOCALHOST)]);
        for host in ["::1", "127.0.0.1", "localhost"] {
            assert_eq!(peers(host).await, both, "{host}");
        }
        let elsewhere = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
        assert_eq!(peers("192.0.2.1").await, HashSet::from([elsewhere]));
    }

    #[tokio::test]
    async fn only_an_address_of_this_computer_is_ours() {
        assert!(is_ours(LOOPBACK).await);
        assert!(!is_ours(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))).await);
        assert_eq!(addresses("127.0.0.1").await, HashSet::from([LOOPBACK]));
        assert!(addresses("").await.is_empty());
    }
}
