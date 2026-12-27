use std::sync::{Arc, Mutex, PoisonError};

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio_util::sync::CancellationToken;

use super::packet::{HANDSHAKE, HEADER_LENGTH, Header, PacketKind, packet};
use super::requests::{COMPOSITE_EVENT, Command};

// Past it, what is tested loops.
const MOST_COMMANDS: usize = 5_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sent {
    pub(super) command: Command,
    pub(super) body: Vec<u8>,
}

pub(super) struct Answer {
    // Bodies of the events that come before the reply, and of those that come after it.
    pub(super) before: Vec<Vec<u8>>,
    pub(super) error: u16,
    pub(super) reply: Vec<u8>,
    pub(super) after: Vec<Vec<u8>>,
}

impl Answer {
    pub(super) fn reply(reply: Vec<u8>) -> Self {
        Self {
            before: Vec::new(),
            error: 0,
            reply,
            after: Vec::new(),
        }
    }

    pub(super) fn refused(error: u16) -> Self {
        Self {
            error,
            ..Self::reply(Vec::new())
        }
    }
}

// The server's side of a conversation. A command with no answer stays in flight. It ends when either side closes.
#[derive(Clone)]
pub(super) struct RespondingPeer {
    sent: Arc<Mutex<Vec<Sent>>>,
    close: CancellationToken,
    pub(super) closed: CancellationToken,
}

impl RespondingPeer {
    pub(super) fn start(respond: impl FnMut(&Sent) -> Option<Answer> + Send + 'static) -> (Self, DuplexStream) {
        let (near, far) = tokio::io::duplex(1 << 20);
        let peer = Self {
            sent: Arc::default(),
            close: CancellationToken::new(),
            closed: CancellationToken::new(),
        };
        let (playing, closed) = (peer.clone(), peer.closed.clone().drop_guard());
        tokio::spawn(async move {
            let _closed = closed;
            tokio::select! {
                () = playing.close.cancelled() => {}
                _ = playing.play(far, respond) => {}
            }
        });
        (peer, near)
    }

    async fn play(
        &self,
        mut stream: DuplexStream,
        mut respond: impl FnMut(&Sent) -> Option<Answer>,
    ) -> std::io::Result<()> {
        stream.write_all(HANDSHAKE).await?;
        stream.read_exact(&mut [0; HANDSHAKE.len()]).await?;
        loop {
            let mut header = [0; HEADER_LENGTH];
            stream.read_exact(&mut header).await?;
            let header = Header::read(header).unwrap();
            let mut body = vec![0; header.body_length];
            stream.read_exact(&mut body).await?;
            let PacketKind::Command { set, command } = header.kind else {
                continue;
            };
            let sent = Sent {
                command: (set, command),
                body,
            };
            let answer = respond(&sent);
            {
                let mut all = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
                assert!(all.len() < MOST_COMMANDS, "the session asks without an end");
                all.push(sent);
            }
            let Some(answer) = answer else {
                continue;
            };
            let (set, command) = COMPOSITE_EVENT;
            let event = |body: &Vec<u8>| packet(1, PacketKind::Command { set, command }, body);
            for body in &answer.before {
                stream.write_all(&event(body)).await?;
            }
            let reply = packet(header.id, PacketKind::Reply { error: answer.error }, &answer.reply);
            stream.write_all(&reply).await?;
            for body in &answer.after {
                stream.write_all(&event(body)).await?;
            }
        }
    }

    pub(super) fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(super) fn close(&self) {
        self.close.cancel();
    }
}
