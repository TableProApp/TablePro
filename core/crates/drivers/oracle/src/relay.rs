//! The loopback port the `oracledb` crate dials instead of the server.
//!
//! The crate opens a TCP address by itself and has no way to stop a
//! running call. The relay opens the stream through the target's
//! transport, does the TLS, follows a listener's redirect the same way,
//! and writes a break between two packets, which stops the statement.

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::{DriverError, LossPhase, Transport, TransportError, TransportStream};
use tablepro_net::LoopbackListener;
use tablepro_net::tls::classify;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::tns::{ACCEPT, BREAK, DATA, PacketReader, REDIRECT, redirect_to};
use crate::upstream::{TlsPlan, Upstream};

const COPY_BUFFER: usize = 64 * 1024;

// One connection's relay. Dropping it closes the connection.
#[derive(Debug)]
pub(crate) struct Relay {
    address: SocketAddr,
    breaks: mpsc::UnboundedSender<()>,
    failure: Arc<Mutex<Option<DriverError>>>,
    stop: CancellationToken,
}

impl Relay {
    pub(crate) fn start(transport: Arc<dyn Transport>, tls: Option<TlsPlan>) -> Result<Self, DriverError> {
        let listener = LoopbackListener::bind().map_err(|error| {
            DriverError::Transport(TransportError::Unreachable {
                endpoint: transport.service_endpoint().clone(),
                detail: format!("the local relay could not listen: {error}"),
            })
        })?;
        let address = listener.local_addr();
        let (breaks, requested) = mpsc::unbounded_channel();
        let failure = Arc::new(Mutex::new(None));
        let stop = CancellationToken::new();
        let exchange = Exchange {
            port: address.port(),
            tls,
            breaks: requested,
        };
        tokio::spawn({
            let (stop, failure) = (stop.clone(), failure.clone());
            async move {
                tokio::select! {
                    () = stop.cancelled() => {}
                    carried = carry(listener, transport, exchange) => if let Err(error) = carried {
                        *failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                    }
                }
            }
        });
        Ok(Self {
            address,
            breaks,
            failure,
            stop,
        })
    }

    pub(crate) fn address(&self) -> SocketAddr {
        self.address
    }

    // Asks the server to stop what the connection is running. False once the connection is closed.
    pub(crate) fn break_statement(&self) -> bool {
        self.breaks.send(()).is_ok()
    }

    pub(crate) fn sever(&self) {
        self.stop.cancel();
    }

    // Why the relay closed, which says more than the closed socket the client library saw.
    pub(crate) fn take_failure(&self) -> Option<DriverError> {
        self.failure.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.sever();
    }
}

async fn carry(
    listener: LoopbackListener,
    mut transport: Arc<dyn Transport>,
    mut exchange: Exchange,
) -> Result<(), DriverError> {
    loop {
        let client = listener.accept().await.map_err(|_| lost())?;
        match exchange.run(client, transport.as_ref()).await? {
            Some(rerouted) => transport = rerouted,
            None => return Ok(()),
        }
    }
}

struct Exchange {
    port: u16,
    tls: Option<TlsPlan>,
    breaks: mpsc::UnboundedReceiver<()>,
}

impl Exchange {
    // Carries one connection to its end, or to the redirect that sends the client to another server.
    async fn run<C: TransportStream>(
        &mut self,
        mut client: C,
        transport: &dyn Transport,
    ) -> Result<Option<Arc<dyn Transport>>, DriverError> {
        let stream = transport.open().await?;
        let mut upstream = Upstream::new(stream, self.tls.as_ref()).await.map_err(stream_error)?;
        let (mut from_client, mut from_server) = (PacketReader::new(), PacketReader::new());
        let lengths = loop {
            let packet = tokio::select! {
                sent = from_client.next(&mut client) => {
                    let Some(packet) = sent.map_err(stream_error)? else { return Ok(None) };
                    send(&mut upstream, packet.bytes()).await?;
                    continue;
                }
                sent = from_server.next(&mut upstream) => {
                    sent.map_err(stream_error)?.ok_or_else(lost)?
                }
            };
            match packet.kind() {
                ACCEPT => {
                    send(&mut client, packet.bytes()).await?;
                    break packet.accepted_lengths();
                }
                REDIRECT => {
                    let data = from_server.next(&mut upstream).await.map_err(stream_error)?;
                    let (endpoint, connect_data) = data
                        .as_ref()
                        .filter(|data| data.kind() == DATA)
                        .and_then(|data| data.redirect_target())
                        .ok_or_else(|| DriverError::Protocol("the listener's redirect names no address".to_owned()))?;
                    let rerouted = transport.reroute(endpoint).await?;
                    for packet in redirect_to(self.port, connect_data).map_err(stream_error)? {
                        send(&mut client, packet.bytes()).await?;
                    }
                    return Ok(Some(rerouted));
                }
                _ if packet.asks_for_tls_again() => {
                    upstream = upstream
                        .handshake_again(self.tls.as_ref())
                        .await
                        .map_err(stream_error)?;
                    send(&mut client, packet.without_tls_request().bytes()).await?;
                }
                _ => send(&mut client, packet.bytes()).await?,
            }
        };
        from_client.set_lengths(lengths);
        send(&mut client, &from_server.take_rest()).await?;
        self.stream(client, upstream, from_client).await?;
        Ok(None)
    }

    async fn stream<C: TransportStream>(
        &mut self,
        client: C,
        upstream: Upstream,
        mut from_client: PacketReader,
    ) -> Result<(), DriverError> {
        let (mut client_reads, mut client_writes) = tokio::io::split(client);
        let (mut server_reads, mut server_writes) = tokio::io::split(upstream);
        let breaks = &mut self.breaks;
        let to_server = async {
            loop {
                // A break goes before whatever the client sends after asking for it.
                tokio::select! {
                    biased;
                    Some(()) = breaks.recv() => send(&mut server_writes, &BREAK).await?,
                    sent = from_client.next(&mut client_reads) => match sent.map_err(stream_error)? {
                        Some(packet) => send(&mut server_writes, packet.bytes()).await?,
                        None => return Ok(()),
                    },
                }
            }
        };
        let to_client = async {
            let mut buffer = vec![0; COPY_BUFFER];
            loop {
                match server_reads.read(&mut buffer).await.map_err(stream_error)? {
                    0 => return Err(lost()),
                    read => send(&mut client_writes, &buffer[..read]).await?,
                }
            }
        };
        tokio::select! {
            ended = to_server => ended,
            ended = to_client => ended,
        }
    }
}

async fn send<W: AsyncWriteExt + Unpin>(stream: &mut W, bytes: &[u8]) -> Result<(), DriverError> {
    stream.write_all(bytes).await.map_err(stream_error)?;
    stream.flush().await.map_err(stream_error)
}

fn lost() -> DriverError {
    DriverError::ConnectionLost {
        during: LossPhase::Statement,
    }
}

fn stream_error(error: io::Error) -> DriverError {
    match classify(&error) {
        Some((failure, detail)) => DriverError::Tls { failure, detail },
        None => lost(),
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
