use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

use tablepro_session::runtime::Tasks;

use super::super::TerminalListener;

// What the session's notify hands to the runtime, so the app's listener never runs on a session thread or under its
// lock (lib.rs, line 1). One call runs at a time, so shut() has one call to wait for.
pub(super) struct Wake {
    pub(super) listener: Box<dyn TerminalListener>,
    pub(super) tasks: Tasks,
    pub(super) gate: Mutex<Gate>,
    pub(super) idle: Condvar,
}

#[derive(Default)]
pub(super) struct Gate {
    shut: bool,
    // A task is queued or calling; a wake meanwhile sets `again` instead of starting a second one.
    running: bool,
    again: bool,
    calling: Option<ThreadId>,
}

impl Wake {
    pub(super) fn schedule(self: &Arc<Self>) {
        {
            let mut gate = self.gate();
            if gate.shut {
                return;
            }
            if gate.running {
                gate.again = true;
                return;
            }
            gate.running = true;
        }
        let wake = Arc::clone(self);
        drop(self.tasks.spawn_task(async move { wake.call() }));
    }

    fn call(&self) {
        loop {
            {
                let mut gate = self.gate();
                gate.again = false;
                if gate.shut {
                    gate.running = false;
                    return;
                }
                gate.calling = Some(thread::current().id());
            }
            // UniFFI panics when the app's callback throws, which loses this wake and not the events.
            if catch_unwind(AssertUnwindSafe(|| self.listener.events_pending())).is_err() {
                tracing::warn!("the app's terminal listener failed, so it was not told about waiting events");
            }
            let mut gate = self.gate();
            gate.calling = None;
            self.idle.notify_all();
            if !gate.again || gate.shut {
                gate.running = false;
                return;
            }
        }
    }

    // Once this returns the listener is never called again. A call running on another thread is waited for; the
    // listener only schedules a drain, so that is short. A drop inside the listener's own call does not wait for itself.
    pub(super) fn shut(&self) {
        let me = thread::current().id();
        let mut gate = self.gate();
        gate.shut = true;
        while gate.calling.is_some_and(|thread| thread != me) {
            gate = self.idle.wait(gate).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn gate(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{OnceLock, Weak, mpsc};
    use std::time::Duration;

    use super::super::tests::Calls;
    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    fn wake(listener: impl Fn() + Send + Sync + 'static) -> Arc<Wake> {
        Arc::new(Wake {
            listener: Box::new(Calls(Box::new(listener))),
            tasks: crate::runtime::tasks().unwrap(),
            gate: Mutex::new(Gate::default()),
            idle: Condvar::new(),
        })
    }

    #[test]
    fn a_shut_wake_never_reaches_the_listener() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let wake = wake(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });

        wake.call();
        wake.shut();
        wake.call();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn shut_waits_for_a_call_running_on_another_thread() {
        let (entered, has_entered) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let (entered, released) = (Mutex::new(entered), Mutex::new(released));
        let wake = wake(move || {
            entered.lock().unwrap().send(()).unwrap();
            released.lock().unwrap().recv().unwrap();
        });
        let calling = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.call()
        });
        has_entered.recv_timeout(WAIT).unwrap();

        let shutting = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.shut()
        });
        thread::sleep(Duration::from_millis(100));
        let waited = !shutting.is_finished();
        release.send(()).unwrap();

        assert!(waited);
        shutting.join().unwrap();
        calling.join().unwrap();
    }

    #[test]
    fn a_drop_inside_the_listener_does_not_wait_for_itself() {
        let slot = Arc::new(OnceLock::<Weak<Wake>>::new());
        let inside = Arc::clone(&slot);
        let wake = wake(move || {
            if let Some(wake) = inside.get().and_then(Weak::upgrade) {
                wake.shut();
            }
        });
        slot.set(Arc::downgrade(&wake)).unwrap();
        let (done, finished) = mpsc::channel();

        let calling = thread::spawn({
            let wake = Arc::clone(&wake);
            move || {
                wake.call();
                done.send(()).unwrap();
            }
        });

        finished.recv_timeout(WAIT).unwrap();
        calling.join().unwrap();
        assert!(wake.gate().shut);
    }

    // A listener whose first call holds until released, counting its calls and how many ran at once.
    struct Held {
        calls: AtomicUsize,
        running: AtomicUsize,
        most: AtomicUsize,
        entered: Mutex<mpsc::Sender<()>>,
        release: Mutex<mpsc::Receiver<()>>,
    }

    fn held() -> (Arc<Wake>, Arc<Held>, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered, has_entered) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let held = Arc::new(Held {
            calls: AtomicUsize::new(0),
            running: AtomicUsize::new(0),
            most: AtomicUsize::new(0),
            entered: Mutex::new(entered),
            release: Mutex::new(released),
        });
        let seen = Arc::clone(&held);
        let wake = wake(move || {
            let now = seen.running.fetch_add(1, Ordering::SeqCst) + 1;
            seen.most.fetch_max(now, Ordering::SeqCst);
            if seen.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                seen.entered.lock().unwrap().send(()).unwrap();
                seen.release.lock().unwrap().recv().unwrap();
            }
            seen.running.fetch_sub(1, Ordering::SeqCst);
        });
        (wake, held, has_entered, release)
    }

    fn settle(held: &Held, calls: usize) {
        let deadline = std::time::Instant::now() + WAIT;
        while held.calls.load(Ordering::SeqCst) < calls && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn a_wake_during_a_call_runs_the_listener_once_after_it_and_never_beside_it() {
        let (wake, held, has_entered, release) = held();

        wake.schedule();
        has_entered.recv_timeout(WAIT).unwrap();
        wake.schedule();
        wake.schedule();
        thread::sleep(Duration::from_millis(100));
        let during = held.calls.load(Ordering::SeqCst);
        release.send(()).unwrap();
        settle(&held, 2);

        assert_eq!(during, 1);
        assert_eq!(held.calls.load(Ordering::SeqCst), 2);
        assert_eq!(held.most.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn shut_with_a_wake_waiting_behind_a_call_returns_only_after_it_and_runs_no_more() {
        let (wake, held, has_entered, release) = held();
        wake.schedule();
        has_entered.recv_timeout(WAIT).unwrap();
        wake.schedule();

        let shutting = thread::spawn({
            let wake = Arc::clone(&wake);
            move || wake.shut()
        });
        thread::sleep(Duration::from_millis(100));
        let waited = !shutting.is_finished();
        release.send(()).unwrap();
        shutting.join().unwrap();
        let running_after_shut = held.running.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(100));

        assert!(waited);
        assert_eq!(running_after_shut, 0);
        assert_eq!(held.calls.load(Ordering::SeqCst), 1);
        assert_eq!(held.most.load(Ordering::SeqCst), 1);
    }
}
