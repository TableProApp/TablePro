use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use tablepro_process::pty::PtyExit;

use super::SessionError;
use super::events::SessionEvent;
use super::inner::Inner;
use crate::vt::Clear;

const READ_BUFFER: usize = 64 * 1024;
// A program can close its terminal and keep running; past this it is closed like any other.
const EXIT_WAIT: Duration = Duration::from_secs(3);
// The pseudo-terminal's own grace before it kills the group, with room to spare.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
const CREDENTIAL_POLL: Duration = Duration::from_secs(60);

pub(super) fn start(
    name: &'static str,
    what: &'static str,
    body: impl FnOnce() + Send + 'static,
) -> Result<(), SessionError> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(body)
        .map(drop)
        .map_err(|error| SessionError::ThreadFailed {
            what,
            io_kind: error.kind(),
        })
}

pub(super) fn read(inner: &Arc<Inner>, mut reader: Box<dyn Read + Send>) {
    // A panic here must still end the session with Exited, or the owner would wait for it forever.
    let read = catch_unwind(AssertUnwindSafe(|| drain(inner, &mut *reader)));
    if read.is_err() {
        tracing::error!("the terminal's reader panicked");
        inner.close();
    }
    drop(reader);
    finish(inner);
}

fn drain(inner: &Inner, reader: &mut dyn Read) {
    let mut buf = vec![0u8; READ_BUFFER];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return,
            Ok(read) => {
                let bytes = buf.get(..read).unwrap_or_default();
                if inner.locked(true, |screen| screen.output(bytes)) == Some(Clear::Done) {
                    inner.clear_host();
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                tracing::debug!(%error, "the terminal's output ended with an error");
                return;
            }
        }
    }
}

fn finish(inner: &Inner) {
    let exit = inner.device.wait_exit(EXIT_WAIT).or_else(|| {
        tracing::debug!("the terminal's output ended before its program; closing it");
        inner.close();
        inner.device.wait_exit(CLOSE_WAIT)
    });
    inner.drop_credentials();
    inner.stop_input();
    // No one is left to end a synchronized update, so the last screen shows now rather than after the limit.
    let outcome = inner.locked(false, |screen| {
        screen.terminal.release_render_hold();
        screen.end_output()
    });
    if matches!(outcome, Some(Clear::Done | Clear::ScrollbackOnly)) {
        inner.events.push([SessionEvent::Redraw]);
    }
    inner.holds.stop();
    let PtyExit { code, signal } = exit.unwrap_or(PtyExit {
        code: None,
        signal: None,
    });
    // Under the terminal lock, as a clear queues its Redraw, so the two never interleave.
    let queued = {
        let _screen = inner.screen();
        inner.events.enqueue_exit(SessionEvent::Exited { code, signal })
    };
    if queued {
        inner.events.wake();
    }
}

pub(super) fn time_holds(inner: &Inner) {
    while inner.holds.wait_due() {
        inner.events.push([SessionEvent::Redraw]);
    }
}

pub(super) fn write(
    mut writer: Box<dyn Write + Send>,
    queue: &Receiver<Vec<u8>>,
    closed: &AtomicBool,
    queued: &AtomicUsize,
) {
    while let Ok(chunk) = queue.recv() {
        if closed.load(Ordering::Acquire) {
            return;
        }
        if let Err(error) = writer.write_all(&chunk) {
            tracing::debug!(%error, "the terminal's input stopped");
            return;
        }
        queued.fetch_sub(chunk.len(), Ordering::AcqRel);
    }
}

// A program with credentials loses them the moment it exits, even while a job it left keeps the terminal open.
pub(super) fn watch_credentials(inner: &Weak<Inner>) {
    loop {
        let Some(inner) = inner.upgrade() else { return };
        if !inner.has_credentials() {
            return;
        }
        if inner.device.wait_exit(CREDENTIAL_POLL).is_some() {
            inner.drop_credentials();
            return;
        }
    }
}
