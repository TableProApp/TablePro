use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub type Notify = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    // Fetch a frame. At most one waits in the queue.
    Redraw,
    TitleChanged { title: String },
    // The raw OSC 7 URI, or the bare path OSC 9 and OSC 1337 send; the app decodes it.
    WorkingDirectory { uri: String },
    Bell,
    // A clipboard write the terminal accepted (core ADR 0139). Only the newest for each target waits in the queue.
    ClipboardWrite { text: String, primary: bool },
    // OSC 9 or OSC 777, within the terminal's rate limit. `title` is empty when the program sent none.
    Notification { title: String, body: String },
    // Always the last event, and sent once.
    Exited { code: Option<i32>, signal: Option<i32> },
}

#[derive(Default)]
struct Queue {
    events: Vec<SessionEvent>,
    redraw_queued: bool,
    finished: bool,
}

// One wake per batch (ADR 0003): notify runs only when the pending flag flips on, and a drain clears the flag before
// it takes the queue, so an event queued during the drain wakes the owner again.
pub(super) struct Events {
    queue: Mutex<Queue>,
    wake_pending: AtomicBool,
    notify: Mutex<Option<Notify>>,
}

impl Events {
    pub(super) fn new(notify: Notify) -> Self {
        Self {
            queue: Mutex::new(Queue::default()),
            wake_pending: AtomicBool::new(false),
            notify: Mutex::new(Some(notify)),
        }
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn push(&self, events: impl IntoIterator<Item = SessionEvent>) {
        if self.enqueue(events) {
            self.wake();
        }
    }

    // Queues without the wake, for a caller under the terminal lock, where the owner's code must not run: it calls
    // `wake` once the lock is released. True when anything new was queued.
    pub(super) fn enqueue(&self, events: impl IntoIterator<Item = SessionEvent>) -> bool {
        let mut queue = self.queue();
        if queue.finished {
            return false;
        }
        let mut queued = false;
        for event in events {
            if event == SessionEvent::Redraw {
                if queue.redraw_queued {
                    continue;
                }
                queue.redraw_queued = true;
            }
            if let SessionEvent::ClipboardWrite { primary, .. } = &event {
                queue.events.retain(
                    |queued| !matches!(queued, SessionEvent::ClipboardWrite { primary: other, .. } if other == primary),
                );
            }
            queue.events.push(event);
            queued = true;
        }
        queued
    }

    #[cfg(test)]
    pub(super) fn finish(&self, exited: SessionEvent) {
        if self.enqueue_exit(exited) {
            self.wake();
        }
    }

    // Exited, last and once, queued as `enqueue` queues.
    pub(super) fn enqueue_exit(&self, exited: SessionEvent) -> bool {
        let mut queue = self.queue();
        if queue.finished {
            return false;
        }
        queue.finished = true;
        queue.events.push(exited);
        true
    }

    pub(super) fn is_finished(&self) -> bool {
        self.queue().finished
    }

    pub(super) fn drain(&self) -> Vec<SessionEvent> {
        self.wake_pending.store(false, Ordering::Release);
        let mut queue = self.queue();
        queue.redraw_queued = false;
        std::mem::take(&mut queue.events)
    }

    #[cfg(all(test, unix))]
    pub(super) fn queued(&self) -> Vec<SessionEvent> {
        self.queue().events.clone()
    }

    // No one can drain once the last handle is gone, so the owner's callback is let go at once.
    pub(super) fn detach(&self) {
        let notify = self.notify.lock().unwrap_or_else(PoisonError::into_inner).take();
        drop(notify);
    }

    pub(super) fn wake(&self) {
        if self.wake_pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let notify = self.notify.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(notify) = notify {
            notify();
        }
    }
}
