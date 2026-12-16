// A port on 127.0.0.1 that one client in a terminal dials, carried through the session's SSH tunnel (core ADR 0140).
// The core's forward is a Unix socket on Linux, where libpq ignores sslmode, so a client gets TCP of its own.

use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::health::LinkGeneration;
use crate::link::ConnectionLink;
use crate::runtime::Tasks;

// The app admits the client as soon as its spawn returns; a connection it opened before that waits this long.
const ADMIT_WAIT: Duration = Duration::from_secs(10);
// Any local user can reset a queued connection or use up sockets for a moment.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

// Who may dial the relay, besides being this user's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayPeer {
    // The admitted process or one it started.
    Process,
    // Any process of this user: a Flatpak's client runs on the host, whose processes the sandbox cannot see.
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClientRelayError {
    #[error("the session is closed")]
    Closed,

    #[error("the session is Read-Only")]
    ReadOnly,

    #[error("the session has no SSH tunnel")]
    NoTunnel,

    #[error("no port could be opened for the client: {kind}")]
    Bind { kind: io::ErrorKind },
}

impl ClientRelayError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Closed => "relay.session_closed",
            Self::ReadOnly => "relay.read_only",
            Self::NoTunnel => "relay.no_tunnel",
            Self::Bind { .. } => "relay.bind_failed",
        }
    }
}

// Dropping it closes the port and every connection it carries.
#[derive(Debug)]
pub struct ClientRelay {
    port: u16,
    admitted: watch::Sender<Option<u32>>,
    stop: CancellationToken,
    lost: CancellationToken,
}

impl ClientRelay {
    // Opens the port at once; the work runs on `tasks`, so any thread may call it.
    pub(crate) fn start(
        link: Arc<ConnectionLink>,
        ended: CancellationToken,
        peer: RelayPeer,
        tasks: &Tasks,
    ) -> Result<Self, ClientRelayError> {
        let bound = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .and_then(|listener| Ok((listener.local_addr()?, listener)))
            .map_err(|error| ClientRelayError::Bind { kind: error.kind() })?;
        let (local, listener) = bound;
        let (admitted, admission) = watch::channel(None);
        let stop = CancellationToken::new();
        let lost = CancellationToken::new();
        let relaying = Arc::new(Relaying {
            link,
            ended,
            stop: stop.clone(),
            admission,
            peer,
            local,
            tasks: tasks.clone(),
        });
        drop(tasks.spawn_task(serve(listener, relaying, lost.clone())));
        Ok(Self {
            port: local.port(),
            admitted,
            stop,
            lost,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    // The client's pid once it started. Until then a connection waits, and RelayPeer::Process admits only this
    // process and those it starts.
    pub fn admit(&self, pid: u32) {
        self.admitted.send_replace(Some(pid));
    }

    // True once the relay stopped on its own, when its session shut down or it could not listen; false once its owner
    // dropped it.
    pub fn lost(&self) -> impl Future<Output = bool> + Send + 'static {
        let (stop, lost) = (self.stop.clone(), self.lost.clone());
        async move {
            tokio::select! {
                biased;
                () = lost.cancelled() => true,
                () = stop.cancelled() => false,
            }
        }
    }
}

impl Drop for ClientRelay {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

struct Relaying {
    link: Arc<ConnectionLink>,
    // The session's shutdown.
    ended: CancellationToken,
    stop: CancellationToken,
    admission: watch::Receiver<Option<u32>>,
    peer: RelayPeer,
    local: SocketAddr,
    tasks: Tasks,
}

// Ends the relay as lost unless its owner stopped it, whatever ended the loop: the session, a listener the runtime
// would not take, or the runtime itself going away.
struct LostUnlessStopped {
    stop: CancellationToken,
    lost: CancellationToken,
}

impl Drop for LostUnlessStopped {
    fn drop(&mut self) {
        if !self.stop.is_cancelled() {
            self.lost.cancel();
        }
    }
}

async fn serve(listener: std::net::TcpListener, relaying: Arc<Relaying>, lost: CancellationToken) {
    let _lost = LostUnlessStopped {
        stop: relaying.stop.clone(),
        lost,
    };
    let listener = match TcpListener::from_std(listener) {
        Ok(listener) => listener,
        Err(error) => {
            tracing::warn!(%error, "the client relay could not listen");
            return;
        }
    };
    loop {
        let accepted = tokio::select! {
            biased;
            () = relaying.stop.cancelled() => return,
            () = relaying.ended.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((stream, from)) => drop(relaying.tasks.spawn_task(carry(stream, from, Arc::clone(&relaying)))),
            Err(error) => {
                tracing::debug!(%error, "a relay connection was lost before it was accepted");
                tokio::time::sleep(ACCEPT_RETRY).await;
            }
        }
    }
}

async fn carry(mut inbound: TcpStream, from: SocketAddr, relaying: Arc<Relaying>) {
    let Some(pid) = admitted(&relaying).await else {
        return;
    };
    if !admits(&relaying, from, pid).await {
        return;
    }
    // Only the forward is kept: a lease would keep the whole replaced connection alive.
    let Some((generation, transport)) = relaying
        .link
        .lease()
        .and_then(|lease| Some((lease.generation(), lease.ssh_transport()?)))
    else {
        return;
    };
    let mut changes = relaying.link.subscribe();
    let opened = tokio::select! {
        biased;
        () = relaying.stop.cancelled() => return,
        () = relaying.ended.cancelled() => return,
        opened = transport.open() => opened,
    };
    let mut outbound = match opened {
        Ok(outbound) => outbound,
        Err(error) => {
            tracing::debug!(code = error.code(), "the tunnel refused a relayed connection");
            return;
        }
    };
    let _ = inbound.set_nodelay(true);
    tokio::select! {
        biased;
        () = relaying.stop.cancelled() => {}
        () = relaying.ended.cancelled() => {}
        () = replaced(&mut changes, generation) => {}
        _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound) => {}
    }
}

// A connection opened through a link a reconnect replaced ends with it, so a client's idle connection never keeps an
// old SSH master running; the client dials the same port again and reaches the new one.
async fn replaced(changes: &mut watch::Receiver<LinkGeneration>, generation: LinkGeneration) {
    let _ = changes.wait_for(|current| *current != generation).await;
}

async fn admitted(relaying: &Relaying) -> Option<u32> {
    let mut admission = relaying.admission.clone();
    let waited = tokio::select! {
        biased;
        () = relaying.stop.cancelled() => return None,
        waited = tokio::time::timeout(ADMIT_WAIT, admission.wait_for(Option::is_some)) => waited,
    };
    match waited {
        Ok(Ok(pid)) => *pid,
        Ok(Err(_)) | Err(_) => {
            tracing::warn!("refused a relay connection that came before its client was known");
            None
        }
    }
}

// Reads /proc, so off the runtime's threads.
async fn admits(relaying: &Relaying, from: SocketAddr, pid: u32) -> bool {
    let (peer, local) = (relaying.peer, relaying.local);
    let checked = relaying
        .tasks
        .spawn_blocking_task(move || match peer {
            RelayPeer::Process => tablepro_net::loopback_peer_is_process(from, local, pid),
            RelayPeer::User => tablepro_net::loopback_peer_is_this_user(from, local),
        })
        .await;
    match checked {
        Ok(Ok(true)) => true,
        Ok(Ok(false)) => {
            tracing::warn!(%from, "refused a relay connection another process opened");
            false
        }
        Ok(Err(error)) => {
            tracing::warn!(%from, %error, "refused a relay connection whose process is unknown");
            false
        }
        Err(_) => false,
    }
}

#[cfg(test)]
#[path = "client_relay_tests.rs"]
mod tests;
