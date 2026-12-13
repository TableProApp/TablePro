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
        let mut queued = false;
        {
            let mut queue = self.queue();
            if queue.finished {
                return;
            }
            for event in events {
                if event == SessionEvent::Redraw {
                    if queue.redraw_queued {
                        continue;
                    }
                    queue.redraw_queued = true;
                }
                queue.events.push(event);
                queued = true;
            }
        }
        if queued {
            self.wake();
        }
    }

    pub(super) fn finish(&self, exited: SessionEvent) {
        {
            let mut queue = self.queue();
            if queue.finished {
                return;
            }
            queue.finished = true;
            queue.events.push(exited);
        }
        self.wake();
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

    fn wake(&self) {
        if self.wake_pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let notify = self.notify.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(notify) = notify {
            notify();
        }
    }
}
