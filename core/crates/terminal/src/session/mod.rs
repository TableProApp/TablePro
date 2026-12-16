// A terminal session: a program on a pseudo-terminal, a reader thread that feeds its output to the terminal, a writer
// thread that sends it input, and the events the owner drains after one coalesced wake (core ADR 0132, Threads).

mod display;
mod error;
mod events;
mod hold;
mod inner;
mod input;
mod launch;
mod threads;
mod view;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, Weak, mpsc};

use tablepro_process::pty::{self, PtyChild, PtyControl, PtyExit};

pub use error::SessionError;
pub use events::{Notify, SessionEvent};
pub use input::PASTE_LIMIT;
pub use launch::{LaunchGuard, LaunchRefused, SessionCommand, SessionConfig, TermSize};
pub use view::SessionView;

use events::Events;
use inner::{Inner, Screen};
use launch::{Held, Launch};

use crate::vt::{Terminal, VtError};

// Dropping the last clone closes the session; the threads then end on their own.
#[derive(Clone)]
pub struct Session {
    handle: Arc<Handle>,
}

struct Handle {
    inner: Arc<Inner>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.inner.events.detach();
        self.inner.close();
    }
}

impl Session {
    // `notify` runs on the session's reader thread, or on the thread of a call that queued an event, never under a
    // lock. It should only schedule a drain_events on the owner's thread.
    pub fn spawn(config: SessionConfig, notify: Notify) -> Result<Self, SessionError> {
        let SessionConfig {
            command,
            size,
            scrollback_lines,
            theme,
            key_options,
            cwd,
            env,
            env_remove,
            app_version,
            held,
            guard,
        } = config;
        if size.cols == 0 || size.rows == 0 {
            return Err(VtError::InvalidSize {
                cols: size.cols,
                rows: size.rows,
            }
            .into());
        }
        let mut terminal = Terminal::new(size.cols, size.rows, scrollback_lines)?;
        terminal.set_theme(&theme)?;
        terminal.resize(size.cols, size.rows, size.cell_width_px, size.cell_height_px)?;
        let Launch {
            mut command,
            credentials,
        } = launch::launch(command, cwd, env, env_remove, &app_version)?;
        if let Some(guard) = guard {
            guard().map_err(|LaunchRefused| SessionError::LaunchRefused)?;
        }
        let credentials: Vec<Held> = credentials
            .into_iter()
            .map(|dir| Box::new(dir) as Held)
            .chain(held)
            .collect();
        let credentials = Arc::new(Mutex::new(credentials));
        command.held = Some(Arc::clone(&credentials) as _);
        let PtyChild {
            reader,
            writer,
            control,
        } = pty::spawn(command, size.pty()).map_err(SessionError::SpawnFailed)?;
        let (input, queue) = mpsc::channel();
        let inner = Arc::new(Inner::new(
            Screen::new(terminal, key_options),
            size,
            Events::new(notify),
            input,
            control,
            credentials,
        ));
        let closed = Arc::clone(&inner.closed);
        let queued = Arc::clone(&inner.queued);
        let started = threads::start("tablepro-term-write", "writer", move || {
            threads::write(writer, &queue, &closed, &queued);
        })
        .and_then(|()| {
            let reading = Arc::clone(&inner);
            threads::start("tablepro-term-read", "reader", move || threads::read(&reading, reader))
        });
        if let Err(error) = started {
            inner.close();
            return Err(error);
        }
        let timing = Arc::clone(&inner);
        // Without it a program that never ends a synchronized update leaves the view still until its next output.
        if let Err(error) = threads::start("tablepro-term-hold", "hold timer", move || threads::time_holds(&timing)) {
            tracing::warn!(code = error.code(), "no thread to time synchronized updates");
        }
        if inner.has_credentials() {
            let watched = Arc::downgrade(&inner);
            // The reader drops them too, once the output ends, so a missing watcher only delays the removal.
            if let Err(error) = threads::start("tablepro-term-creds", "credentials", move || {
                threads::watch_credentials(&watched);
            }) {
                tracing::warn!(code = error.code(), "no thread to remove the credentials at exit");
            }
        }
        Ok(Self {
            handle: Arc::new(Handle { inner }),
        })
    }

    fn inner(&self) -> &Inner {
        &self.handle.inner
    }

    // Clears the wake before taking the queue, so whatever is queued after this call wakes the owner again.
    pub fn drain_events(&self) -> Vec<SessionEvent> {
        self.inner().events.drain()
    }

    pub fn open_view(&self) -> Result<SessionView, SessionError> {
        SessionView::open(Arc::clone(&self.handle.inner))
    }

    // Returns at once. Input stops, the program gets a hangup and, after a grace, a kill; Exited still arrives.
    pub fn close(&self) {
        self.inner().close();
    }

    pub fn is_closed(&self) -> bool {
        self.inner().is_closed()
    }

    pub fn pid(&self) -> u32 {
        self.inner().control.pid()
    }

    // Known as soon as the program ends, which can be before Exited, since Exited also waits for the output's end.
    pub fn exit_status(&self) -> Option<PtyExit> {
        self.inner().control.exit()
    }

    // For what serves the program alone, such as a relay to its server (core ADR 0143): it keeps the session no more
    // open than its owner does.
    pub fn program(&self) -> SessionProgram {
        SessionProgram {
            inner: Arc::downgrade(&self.handle.inner),
            control: Arc::clone(&self.inner().control),
        }
    }
}

// The session's program: its process, and a close that reaches the session only while it is open.
#[derive(Clone)]
pub struct SessionProgram {
    inner: Weak<Inner>,
    control: Arc<PtyControl>,
}

impl SessionProgram {
    // As Session::close. A session already dropped was closed with it.
    pub fn close(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.close();
        }
    }

    pub fn control(&self) -> &PtyControl {
        &self.control
    }
}

impl std::fmt::Debug for SessionProgram {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SessionProgram")
            .field("pid", &self.control.pid())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Session")
            .field("pid", &self.pid())
            .field("closed", &self.is_closed())
            .finish_non_exhaustive()
    }
}
