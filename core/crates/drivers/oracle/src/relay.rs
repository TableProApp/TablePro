//! The loopback port the `oracledb` crate dials instead of the server.
//!
//! The crate opens a TCP address by itself and has no way to stop a
//! running call. The relay opens the stream through the target's
//! transport, does the TLS and the network encryption, follows a
//! listener's redirect the same way, and writes a break between two
//! packets, which stops the statement.

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::{
    ConfigError, DriverError, LossPhase, NetworkEndpoint, OracleEncryption, RedirectProblem, Transport, TransportError,
    TransportStream,
};
use tablepro_net::LoopbackListener;
use tablepro_net::tls::classify;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::network_encryption::{self, Seal, Unseal};
use crate::tns::{
    ACCEPT, DATA, DATA_HEADER, Lengths, Packet, PacketReader, REDIRECT, break_packet, data_packet, redirect_to,
};
use crate::upstream::{TlsPlan, Upstream};

// A listener sends a login to a server, or to another listener that does. More than a few is a circle.
const MAX_REDIRECTS: usize = 8;

const COPY_BUFFER: usize = 64 * 1024;
// What Oracle uses when neither end asks for another size.
const DEFAULT_PACKET_SIZE: usize = 8192;

// One connection's relay. Dropping it closes the connection.
#[derive(Debug)]
pub(crate) struct Relay {
    address: SocketAddr,
    breaks: mpsc::UnboundedSender<()>,
    failure: Arc<Mutex<Option<DriverError>>>,
    stop: CancellationToken,
}

impl Relay {
    pub(crate) fn start(
        transport: Arc<dyn Transport>,
        tls: Option<TlsPlan>,
        encryption: OracleEncryption,
    ) -> Result<Self, DriverError> {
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
            encryption,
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

    // Whether the connection ended, which an idle session hears of only here.
    pub(crate) fn is_closed(&self) -> bool {
        self.breaks.is_closed()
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
    for _ in 0..=MAX_REDIRECTS {
        let client = listener.accept().await.map_err(|_| lost())?;
        match exchange.run(client, transport.as_ref()).await? {
            Some(rerouted) => transport = rerouted,
            None => return Ok(()),
        }
    }
    Err(not_followed(
        Some(transport.service_endpoint().clone()),
        RedirectProblem::TooMany,
    ))
}

struct Exchange {
    port: u16,
    tls: Option<TlsPlan>,
    encryption: OracleEncryption,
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
        let accept = loop {
            let packet = tokio::select! {
                sent = from_client.next(&mut client) => {
                    let Some(packet) = sent.map_err(stream_error)? else { return Ok(None) };
                    send(&mut upstream, packet.open_to_negotiation().bytes()).await?;
                    continue;
                }
                sent = from_server.next(&mut upstream) => {
                    sent.map_err(stream_error)?.ok_or_else(lost)?
                }
            };
            match packet.kind() {
                ACCEPT => break packet,
                REDIRECT => {
                    let data = from_server.next(&mut upstream).await.map_err(stream_error)?;
                    let redirect = data
                        .as_ref()
                        .filter(|data| data.kind() == DATA)
                        .and_then(|data| data.redirect_target())
                        .ok_or_else(|| not_followed(None, RedirectProblem::Unreadable))?;
                    if redirect.over_tls && self.tls.is_none() {
                        return Err(not_followed(Some(redirect.endpoint), RedirectProblem::NeedsTls));
                    }
                    if let Some(tls) = &mut self.tls {
                        tls.follow(redirect.endpoint.host());
                    }
                    let rerouted = transport.reroute(redirect.endpoint).await?;
                    for packet in redirect_to(self.port, redirect.connect_data).map_err(stream_error)? {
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
        let lengths = accept.accepted_lengths();
        from_client.set_lengths(lengths);
        from_server.set_lengths(lengths);
        let size = accept.accepted_size().unwrap_or(DEFAULT_PACKET_SIZE);
        let (accept, protection) = self.negotiate(accept, &mut upstream, &mut from_server, lengths).await?;
        send(&mut client, accept.bytes()).await?;
        match protection {
            Some((seal, unseal)) => {
                let to_server = SealedWriter { seal, lengths, size };
                self.stream_sealed(
                    client,
                    upstream,
                    (from_client, to_server),
                    (from_server, unseal, lengths),
                )
                .await?;
            }
            None => {
                send(&mut client, &from_server.take_rest()).await?;
                self.stream(client, upstream, from_client, lengths).await?;
            }
        }
        Ok(None)
    }

    // The client library never learns of it: it sees a server that asked for nothing.
    async fn negotiate(
        &self,
        accept: Packet,
        upstream: &mut Upstream,
        from_server: &mut PacketReader,
        lengths: Lengths,
    ) -> Result<(Packet, Option<(Seal, Unseal)>), DriverError> {
        // TLS already encrypts the connection, so a server that then wants nothing more is no downgrade.
        let level = match (self.encryption, &self.tls) {
            (OracleEncryption::Required, Some(_)) => OracleEncryption::Accepted,
            (level, _) => level,
        };
        if !accept.asks_for_negotiation() {
            return match level {
                OracleEncryption::Required => Err(ConfigError::OracleNetworkEncryption.into()),
                _ => Ok((accept, None)),
            };
        }
        let request = network_encryption::request(level);
        send(upstream, &data_packet([0; 2], &request, lengths).map_err(stream_error)?).await?;
        // Small packets carry the answer in several.
        let mut answer = Vec::new();
        while !network_encryption::is_whole(&answer) {
            let packet = from_server
                .next(upstream)
                .await
                .map_err(stream_error)?
                .ok_or_else(lost)?;
            let (_, piece) = packet.data().ok_or_else(|| {
                DriverError::Protocol("network encryption: the server answered something else".to_owned())
            })?;
            answer.extend_from_slice(piece);
        }
        let agreement = network_encryption::agree(&answer, level)?;
        if let Some(key) = agreement.client_key {
            send(upstream, &data_packet([0; 2], &key, lengths).map_err(stream_error)?).await?;
        }
        Ok((accept.negotiated(), agreement.protection))
    }

    async fn stream<C: TransportStream>(
        &mut self,
        client: C,
        upstream: Upstream,
        mut from_client: PacketReader,
        lengths: Lengths,
    ) -> Result<(), DriverError> {
        let (mut client_reads, mut client_writes) = tokio::io::split(client);
        let (mut server_reads, mut server_writes) = tokio::io::split(upstream);
        let breaks = &mut self.breaks;
        let to_server = async {
            loop {
                match next_to_send(breaks, &mut from_client, &mut client_reads).await? {
                    ToSend::Break => send(&mut server_writes, &break_packet(lengths)).await?,
                    ToSend::Packet(packet) => send(&mut server_writes, packet.bytes()).await?,
                    ToSend::Nothing => return Ok(()),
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

    async fn stream_sealed<C: TransportStream>(
        &mut self,
        client: C,
        upstream: Upstream,
        (mut from_client, mut sealed): (PacketReader, SealedWriter),
        (mut from_server, mut unseal, lengths): (PacketReader, Unseal, Lengths),
    ) -> Result<(), DriverError> {
        let (mut client_reads, mut client_writes) = tokio::io::split(client);
        let (mut server_reads, mut server_writes) = tokio::io::split(upstream);
        let breaks = &mut self.breaks;
        let to_server = async {
            loop {
                match next_to_send(breaks, &mut from_client, &mut client_reads).await? {
                    ToSend::Break => send(&mut server_writes, &break_packet(lengths)).await?,
                    ToSend::Packet(packet) => sealed.send(&mut server_writes, &packet).await?,
                    ToSend::Nothing => return Ok(()),
                }
            }
        };
        let to_client = async {
            loop {
                let packet = from_server.next(&mut server_reads).await.map_err(stream_error)?;
                let packet = packet.ok_or_else(lost)?;
                if packet.is_reset() {
                    unseal.restart()?;
                }
                match packet.data() {
                    Some((flags, payload)) if !payload.is_empty() => {
                        let payload = unseal.unseal(payload)?;
                        let packet = data_packet(flags, &payload, lengths).map_err(stream_error)?;
                        send(&mut client_writes, &packet).await?;
                    }
                    _ if packet.goes_unsealed() => send(&mut client_writes, packet.bytes()).await?,
                    _ => return Err(unsealed()),
                }
            }
        };
        tokio::select! {
            ended = to_server => ended,
            ended = to_client => ended,
        }
    }
}

enum ToSend {
    Break,
    Packet(Packet),
    Nothing,
}

// A break goes before whatever the client sends after asking for it.
async fn next_to_send<R: AsyncRead + Unpin>(
    breaks: &mut mpsc::UnboundedReceiver<()>,
    from_client: &mut PacketReader,
    client: &mut R,
) -> Result<ToSend, DriverError> {
    tokio::select! {
        biased;
        Some(()) = breaks.recv() => Ok(ToSend::Break),
        sent = from_client.next(client) => {
            Ok(sent.map_err(stream_error)?.map_or(ToSend::Nothing, ToSend::Packet))
        }
    }
}

struct SealedWriter {
    seal: Seal,
    lengths: Lengths,
    size: usize,
}

impl SealedWriter {
    // Sealing makes a packet longer, so one that then passes the agreed size goes as two.
    async fn send<W: AsyncWrite + Unpin>(&mut self, server: &mut W, packet: &Packet) -> Result<(), DriverError> {
        match packet.data() {
            Some((flags, payload)) if !payload.is_empty() => {
                let most = self.seal.capacity(self.size.saturating_sub(DATA_HEADER)).max(1);
                for piece in payload.chunks(most) {
                    let piece = self.seal.seal(piece)?;
                    send(server, &data_packet(flags, &piece, self.lengths).map_err(stream_error)?).await?;
                }
                Ok(())
            }
            _ if !packet.goes_unsealed() => Err(unsealed()),
            _ => {
                send(server, packet.bytes()).await?;
                match packet.is_reset() {
                    true => self.seal.restart(),
                    false => Ok(()),
                }
            }
        }
    }
}

async fn send<W: AsyncWriteExt + Unpin>(stream: &mut W, bytes: &[u8]) -> Result<(), DriverError> {
    stream.write_all(bytes).await.map_err(stream_error)?;
    stream.flush().await.map_err(stream_error)
}

fn not_followed(target: Option<NetworkEndpoint>, problem: RedirectProblem) -> DriverError {
    DriverError::Transport(TransportError::Redirect { target, problem })
}

fn unsealed() -> DriverError {
    DriverError::Protocol("network encryption: a packet that should be sealed is not".to_owned())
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
