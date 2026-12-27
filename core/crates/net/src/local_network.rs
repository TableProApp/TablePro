// Android 17 drops the packets of an app that lacks its local network permission, so a connect there only times out.
// The system records why on the socket, which is asked while the connect waits.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use socket2::{SockRef, Socket};
use tablepro_core::{NetworkEndpoint, TransportError};
use tokio::net::{TcpSocket, TcpStream};
use tokio::time::MissedTickBehavior;

use crate::dial::AttemptFailure;

// The first SYN is dropped as the connect starts, and a later check covers its retransmission.
const CHECK_INTERVAL: Duration = Duration::from_millis(250);
// A library that connected by then never costs its server a second connection.
const LIBRARY_HEAD_START: Duration = Duration::from_secs(1);
// The check as a connect starts and the one after it.
const PROBE_LIMIT: Duration = Duration::from_millis(300);

/// Whether the system dropped what the socket sent because of the local
/// network permission. Reading the answer clears it.
pub(crate) type BlockCheck = fn(&Socket) -> bool;

/// None on a system that has no such permission.
pub(crate) fn block_check() -> Option<BlockCheck> {
    #[cfg(target_os = "android")]
    return blocked_reason::check();
    #[cfg(not(target_os = "android"))]
    None
}

pub(crate) async fn connect(address: SocketAddr, check: Option<BlockCheck>) -> Result<TcpStream, AttemptFailure> {
    match check {
        Some(blocked) => connect_checked(address, blocked).await,
        None => TcpStream::connect(address).await.map_err(AttemptFailure::from_io),
    }
}

async fn connect_checked(address: SocketAddr, blocked: BlockCheck) -> Result<TcpStream, AttemptFailure> {
    let socket = match address {
        SocketAddr::V4(_) => TcpSocket::new_v4(),
        SocketAddr::V6(_) => TcpSocket::new_v6(),
    }
    .map_err(AttemptFailure::from_io)?;
    // tokio keeps the socket until it connects, so the check reads it through a second handle.
    let watched = SockRef::from(&socket).try_clone().map_err(AttemptFailure::from_io)?;
    unless_blocked(socket.connect(address), || blocked(&watched)).await
}

async fn unless_blocked<T>(
    connecting: impl Future<Output = io::Result<T>>,
    blocked: impl Fn() -> bool,
) -> Result<T, AttemptFailure> {
    tokio::pin!(connecting);
    let mut checks = tokio::time::interval(CHECK_INTERVAL);
    checks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            connected = &mut connecting => return connected.map_err(|error| match blocked() {
                true => AttemptFailure::LocalNetworkBlocked,
                false => AttemptFailure::from_io(error),
            }),
            _ = checks.tick() => {
                if blocked() {
                    return Err(AttemptFailure::LocalNetworkBlocked);
                }
            }
        }
    }
}

/// For a client library that dials `endpoints` itself, to race against
/// its dial: ends once the system blocks one of them and no other can
/// still answer.
pub(crate) async fn held_back(endpoints: &[NetworkEndpoint], check: Option<BlockCheck>) -> TransportError {
    if let Some(blocked) = check {
        tokio::time::sleep(LIBRARY_HEAD_START).await;
        if let Some(endpoint) = first_blocked(endpoints, blocked).await {
            return TransportError::LocalNetworkBlocked {
                endpoint: endpoint.clone(),
            };
        }
    }
    std::future::pending().await
}

// None while one address connects or may still: the library is left to its own dial. One that fails outright can't
// answer the library either, so it hides no block, as in `aggregate_failures`.
async fn first_blocked(endpoints: &[NetworkEndpoint], blocked: BlockCheck) -> Option<&NetworkEndpoint> {
    let mut first = None;
    for endpoint in endpoints {
        let Ok(addresses) = tokio::net::lookup_host((endpoint.host(), endpoint.port())).await else {
            continue;
        };
        for address in addresses {
            match tokio::time::timeout(PROBE_LIMIT, connect_checked(address, blocked)).await {
                Ok(Err(AttemptFailure::LocalNetworkBlocked)) => first = first.or(Some(endpoint)),
                Ok(Err(_)) => {}
                Ok(Ok(_)) | Err(_) => return None,
            }
        }
    }
    first
}

#[cfg(target_os = "android")]
mod blocked_reason {
    use std::ffi::{c_int, c_void};
    use std::os::fd::AsRawFd;
    use std::sync::LazyLock;

    use socket2::Socket;

    use super::BlockCheck;

    // `android_getnetworkblockedreason` and its answer, from the NDK's android/multinetwork.h.
    type BlockedReason = unsafe extern "C" fn(c_int) -> i32;
    const LOCAL_NETWORK_PROTECTION: i32 = 1;

    // From API 37 on. The app runs on older phones too, so linking the symbol would keep the library from loading there.
    static BLOCKED_REASON: LazyLock<Option<BlockedReason>> = LazyLock::new(|| {
        // SAFETY: both names are valid C strings, and the library is never closed.
        let symbol = unsafe {
            let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
            if library.is_null() {
                return None;
            }
            libc::dlsym(library, c"android_getnetworkblockedreason".as_ptr())
        };
        if symbol.is_null() {
            return None;
        }
        // SAFETY: the NDK declares the symbol with this signature.
        Some(unsafe { std::mem::transmute::<*mut c_void, BlockedReason>(symbol) })
    });

    pub(super) fn check() -> Option<BlockCheck> {
        BLOCKED_REASON.is_some().then_some(is_blocked as BlockCheck)
    }

    fn is_blocked(socket: &Socket) -> bool {
        let Some(reason) = *BLOCKED_REASON else {
            return false;
        };
        // SAFETY: the descriptor is open for as long as the socket is borrowed.
        unsafe { reason(socket.as_raw_fd()) == LOCAL_NETWORK_PROTECTION }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::time::Instant;

    use super::*;

    fn listener() -> (TcpListener, SocketAddr) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        (listener, address)
    }

    fn endpoint(port: u16) -> NetworkEndpoint {
        NetworkEndpoint::new("127.0.0.1", port).unwrap()
    }

    // Port 1 is below every system's ephemeral range, so no test's listener takes it and a connect is refused.
    fn refused() -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], 1))
    }

    #[tokio::test]
    async fn a_socket_the_system_lets_through_connects() {
        let (_listener, address) = listener();

        let stream = connect(address, Some(|_| false)).await.unwrap();

        assert_eq!(stream.peer_addr().unwrap(), address);
    }

    #[tokio::test]
    async fn a_failed_connect_is_blocked_only_where_the_system_says_so() {
        assert!(matches!(
            connect(refused(), Some(|_| true)).await,
            Err(AttemptFailure::LocalNetworkBlocked)
        ));
        assert!(matches!(
            connect(refused(), Some(|_| false)).await,
            Err(AttemptFailure::Refused)
        ));
        assert!(matches!(connect(refused(), None).await, Err(AttemptFailure::Refused)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_connect_that_never_answers_ends_once_the_system_says_it_is_blocked() {
        let asked = Cell::new(0);
        let started = Instant::now();

        let ended = unless_blocked(std::future::pending::<io::Result<()>>(), || {
            asked.set(asked.get() + 1);
            asked.get() == 3
        })
        .await;

        assert!(matches!(ended, Err(AttemptFailure::LocalNetworkBlocked)));
        assert_eq!(started.elapsed(), CHECK_INTERVAL * 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_library_s_dial_is_held_back_when_every_address_is() {
        let endpoints = [endpoint(1), endpoint(2)];

        let error = held_back(&endpoints, Some(|_| true)).await;

        assert_eq!(error, TransportError::LocalNetworkBlocked { endpoint: endpoint(1) });
    }

    #[tokio::test]
    async fn a_server_that_refuses_beside_a_blocked_one_does_not_hide_the_block() {
        let is_v6: BlockCheck = |socket| {
            socket
                .local_addr()
                .is_ok_and(|address| address.as_socket().is_some_and(|address| address.is_ipv6()))
        };
        let blocked = NetworkEndpoint::new("::1", 1).unwrap();

        for endpoints in [[endpoint(1), blocked.clone()], [blocked.clone(), endpoint(1)]] {
            assert_eq!(first_blocked(&endpoints, is_v6).await, Some(&blocked));
        }
        assert_eq!(first_blocked(&[endpoint(1)], is_v6).await, None);
    }

    #[tokio::test]
    async fn a_library_that_can_reach_one_server_is_left_to_dial() {
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        fn only_the_first(_: &Socket) -> bool {
            ASKED.fetch_add(1, Ordering::SeqCst) == 0
        }
        let (_listener, reachable) = listener();
        let endpoints = [endpoint(1), endpoint(reachable.port())];

        let waited = tokio::time::timeout(
            LIBRARY_HEAD_START + PROBE_LIMIT * 3,
            held_back(&endpoints, Some(only_the_first)),
        )
        .await;

        assert!(waited.is_err(), "a reachable server was reported as blocked");
        assert!(ASKED.load(Ordering::SeqCst) > 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_system_without_the_permission_never_holds_a_library_back() {
        let endpoints = [endpoint(1)];

        assert!(
            tokio::time::timeout(Duration::from_secs(3600), held_back(&endpoints, None))
                .await
                .is_err()
        );
    }
}
