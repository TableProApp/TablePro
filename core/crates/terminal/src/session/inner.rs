use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tablepro_process::pty::PtyControl;

use super::SessionError;
use super::events::{Events, SessionEvent};
use super::hold::Holds;
use super::input::PASTE_LIMIT;
use super::launch::TermSize;
use crate::credentials::SessionDir;
use crate::vt::{Clear, Effect, KeyOptions, Terminal};

// Each queued write is at most this long, so a closed session drops the rest of a long paste between two of them.
const CHUNK: usize = 16 * 1024;
// What pastes may leave queued for a program that reads slowly or not at all.
pub(super) const PASTE_BUDGET: usize = 2 * PASTE_LIMIT;
// Room past the pastes' budget for keys and the terminal's replies, so a stuck paste never takes the keyboard too.
pub(super) const TYPING_BUDGET: usize = PASTE_BUDGET + 1024 * 1024;

enum Refused {
    Closed,
    Full { queued: usize },
}

pub(super) struct Screen {
    pub(super) terminal: Terminal,
    pub(super) key_options: KeyOptions,
    // A clear asked for while the output stopped inside a sequence, run as soon as that sequence ends.
    clear_waiting: bool,
    output_ended: bool,
}

impl Screen {
    pub(super) fn new(terminal: Terminal, key_options: KeyOptions) -> Self {
        Self {
            terminal,
            key_options,
            clear_waiting: false,
            output_ended: false,
        }
    }

    pub(super) fn clear(&mut self) -> Clear {
        let mut outcome = self.terminal.clear();
        if outcome == Clear::MidSequence && self.output_ended {
            // No more output will end the sequence, so CAN does.
            self.terminal.write(b"\x18");
            outcome = self.terminal.clear();
        }
        self.clear_waiting = outcome == Clear::MidSequence;
        outcome
    }

    // The program's output, and the outcome of a clear that waited for its sequence to end, when one ran on the way.
    pub(super) fn output(&mut self, bytes: &[u8]) -> Option<Clear> {
        if !self.clear_waiting {
            self.terminal.write(bytes);
            return None;
        }
        let taken = self.terminal.write_to_ground(bytes);
        let outcome = self.clear();
        self.terminal.write(bytes.get(taken..).unwrap_or_default());
        Some(outcome)
    }

    pub(super) fn end_output(&mut self) -> Option<Clear> {
        self.output_ended = true;
        self.clear_waiting.then(|| self.clear())
    }
}

pub(super) struct Inner {
    screen: Mutex<Screen>,
    // Held across a whole resize, so the terminal and the pseudo-terminal always change in the same order.
    pub(super) size: Mutex<TermSize>,
    pub(super) events: Events,
    pub(super) holds: Holds,
    input: Mutex<Option<Sender<Vec<u8>>>>,
    // Bytes queued and not yet written; the writer takes off what it wrote.
    pub(super) queued: Arc<AtomicUsize>,
    // Counts what the user sent, so the view can tell their typing from a program's output.
    pub(super) inputs: AtomicU64,
    pub(super) closed: Arc<AtomicBool>,
    pub(super) control: Arc<PtyControl>,
    // The client's credential folder and the folders held with it, removed when it exits.
    credentials: Mutex<Vec<SessionDir>>,
}

impl Inner {
    pub(super) fn new(
        screen: Screen,
        size: TermSize,
        events: Events,
        input: Sender<Vec<u8>>,
        control: Arc<PtyControl>,
        credentials: Vec<SessionDir>,
    ) -> Self {
        Self {
            screen: Mutex::new(screen),
            size: Mutex::new(size),
            events,
            holds: Holds::default(),
            input: Mutex::new(Some(input)),
            queued: Arc::new(AtomicUsize::new(0)),
            inputs: AtomicU64::new(0),
            closed: Arc::new(AtomicBool::new(false)),
            control,
            credentials: Mutex::new(credentials),
        }
    }

    // Outside the terminal lock. The bundled ConPTY host keeps its own copy of the screen and repaints from it, so a
    // clear it never heard of comes back on its next repaint. Output the host sent before this call and the reader had
    // not read yet stays on the view and leaves the host's copy, and a resize can pass a clear that waited for its
    // sequence: windows of milliseconds, kept as core ADR 0133 says.
    pub(super) fn clear_host(&self) {
        if !self.closed.load(Ordering::Acquire) {
            self.control.clear();
        }
    }

    pub(super) fn screen(&self) -> MutexGuard<'_, Screen> {
        self.screen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Runs `body` under the terminal lock, then acts on what the terminal asked for once the lock is released.
    pub(super) fn locked<R>(&self, redraw: bool, body: impl FnOnce(&mut Screen) -> R) -> R {
        let (result, effects) = {
            let mut screen = self.screen();
            let result = body(&mut screen);
            (result, self.take_effects(&mut screen))
        };
        self.apply(effects, redraw);
        result
    }

    // Call with the terminal lock held: the hold timer follows the holds in the order the terminal made them, which a
    // thread acting on its effects after unlocking could reverse.
    pub(super) fn take_effects(&self, screen: &mut Screen) -> Vec<Effect> {
        let effects = screen.terminal.take_effects();
        for effect in &effects {
            match effect {
                Effect::RenderHold(true) => self.holds.begin(),
                Effect::RenderHold(false) => self.holds.end(),
                _ => {}
            }
        }
        effects
    }

    pub(super) fn apply(&self, effects: Vec<Effect>, redraw: bool) {
        let mut events = Vec::new();
        if redraw {
            events.push(SessionEvent::Redraw);
        }
        for effect in effects {
            match effect {
                Effect::WritePty(bytes) => {
                    self.send(bytes);
                }
                Effect::Title(title) => events.push(SessionEvent::TitleChanged { title }),
                Effect::WorkingDirectory(uri) => events.push(SessionEvent::WorkingDirectory { uri }),
                Effect::Bell => events.push(SessionEvent::Bell),
                Effect::RenderHold(_) | Effect::Reset => events.push(SessionEvent::Redraw),
                Effect::ClipboardWrite { text, primary } => events.push(SessionEvent::ClipboardWrite { text, primary }),
                Effect::Notification { title, body } => events.push(SessionEvent::Notification { title, body }),
            }
        }
        if !events.is_empty() {
            self.events.push(events);
        }
    }

    // Keys, typed text and the terminal's replies. Never blocks: false once the session is closed, its program ended
    // or the queue is past even the typing budget.
    pub(super) fn send(&self, bytes: Vec<u8>) -> bool {
        if bytes.is_empty() {
            return false;
        }
        match self.queue(bytes, TYPING_BUDGET) {
            Ok(()) => true,
            Err(Refused::Closed) => false,
            Err(Refused::Full { queued }) => {
                tracing::debug!(queued, "the program is not reading its input; dropped what was typed");
                false
            }
        }
    }

    // Whole or not at all: a paste that does not fit the budget queues nothing.
    pub(super) fn send_paste(&self, bytes: Vec<u8>) -> Result<(), SessionError> {
        let len = bytes.len();
        self.queue(bytes, PASTE_BUDGET).map_err(|refused| match refused {
            Refused::Closed => SessionError::Closed,
            Refused::Full { queued } => SessionError::InputFull {
                len,
                queued,
                limit: PASTE_BUDGET,
            },
        })
    }

    fn queue(&self, bytes: Vec<u8>, budget: usize) -> Result<(), Refused> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Refused::Closed);
        }
        let input = self.input.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(input) = input.as_ref() else {
            return Err(Refused::Closed);
        };
        let len = bytes.len();
        let reserved = self.queued.fetch_update(Ordering::AcqRel, Ordering::Acquire, |queued| {
            queued.checked_add(len).filter(|total| *total <= budget)
        });
        if let Err(queued) = reserved {
            return Err(Refused::Full { queued });
        }
        let sent = match len <= CHUNK {
            true => input.send(bytes).is_ok(),
            false => bytes.chunks(CHUNK).all(|chunk| input.send(chunk.to_vec()).is_ok()),
        };
        match sent {
            true => Ok(()),
            false => Err(Refused::Closed),
        }
    }

    pub(super) fn note_input(&self) {
        self.inputs.fetch_add(1, Ordering::AcqRel);
    }

    // The writer ends once the queue it drains has no sender left.
    pub(super) fn stop_input(&self) {
        let input = self.input.lock().unwrap_or_else(PoisonError::into_inner).take();
        drop(input);
    }

    // The folder is removed under the lock, so whichever thread comes second waits until it is gone.
    pub(super) fn drop_credentials(&self) {
        let mut credentials = self.credentials.lock().unwrap_or_else(PoisonError::into_inner);
        drop(std::mem::take(&mut *credentials));
    }

    pub(super) fn has_credentials(&self) -> bool {
        !self
            .credentials
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    pub(super) fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop_input();
        self.control.close();
    }

    pub(super) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
}
