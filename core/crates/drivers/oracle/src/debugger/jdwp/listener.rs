use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

use super::connection::{Connection, REPLY_TIMEOUT, RawEvents};

// How long a peer gets to send the handshake.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(2);
const PORT_ATTEMPTS: usize = 64;
const REJECTED_KEPT: usize = 16;

pub(in crate::debugger) type Accepted = (Connection, RawEvents);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::debugger) enum Bind {
    Address(IpAddr),
    Everywhere,
}

// Waits for the database to connect back, on one port of the range. Only a peer from the database's own addresses is
// heard, and the first that sends the handshake is kept.
pub(in crate::debugger) struct Listener {
    port: u16,
    sockets: Vec<TcpListener>,
    allowed: HashSet<IpAddr>,
    rejected: Arc<Mutex<Vec<String>>>,
}

impl Listener {
    // None when no port of the range that was tried is free.
    pub(in crate::debugger) async fn open(
        ports: RangeInclusive<u16>,
        bind: Bind,
        allowed: HashSet<IpAddr>,
    ) -> Option<Self> {
        for port in some_of(ports) {
            let sockets = bound(bind, port).await;
            if !sockets.is_empty() {
                return Some(Self {
                    port,
                    sockets,
                    allowed,
                    rejected: Arc::default(),
                });
            }
        }
        None
    }

    pub(in crate::debugger) fn port(&self) -> u16 {
        self.port
    }

    // The addresses that connected and are not the database's, read as they come.
    pub(in crate::debugger) fn rejected(&self) -> Arc<Mutex<Vec<String>>> {
        self.rejected.clone()
    }

    fn reject(&self, address: &IpAddr) {
        let address = address.to_string();
        let mut rejected = self.rejected.lock().unwrap_or_else(PoisonError::into_inner);
        if rejected.len() < REJECTED_KEPT && !rejected.contains(&address) {
            rejected.push(address);
        }
    }

    // Dropping the future closes the port and every peer that is still in its handshake.
    pub(in crate::debugger) async fn accept(mut self) -> Accepted {
        let mut arriving = JoinSet::new();
        for socket in std::mem::take(&mut self.sockets) {
            arriving.spawn(next_peer(socket));
        }
        loop {
            match arriving.join_next().await {
                Some(Ok(Arrival::Greeted(Some(accepted)))) => return accepted,
                Some(Ok(Arrival::Peer {
                    socket,
                    stream,
                    address,
                })) => {
                    if self.allowed.contains(&address) {
                        arriving.spawn(greet(stream));
                    } else {
                        tracing::warn!("closed a debugger connection that is not from the database server");
                        self.reject(&address);
                    }
                    arriving.spawn(next_peer(socket));
                }
                Some(Ok(Arrival::Greeted(None)) | Err(_)) => {}
                None => std::future::pending().await,
            }
        }
    }
}

enum Arrival {
    Peer {
        socket: TcpListener,
        stream: TcpStream,
        address: IpAddr,
    },
    Greeted(Option<Accepted>),
}

async fn next_peer(socket: TcpListener) -> Arrival {
    loop {
        if let Ok((stream, peer)) = socket.accept().await {
            return Arrival::Peer {
                socket,
                stream,
                address: peer.ip().to_canonical(),
            };
        }
        // Out of file handles, most likely, which passes.
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn greet(stream: TcpStream) -> Arrival {
    let _ = stream.set_nodelay(true);
    let opened = tokio::time::timeout(HANDSHAKE_LIMIT, Connection::open(stream, REPLY_TIMEOUT)).await;
    Arrival::Greeted(opened.ok().and_then(Result::ok))
}

async fn bound(bind: Bind, port: u16) -> Vec<TcpListener> {
    match bind {
        Bind::Address(address) => TcpListener::bind((address, port)).await.into_iter().collect(),
        Bind::Everywhere => {
            let v6 = TcpListener::bind((Ipv6Addr::UNSPECIFIED, port)).await;
            let v4 = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await;
            // Where one IPv6 socket serves both, the port is then taken for IPv4. On Windows it never does.
            if v4.is_err() && (v6.is_err() || cfg!(windows)) {
                return Vec::new();
            }
            v4.into_iter().chain(v6).collect()
        }
    }
}

// Ports picked at random, so that two apps on one computer seldom meet.
fn some_of(ports: RangeInclusive<u16>) -> Vec<u16> {
    let mut left: Vec<u16> = ports.collect();
    let mut picked = Vec::new();
    while picked.len() < PORT_ATTEMPTS && !left.is_empty() {
        let mut bytes = [0; 8];
        let _ = aws_lc_rs::rand::fill(&mut bytes);
        let count = u64::try_from(left.len()).unwrap_or(1);
        picked.push(left.swap_remove(usize::try_from(u64::from_ne_bytes(bytes) % count).unwrap_or_default()));
    }
    picked
}

#[cfg(test)]
#[path = "listener_tests.rs"]
mod tests;
