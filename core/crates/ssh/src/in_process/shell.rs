// A login shell on a session channel of the SSH session that carries the tunnel (core ADR 0144), as the terminal's
// blocking threads drive one: a reader, a writer and a device over one task that owns the channel.

use std::io::{self, Read, Write};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::Duration;

use bytes::{Buf, Bytes};
use russh::client::Msg;
use russh::{ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Pty, Sig};
use tablepro_core::{LivenessPolicy, TimeoutPhase, TransportError};
use tablepro_process::{PtyChannel, PtyDevice, PtyError, PtyExit, PtySize};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

use super::session::{ChannelOpener, InProcessSession};
use crate::lock;
use crate::shell::{ShellPermit, SshShellError, TERM};

// Messages the terminal has yet to read, each at most the channel's 32 KiB packet. Past them the SSH session waits for
// the terminal, and the tunnel with it, which lasts only as long as the terminal takes to draw them.
const OUTPUT_QUEUE: usize = 64;
// The terminal keeps its own queue of input and cuts a paste into chunks, so one here is enough to hand over.
const INPUT_QUEUE: usize = 1;
// What the shell may print before the server answers a request: far more than a banner, far less than a flood, which
// russh would take in whole while the server withholds its answer.
const EARLY_BYTES: usize = 256 * 1024;
const EARLY_PACKETS: usize = 1024;

// What a terminal of this machine has and a server's pseudo-terminal may not: erasing a whole UTF-8 character, and the
// byte the terminal's Backspace sends. The server's defaults stand for the rest.
const MODES: [(Pty, u32); 2] = [(Pty::IUTF8, 1), (Pty::VERASE, 0x7f)];

type Output = ChannelReadHalf;
type Input = ChannelWriteHalf<Msg>;
type Opened = oneshot::Sender<Result<PtyChannel, SshShellError>>;

impl InProcessSession {
    // The shell keeps the session until its channel closes. Dropping the call closes a channel the server opened for
    // it.
    pub async fn open_shell(
        self: &Arc<Self>,
        size: PtySize,
        liveness: &LivenessPolicy,
        permit: ShellPermit,
    ) -> Result<PtyChannel, SshShellError> {
        if self.is_closed() {
            return Err(self.ended().into());
        }
        let (opened, waiting) = oneshot::channel();
        tokio::spawn(run(Opening {
            opener: self.opener()?,
            session: Arc::downgrade(self),
            size,
            permit,
            opened,
        }));
        match tokio::time::timeout(liveness.ssh_channel_open_timeout, waiting).await {
            Ok(Ok(opened)) => opened,
            Ok(Err(_)) => Err(self.ended().into()),
            Err(_) => Err(TransportError::Timeout {
                phase: TimeoutPhase::SshChannelOpen,
            }
            .into()),
        }
    }
}

struct Opening {
    opener: ChannelOpener,
    // Taken once the channel is open, so an open the server never answers does not keep the session up.
    session: Weak<InProcessSession>,
    size: PtySize,
    permit: ShellPermit,
    opened: Opened,
}

async fn run(opening: Opening) {
    let Opening {
        opener,
        session,
        size,
        permit,
        mut opened,
    } = opening;
    let ended = opener.closed().clone();
    let open = opener.open_session();
    tokio::pin!(open);
    let channel = tokio::select! {
        biased;
        () = ended.cancelled() => return,
        channel = &mut open => channel,
        // The permit, and whatever it holds, goes with the call. russh still hands over a channel the server confirms
        // late, so that one is seen through and closed.
        () = opened.closed() => {
            drop(permit);
            let late = tokio::select! {
                biased;
                () = ended.cancelled() => return,
                late = open => late,
            };
            if let Ok(channel) = late {
                let (output, input) = channel.split();
                close(output, &input, &ended).await;
            }
            return;
        }
    };
    let (mut output, input) = match channel {
        Ok(channel) => channel.split(),
        Err(error) => {
            let _ = opened.send(Err(error));
            return;
        }
    };
    let Some(session) = session.upgrade() else {
        return;
    };
    let started = tokio::select! {
        biased;
        () = ended.cancelled() => return,
        () = opened.closed() => None,
        started = start(&mut output, &input, size, permit) => Some(started),
    };
    let early = match started {
        Some(Ok(early)) => early,
        refused => {
            if let Some(Err(error)) = refused {
                let _ = opened.send(Err(error));
            }
            drop(session);
            close(output, &input, &ended).await;
            return;
        }
    };
    let (shell, bridge) = bridge(size, early);
    if opened.send(Ok(shell)).is_err() {
        drop(session);
        close(output, &input, &ended).await;
        return;
    }
    bridge.run(output, input, session, &ended).await;
}

#[derive(Default)]
struct Early {
    chunks: Vec<Bytes>,
    bytes: usize,
}

impl Early {
    // False once the shell printed more than a server's answer can be waited for with.
    fn keep(&mut self, data: Bytes) -> bool {
        self.bytes = self.bytes.saturating_add(data.len());
        self.chunks.push(data);
        self.bytes <= EARLY_BYTES && self.chunks.len() <= EARLY_PACKETS
    }
}

// The terminal, then the caller's permit, then the shell. Returns what the shell wrote before the server's yes.
async fn start(
    output: &mut Output,
    input: &Input,
    size: PtySize,
    permit: ShellPermit,
) -> Result<Vec<Bytes>, SshShellError> {
    let mut early = Early::default();
    let sent = input
        .request_pty(
            true,
            TERM,
            size.cols.into(),
            size.rows.into(),
            size.pixel_width.into(),
            size.pixel_height.into(),
            &MODES,
        )
        .await;
    if sent.is_err() || !accepted(output, &mut early).await {
        return Err(SshShellError::TerminalRefused);
    }
    if !permit() {
        return Err(SshShellError::NotPermitted);
    }
    if input.request_shell(true).await.is_err() || !accepted(output, &mut early).await {
        return Err(SshShellError::ShellRefused);
    }
    Ok(early.chunks)
}

// The server answers requests in order, and one that closes the channel instead has refused it, as has one that floods
// the channel instead of answering.
async fn accepted(output: &mut Output, early: &mut Early) -> bool {
    while let Some(message) = output.wait().await {
        match message {
            ChannelMsg::Success => return true,
            ChannelMsg::Failure | ChannelMsg::Close => return false,
            ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                if !early.keep(data) {
                    tracing::info!("an SSH server printed too much before it answered a shell's request");
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

// The read half goes first: one nobody drains holds up russh's session loop, and the close with it. Waited for until
// the session itself ends, since a close given up on leaves the shell running on the server.
async fn close(output: Output, input: &Input, ended: &CancellationToken) {
    drop(output);
    tokio::select! {
        biased;
        () = ended.cancelled() => {}
        closed = input.close() => {
            if let Err(error) = closed {
                tracing::debug!(%error, "the SSH session took no close for a shell");
            }
        }
    }
}

fn bridge(size: PtySize, early: Vec<Bytes>) -> (PtyChannel, Bridge) {
    let (output, unread) = mpsc::channel(OUTPUT_QUEUE);
    let (input, typed) = mpsc::channel(INPUT_QUEUE);
    let (resized, sizes) = watch::channel(size);
    let closing = CancellationToken::new();
    let ending = Arc::new(Ending::default());
    let shell = PtyChannel {
        reader: Box::new(ShellReader {
            unread,
            chunk: Bytes::new(),
        }),
        writer: Box::new(ShellWriter { input }),
        device: Arc::new(ShellDevice {
            resized,
            closing: closing.clone(),
            ending: ending.clone(),
        }),
    };
    let bridge = Bridge {
        early,
        output,
        typed,
        sizes,
        closing,
        ending: EndOnDrop(ending),
    };
    (shell, bridge)
}

struct Bridge {
    early: Vec<Bytes>,
    output: mpsc::Sender<Bytes>,
    typed: mpsc::Receiver<Bytes>,
    sizes: watch::Receiver<PtySize>,
    closing: CancellationToken,
    ending: EndOnDrop,
}

impl Bridge {
    // Until the server closes the channel, the SSH session ends or the device closes. Reading, writing and resizing run
    // side by side: a shell that does not read its input must still be read and resized. The shell holds `session` up
    // while it runs, and has ended for the terminal only once its channel is closed.
    async fn run(self, mut output: Output, input: Input, session: Arc<InProcessSession>, ended: &CancellationToken) {
        let Self {
            early,
            output: unread,
            mut typed,
            mut sizes,
            closing,
            ending,
        } = self;
        let closed_by_server = tokio::select! {
            biased;
            () = closing.cancelled() => false,
            closed = read(&mut output, unread, early, &ending.0) => closed,
            () = write(&input, &mut typed) => false,
            () = resize(&input, &mut sizes) => false,
        };
        drop(session);
        if !closed_by_server {
            close(output, &input, ended).await;
        }
    }
}

// True once the server closed the channel, or the session that carried it ended.
async fn read(output: &mut Output, unread: mpsc::Sender<Bytes>, early: Vec<Bytes>, ending: &Ending) -> bool {
    for chunk in early {
        if unread.send(chunk).await.is_err() {
            return false;
        }
    }
    let mut unread = Some(unread);
    while let Some(message) = output.wait().await {
        match message {
            ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                if let Some(unread) = &unread
                    && unread.send(data).await.is_err()
                {
                    return false;
                }
            }
            // The reader ends here, while the exit status may still come.
            ChannelMsg::Eof => unread = None,
            ChannelMsg::ExitStatus { exit_status } => ending.status(PtyExit {
                code: Some(exit_status.cast_signed()),
                signal: None,
            }),
            ChannelMsg::ExitSignal { signal_name, .. } => ending.status(PtyExit {
                code: None,
                signal: signal_number(&signal_name),
            }),
            ChannelMsg::Close => return true,
            _ => {}
        }
    }
    true
}

// Never returns while the channel takes input: the terminal letting its writer go is no reason to end the shell.
async fn write(input: &Input, typed: &mut mpsc::Receiver<Bytes>) {
    while let Some(chunk) = typed.recv().await {
        if input.data_bytes(chunk).await.is_err() {
            break;
        }
    }
    std::future::pending().await
}

async fn resize(input: &Input, sizes: &mut watch::Receiver<PtySize>) {
    while sizes.changed().await.is_ok() {
        let size = *sizes.borrow_and_update();
        let sent = input
            .window_change(
                size.cols.into(),
                size.rows.into(),
                size.pixel_width.into(),
                size.pixel_height.into(),
            )
            .await;
        if sent.is_err() {
            break;
        }
    }
    std::future::pending().await
}

// The numbers every Unix gives these names (POSIX kill); USR1's differs between them, and a name of the server's own
// has none.
fn signal_number(signal: &Sig) -> Option<i32> {
    match signal {
        Sig::HUP => Some(1),
        Sig::INT => Some(2),
        Sig::QUIT => Some(3),
        Sig::ILL => Some(4),
        Sig::ABRT => Some(6),
        Sig::FPE => Some(8),
        Sig::KILL => Some(9),
        Sig::SEGV => Some(11),
        Sig::PIPE => Some(13),
        Sig::ALRM => Some(14),
        Sig::TERM => Some(15),
        Sig::USR1 | Sig::Custom(_) => None,
    }
}

// The server can report an exit and keep the channel, and its output, open: the shell has ended for the terminal only
// once the channel is gone, with the status the server reported first, if any.
#[derive(Default)]
struct Ending {
    state: Mutex<EndState>,
    changed: Condvar,
}

#[derive(Default)]
struct EndState {
    status: Option<PtyExit>,
    over: bool,
}

impl EndState {
    fn exit(&self) -> Option<PtyExit> {
        self.over.then(|| {
            self.status.unwrap_or(PtyExit {
                code: None,
                signal: None,
            })
        })
    }
}

impl Ending {
    fn status(&self, exit: PtyExit) {
        lock(&self.state).status.get_or_insert(exit);
    }

    fn finish(&self) {
        lock(&self.state).over = true;
        self.changed.notify_all();
    }

    fn get(&self) -> Option<PtyExit> {
        lock(&self.state).exit()
    }

    fn wait(&self, timeout: Duration) -> Option<PtyExit> {
        let state = lock(&self.state);
        self.changed
            .wait_timeout_while(state, timeout, |state| !state.over)
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .exit()
    }
}

// However the task ends, the runtime's own shutdown included, a thread waiting for the exit gets one.
struct EndOnDrop(Arc<Ending>);

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        self.0.finish();
    }
}

struct ShellReader {
    unread: mpsc::Receiver<Bytes>,
    chunk: Bytes,
}

impl Read for ShellReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.chunk.is_empty() {
            match self.unread.blocking_recv() {
                Some(chunk) => self.chunk = chunk,
                None => return Ok(0),
            }
        }
        let read = self.chunk.len().min(buf.len());
        self.chunk.copy_to_slice(buf.get_mut(..read).unwrap_or_default());
        Ok(read)
    }
}

struct ShellWriter {
    input: mpsc::Sender<Bytes>,
}

impl Write for ShellWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.input
            .blocking_send(Bytes::copy_from_slice(buf))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct ShellDevice {
    resized: watch::Sender<PtySize>,
    closing: CancellationToken,
    ending: Arc<Ending>,
}

impl PtyDevice for ShellDevice {
    // The newest size wins; one that came after the shell ended goes nowhere.
    fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        self.resized.send_if_modified(|current| {
            let changed = *current != size;
            *current = size;
            changed
        });
        Ok(())
    }

    fn close(&self) {
        self.closing.cancel();
    }

    fn exit(&self) -> Option<PtyExit> {
        self.ending.get()
    }

    fn wait_exit(&self, timeout: Duration) -> Option<PtyExit> {
        self.ending.wait(timeout)
    }
}

impl Drop for ShellDevice {
    fn drop(&mut self) {
        self.closing.cancel();
    }
}
