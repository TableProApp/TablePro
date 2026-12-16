// A client's own relay through its session's SSH tunnel (core ADR 0143).

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Weak};
use std::time::Duration;

use tablepro_core::{LivenessPolicy, NetworkEndpoint, TransportStream};
use tablepro_net::ClientRelay;
use tablepro_session::Session as DbSession;
use tablepro_session::runtime::Tasks;
use tablepro_terminal::{CliRoute, SessionProgram};
use tokio_util::sync::CancellationToken;

// The checks that run before the relay binds ask only whether there is one.
pub(super) const UNBOUND_PORT: u16 = 0;

// How long the exit waiter blocks before it looks whether the relay still wants it.
const EXIT_WAIT: Duration = Duration::from_secs(1);

type Admits = fn(&SessionProgram, SocketAddr, SocketAddr) -> io::Result<bool>;

// Which routes this platform relays a client through, and how its relay tells the client's processes from any other.
#[derive(Clone, Copy)]
pub(crate) struct Relaying {
    pub(crate) relays: fn(CliRoute) -> bool,
    pub(crate) admits: Admits,
}

// Only Windows: there the session's SSH runs in this process (core ADR 0009). Elsewhere the Linux app relays through
// its own ssh's forward.
pub(crate) const RELAYING: Relaying = Relaying {
    relays: |route| cfg!(windows) && matches!(route, CliRoute::SshTunnel),
    admits: in_job,
};

impl Relaying {
    pub(super) fn relays(self, route: CliRoute) -> bool {
        (self.relays)(route)
    }
}

#[cfg(windows)]
fn in_job(program: &SessionProgram, peer: SocketAddr, local: SocketAddr) -> io::Result<bool> {
    tablepro_net::loopback_peer_in_job(peer, local, program.control().job())
}

#[cfg(not(windows))]
fn in_job(_program: &SessionProgram, _peer: SocketAddr, _local: SocketAddr) -> io::Result<bool> {
    Ok(false)
}

// A relay bound for a client about to start, which the launch owns from then on, so a dropped open cannot free the
// port the client was given.
pub(super) struct BoundRelay {
    relay: ClientRelay,
    server: NetworkEndpoint,
    liveness: LivenessPolicy,
    relaying: Relaying,
}

impl BoundRelay {
    // Inside a runtime, which the listener registers with. `connect_timeout` is the connection's saved one, which
    // bounds each forward as it bounds the session's own connect.
    pub(super) fn bind(
        server: NetworkEndpoint,
        connect_timeout: Option<Duration>,
        relaying: Relaying,
    ) -> io::Result<Self> {
        Ok(Self {
            relay: ClientRelay::bind()?,
            server,
            liveness: liveness(connect_timeout),
            relaying,
        })
    }

    pub(super) fn port(&self) -> u16 {
        self.relay.port()
    }

    // Serves until every process of the client is gone, or the session shuts down. The relay the session's shutdown
    // stops ends the client, and keeps its port until the client is gone, so nothing else can take it while the client
    // may still dial. A reconnect that replaces the session's connection ends the connections the old one carried, so
    // none keeps the old SSH session up, and the client's next dial reaches the new one on the same port.
    pub(super) fn serve(self, program: SessionProgram, session: &Arc<DbSession>, tasks: &Tasks) {
        let Self {
            relay,
            server,
            liveness,
            relaying,
        } = self;
        let shutdown = session.shutdown_signal();
        let mut replaced = session.link_changes();
        let tunnels = Arc::downgrade(session);
        let stop = CancellationToken::new();
        let exited = {
            let program = program.clone();
            let stop = stop.clone();
            tasks.spawn_blocking_task(move || {
                while !gone(&program) {
                    if stop.is_cancelled() {
                        return;
                    }
                }
            })
        };
        let admits = relaying.admits;
        let _detached = tasks.spawn_task(async move {
            let _stop_waiting = stop.drop_guard();
            let mut exited = exited;
            loop {
                let admitted = program.clone();
                let tunnels = tunnels.clone();
                let server = server.clone();
                let serving = relay.serve(
                    move |peer, local| admits(&admitted, peer, local),
                    move || dial(tunnels.clone(), server.clone(), liveness),
                );
                // A replaced connection is seen before a connection waiting to be accepted, which then goes to the
                // new serve.
                tokio::select! {
                    biased;
                    _ = &mut exited => return,
                    () = shutdown.cancelled() => break,
                    changed = replaced.changed() => match changed {
                        Ok(()) => continue,
                        Err(_) => break,
                    },
                    () = serving => {}
                }
            }
            tracing::info!("the session behind a client's relay shut down, so the client ends");
            program.close();
            let _ = exited.await;
            drop(relay);
        });
    }
}

// Waits a moment, then tells whether the client's processes are all gone: on Windows each one its job holds, since one
// the client started can outlive it. A job that gives no count is ended, and keeps the port until one says it is empty.
fn gone(program: &SessionProgram) -> bool {
    if program.control().wait_exit(EXIT_WAIT).is_none() {
        return false;
    }
    #[cfg(windows)]
    match program.control().job_processes() {
        Ok(0) => {}
        Ok(_) => {
            std::thread::sleep(EXIT_WAIT);
            return false;
        }
        Err(error) => {
            tracing::warn!(%error, "no process count from a relayed client's job, so what is left of it ends");
            program.close();
            std::thread::sleep(EXIT_WAIT);
            return false;
        }
    }
    true
}

// Through the tunnel the session holds now, so a client outlives a reconnect. While the session has none, the
// connection closes, as one to a server that went away does.
async fn dial(
    session: Weak<DbSession>,
    server: NetworkEndpoint,
    liveness: LivenessPolicy,
) -> io::Result<Box<dyn TransportStream>> {
    let tunnel = session
        .upgrade()
        .and_then(|session| session.ssh_tunnel())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "the session holds no SSH tunnel"))?;
    let forward = tunnel.forward(server, liveness).await.map_err(io::Error::other)?;
    forward.open().await.map_err(io::Error::other)
}

fn liveness(connect_timeout: Option<Duration>) -> LivenessPolicy {
    match connect_timeout {
        Some(budget) => LivenessPolicy::DESKTOP.within_connect_budget(budget),
        None => LivenessPolicy::DESKTOP,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_connect_timeout_bounds_each_forward_and_none_keeps_the_desktop_s() {
        let budget = Duration::from_secs(45);

        assert_eq!(liveness(Some(budget)).ssh_channel_open_timeout, budget);
        assert_eq!(liveness(None), LivenessPolicy::DESKTOP);
    }
}
