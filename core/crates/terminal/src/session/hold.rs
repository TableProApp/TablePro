use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::vt::HOLD_LIMIT;

// The view lets a synchronized update that never ends through once the library's limit has passed, but only on a
// fetch. This is when the owner should fetch: a little after the limit, so the view's own check has passed too.
const MARGIN: Duration = Duration::from_millis(20);

#[derive(Default)]
struct State {
    due: Option<Instant>,
    stopped: bool,
}

// One per session, for its timer thread, which sleeps until a hold is pending and ends when the session does.
#[derive(Default)]
pub(super) struct Holds {
    state: Mutex<State>,
    changed: Condvar,
}

impl Holds {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn begin(&self) {
        self.state().due = Some(Instant::now() + HOLD_LIMIT + MARGIN);
        self.changed.notify_all();
    }

    pub(super) fn end(&self) {
        self.state().due = None;
    }

    #[cfg(all(test, unix))]
    pub(super) fn pending(&self) -> bool {
        self.state().due.is_some()
    }

    pub(super) fn stop(&self) {
        self.state().stopped = true;
        self.changed.notify_all();
    }

    // Blocks until a pending hold is due, true, or the session ended, false.
    pub(super) fn wait_due(&self) -> bool {
        let mut state = self.state();
        loop {
            if state.stopped {
                return false;
            }
            state = match state.due {
                None => self.changed.wait(state).unwrap_or_else(PoisonError::into_inner),
                Some(due) => {
                    let now = Instant::now();
                    if now >= due {
                        state.due = None;
                        return true;
                    }
                    self.changed
                        .wait_timeout(state, due - now)
                        .map_or_else(|poisoned| poisoned.into_inner().0, |(state, _)| state)
                }
            };
        }
    }
}
