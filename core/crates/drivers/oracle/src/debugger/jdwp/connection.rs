use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::packet::{HANDSHAKE, HEADER_LENGTH, Header, JdwpError, PacketKind, packet};
use super::requests::{COMPOSITE_EVENT, Command};

// Every command the server answers is a lookup, so a peer that takes this long has stopped answering.
pub(in crate::debugger) const REPLY_TIMEOUT: Duration = Duration::from_secs(15);

// Every event suspends the server until it is told to go on, so more than a few unread ones is a peer that floods.
const EVENTS_UNREAD: usize = 64;

// An event names a class or a place, which takes a few hundred bytes. The unread ones are all kept in memory.
const LONGEST_EVENT: usize = 64 * 1_024;

type Reply = Result<Vec<u8>, JdwpError>;

// One conversation: replies find their command by its id, and events come out in order, unread, because the first can
// come before the id sizes are known. Closing it ends the session at the other end.
pub(in crate::debugger) struct Connection {
    shared: Arc<Shared>,
    outgoing: mpsc::UnboundedSender<Vec<u8>>,
    next_id: AtomicU32,
    reply_timeout: Duration,
}

struct Shared {
    waiting: Mutex<HashMap<u32, oneshot::Sender<Reply>>>,
    closed: CancellationToken,
}

pub(in crate::debugger) type RawEvents = mpsc::Receiver<Vec<u8>>;

impl Connection {
    // Either side may speak first: the server does, and the protocol has the debugger do it.
    pub(super) async fn open<S>(mut stream: S, reply_timeout: Duration) -> Result<(Self, RawEvents), JdwpError>
    where
        S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        let failed = |_| JdwpError::HandshakeFailed;
        stream.write_all(HANDSHAKE).await.map_err(failed)?;
        let mut greeting = [0; HANDSHAKE.len()];
        stream.read_exact(&mut greeting).await.map_err(failed)?;
        if greeting != *HANDSHAKE {
            return Err(JdwpError::HandshakeFailed);
        }
        let shared = Arc::new(Shared {
            waiting: Mutex::default(),
            closed: CancellationToken::new(),
        });
        let (outgoing, sent) = mpsc::unbounded_channel();
        let (events, received) = mpsc::channel(EVENTS_UNREAD);
        let (reader, writer) = tokio::io::split(stream);
        tokio::spawn(shared.clone().until_closed(write(writer, sent)));
        tokio::spawn(shared.clone().until_closed(read(reader, shared.clone(), events)));
        let connection = Self {
            shared,
            outgoing,
            next_id: AtomicU32::new(1),
            reply_timeout,
        };
        Ok((connection, received))
    }

    // A reply that does not come in time closes the connection.
    pub(super) async fn send(&self, (set, command): Command, body: &[u8]) -> Reply {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, replied) = oneshot::channel();
        {
            let mut waiting = self.shared.waiting.lock().unwrap_or_else(PoisonError::into_inner);
            if self.shared.closed.is_cancelled() {
                return Err(JdwpError::Closed);
            }
            waiting.insert(id, reply);
        }
        let _ = self
            .outgoing
            .send(packet(id, PacketKind::Command { set, command }, body));
        match tokio::time::timeout(self.reply_timeout, replied).await {
            Ok(reply) => reply.unwrap_or(Err(JdwpError::Closed)),
            Err(_) => {
                tracing::warn!("the JDWP peer did not answer a command in time");
                self.close();
                Err(JdwpError::TimedOut)
            }
        }
    }

    pub(in crate::debugger) fn close(&self) {
        self.shared.close();
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    fn close(&self) {
        self.closed.cancel();
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    // The socket closes once both halves are gone, so the end of either ends the other.
    async fn until_closed(self: Arc<Self>, work: impl Future<Output = Result<(), JdwpError>>) {
        let ended = tokio::select! {
            biased;
            () = self.closed.cancelled() => Ok(()),
            ended = work => ended,
        };
        if let Err(error) = ended {
            tracing::debug!(?error, "the JDWP connection ended");
        }
        self.close();
    }

    fn answer(&self, id: u32, reply: Reply) {
        let waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
        if let Some(waiting) = waiting {
            let _ = waiting.send(reply);
        }
    }
}

async fn write(
    mut writer: impl AsyncWrite + Unpin,
    mut packets: mpsc::UnboundedReceiver<Vec<u8>>,
) -> Result<(), JdwpError> {
    while let Some(packet) = packets.recv().await {
        writer.write_all(&packet).await.map_err(|_| JdwpError::Closed)?;
        writer.flush().await.map_err(|_| JdwpError::Closed)?;
    }
    Ok(())
}

async fn read(
    mut reader: impl AsyncRead + Unpin,
    shared: Arc<Shared>,
    events: mpsc::Sender<Vec<u8>>,
) -> Result<(), JdwpError> {
    loop {
        let mut header = [0; HEADER_LENGTH];
        reader.read_exact(&mut header).await.map_err(|_| JdwpError::Closed)?;
        let header = Header::read(header)?;
        if matches!(header.kind, PacketKind::Command { .. }) && header.body_length > LONGEST_EVENT {
            return Err(JdwpError::Malformed);
        }
        // Grows with what arrives, not with the length the peer claims.
        let mut body = Vec::new();
        let limit = u64::try_from(header.body_length).unwrap_or(u64::MAX);
        let mut limited = (&mut reader).take(limit);
        limited.read_to_end(&mut body).await.map_err(|_| JdwpError::Closed)?;
        if body.len() != header.body_length {
            return Err(JdwpError::Closed);
        }
        match header.kind {
            PacketKind::Reply { error: 0 } => shared.answer(header.id, Ok(body)),
            PacketKind::Reply { error } => shared.answer(header.id, Err(JdwpError::Reply(error))),
            PacketKind::Command { set, command } if (set, command) == COMPOSITE_EVENT => {
                events.try_send(body).map_err(|_| JdwpError::Malformed)?;
            }
            PacketKind::Command { .. } => {}
        }
    }
}

#[cfg(test)]
#[path = "connection_tests.rs"]
mod tests;
