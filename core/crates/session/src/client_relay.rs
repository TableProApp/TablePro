// A port on 127.0.0.1 that one client in a terminal dials, carried through the session's SSH tunnel (core ADR 0142).
// The core's forward is a Unix socket on Linux, where libpq ignores sslmode, so a client gets TCP of its own.

use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::health::LinkGeneration;
use crate::link::ConnectionLink;
use crate::runtime::Tasks;

// The app admits the client as soon as its spawn returns; a connection it opened before that waits this long.
const ADMIT_WAIT: Duration = Duration::from_secs(10);
// Any local user can reset a queued connection or use up sockets for a moment.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);
// Connections not yet checked, which any local user can open, and connections carried; one past either is closed at
// once. A client opens a few.
const PENDING_LIMIT: usize = 16;
const CARRIED_LIMIT: usize = 32;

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

// Dropping it ends what it carries and refuses what comes next. The port stays bound until the client's hold goes too,
// so no other program can take it while the client could still dial it.
#[derive(Debug)]
pub struct ClientRelay {
    port: u16,
    admitted: watch::Sender<Option<u32>>,
    // Cancelled by the owner or the client's exit: nothing more is carried.
    forward: CancellationToken,
    lost: CancellationToken,
    reserved: Arc<Reservation>,
}

// The client's terminal keeps it until the client exits: then the relay carries nothing more, and the port goes once
// the relay's owner let go too.
#[derive(Debug)]
pub struct RelayHold {
    _forward: DropGuard,
    _reserved: Arc<Reservation>,
}

#[derive(Debug)]
struct Reservation {
    release: CancellationToken,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.release.cancel();
    }
}

impl ClientRelay {
    // Listening once it returns; the work runs on `tasks`, so any thread may call it.
    pub(crate) fn start(
        link: Arc<ConnectionLink>,
        ended: CancellationToken,
        peer: RelayPeer,
        tasks: &Tasks,
    ) -> Result<Self, ClientRelayError> {
        let _runtime = tasks.enter();
        let (local, listener) = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .and_then(TcpListener::from_std)
            .and_then(|listener| Ok((listener.local_addr()?, listener)))
            .map_err(|error| ClientRelayError::Bind { kind: error.kind() })?;
        let (admitted, admission) = watch::channel(None);
        let forward = CancellationToken::new();
        let lost = CancellationToken::new();
        let release = CancellationToken::new();
        // Made here, so a runtime that shuts down before the task first runs reports the loss too.
        let guard = LostUnlessStopped {
            forward: forward.clone(),
            lost: lost.clone(),
        };
        let relaying = Arc::new(Relaying {
            link,
            ended,
            forward: forward.clone(),
            admission,
            peer,
            local,
            pending: Arc::new(Semaphore::new(PENDING_LIMIT)),
            carried: Arc::new(Semaphore::new(CARRIED_LIMIT)),
            tasks: tasks.clone(),
        });
        drop(tasks.spawn_task(serve(listener, relaying, guard, release.clone())));
        Ok(Self {
            port: local.port(),
            admitted,
            forward,
            lost,
            reserved: Arc::new(Reservation { release }),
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

    // For what sees the client exit before the relay's owner does, such as its terminal.
    pub fn client_hold(&self) -> RelayHold {
        RelayHold {
            _forward: self.forward.clone().drop_guard(),
            _reserved: Arc::clone(&self.reserved),
        }
    }

    // True once the session shut down while the relay carried; false once its owner or the client's exit stopped it.
    pub fn lost(&self) -> impl Future<Output = bool> + Send + 'static {
        let (forward, lost) = (self.forward.clone(), self.lost.clone());
        async move {
            tokio::select! {
                biased;
                () = lost.cancelled() => true,
                () = forward.cancelled() => false,
            }
        }
    }
}

impl Drop for ClientRelay {
    fn drop(&mut self) {
        self.forward.cancel();
    }
}

struct Relaying {
    link: Arc<ConnectionLink>,
    // The session's shutdown.
    ended: CancellationToken,
    forward: CancellationToken,
    admission: watch::Receiver<Option<u32>>,
    peer: RelayPeer,
    local: SocketAddr,
    pending: Arc<Semaphore>,
    carried: Arc<Semaphore>,
    tasks: Tasks,
}

impl Relaying {
    async fn stopped(&self) {
        tokio::select! {
            () = self.forward.cancelled() => {}
            () = self.ended.cancelled() => {}
        }
    }
}

// A relay whose runtime went away while it carried is lost too.
struct LostUnlessStopped {
    forward: CancellationToken,
    lost: CancellationToken,
}

impl Drop for LostUnlessStopped {
    fn drop(&mut self) {
        if !self.forward.is_cancelled() {
            self.lost.cancel();
        }
    }
}

async fn serve(listener: TcpListener, relaying: Arc<Relaying>, guard: LostUnlessStopped, release: CancellationToken) {
    loop {
        let accepted = tokio::select! {
            biased;
            () = relaying.forward.cancelled() => break,
            () = relaying.ended.cancelled() => {
                guard.lost.cancel();
                break;
            }
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((stream, from)) => match Arc::clone(&relaying.pending).try_acquire_owned() {
                Ok(checking) => drop(
                    relaying
                        .tasks
                        .spawn_task(carry(stream, from, checking, Arc::clone(&relaying))),
                ),
                Err(_) => tracing::debug!(%from, "refused a relay connection while too many wait for their check"),
            },
            Err(error) => {
                tracing::debug!(%error, "a relay connection was lost before it was accepted");
                tokio::time::sleep(ACCEPT_RETRY).await;
            }
        }
    }
    // Only holding the port now: what comes is closed at once.
    loop {
        tokio::select! {
            biased;
            () = release.cancelled() => return,
            accepted = listener.accept() => {
                if accepted.is_err() {
                    tokio::time::sleep(ACCEPT_RETRY).await;
                }
            }
        }
    }
}

async fn carry(mut inbound: TcpStream, from: SocketAddr, checking: OwnedSemaphorePermit, relaying: Arc<Relaying>) {
    let Some(pid) = admitted(&relaying).await else {
        return;
    };
    if !admits(&relaying, from, pid).await {
        return;
    }
    drop(checking);
    let Ok(_carrying) = Arc::clone(&relaying.carried).try_acquire_owned() else {
        tracing::debug!(%from, "refused a relay connection while it carries as many as it takes");
        return;
    };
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
        () = relaying.stopped() => return,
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
        () = relaying.stopped() => {}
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
        () = relaying.stopped() => return None,
        waited = tokio::time::timeout(ADMIT_WAIT, admission.wait_for(Option::is_some)) => waited,
    };
    match waited {
        Ok(Ok(pid)) => *pid,
        Ok(Err(_)) | Err(_) => {
            tracing::debug!("refused a relay connection that came before its client was known");
            None
        }
    }
}

// Reads /proc, so off the runtime's threads. A refusal logs at debug: any local user can open one after another.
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
            tracing::debug!(%from, "refused a relay connection another process opened");
            false
        }
        Ok(Err(error)) => {
            tracing::debug!(%from, %error, "refused a relay connection whose process is unknown");
            false
        }
        Err(_) => false,
    }
}

#[cfg(test)]
#[path = "client_relay_tests.rs"]
mod tests;
