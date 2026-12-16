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
const CLOSE_GRACE: Duration = Duration::from_secs(2);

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
    // russh keeps a channel confirmed after its opener stopped waiting, so this one is seen through even when the call
    // is gone, and closed below.
    let channel = tokio::select! {
        biased;
        () = ended.cancelled() => return,
        channel = opener.open_session() => channel,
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
            close(&input).await;
            if let Some(Err(error)) = refused {
                let _ = opened.send(Err(error));
            }
            return;
        }
    };
    let (shell, bridge) = bridge(size, early);
    if opened.send(Ok(shell)).is_err() {
        close(&input).await;
        return;
    }
    bridge.run(output, input).await;
    drop(session);
}

// The terminal, then the caller's permit, then the shell. Returns what the shell wrote before the server's yes.
async fn start(
    output: &mut Output,
    input: &Input,
    size: PtySize,
    permit: ShellPermit,
) -> Result<Vec<Bytes>, SshShellError> {
    let mut early = Vec::new();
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
    Ok(early)
}

// The server answers requests in order, and one that closes the channel instead has refused it.
async fn accepted(output: &mut Output, early: &mut Vec<Bytes>) -> bool {
    while let Some(message) = output.wait().await {
        match message {
            ChannelMsg::Success => return true,
            ChannelMsg::Failure | ChannelMsg::Close => return false,
            ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => early.push(data),
            _ => {}
        }
    }
    false
}

async fn close(input: &Input) {
    if tokio::time::timeout(CLOSE_GRACE, input.close()).await.is_err() {
        tracing::debug!("the SSH session did not take a shell's close in time");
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
    // side by side: a shell that does not read its input must still be read and resized.
    async fn run(self, mut output: Output, input: Input) {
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
        if !closed_by_server {
            close(&input).await;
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
            ChannelMsg::ExitStatus { exit_status } => ending.end(PtyExit {
                code: Some(exit_status.cast_signed()),
                signal: None,
            }),
            ChannelMsg::ExitSignal { signal_name, .. } => ending.end(PtyExit {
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

#[derive(Default)]
struct Ending {
    exit: Mutex<Option<PtyExit>>,
    changed: Condvar,
}

impl Ending {
    // The first one stands.
    fn end(&self, exit: PtyExit) {
        lock(&self.exit).get_or_insert(exit);
        self.changed.notify_all();
    }

    fn get(&self) -> Option<PtyExit> {
        *lock(&self.exit)
    }

    fn wait(&self, timeout: Duration) -> Option<PtyExit> {
        let exit = lock(&self.exit);
        *self
            .changed
            .wait_timeout_while(exit, timeout, |exit| exit.is_none())
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }
}

// However the task ends, the runtime's own shutdown included, a thread waiting for the exit gets one.
struct EndOnDrop(Arc<Ending>);

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        self.0.end(PtyExit {
            code: None,
            signal: None,
        });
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
