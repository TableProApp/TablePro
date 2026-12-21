mod clear;
mod events;
mod remote;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use super::*;
use crate::a11y::visible_text;

const WAIT: Duration = Duration::from_secs(10);
const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width_px: 8,
    cell_height_px: 16,
};

// A session as an app holds it: a view it fetches from, and a notify that counts wakes and signals the test.
struct Probe {
    session: Session,
    view: SessionView,
    wakes: Arc<AtomicUsize>,
    woken: Receiver<()>,
    events: Vec<SessionEvent>,
}

impl Probe {
    fn start(config: SessionConfig) -> Self {
        let wakes = Arc::new(AtomicUsize::new(0));
        let (signal, woken) = mpsc::channel();
        let counted = Arc::clone(&wakes);
        let notify: Notify = Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = signal.send(());
        });
        let session = Session::spawn(config, notify).unwrap();
        let view = session.open_view().unwrap();
        Self {
            session,
            view,
            wakes,
            woken,
            events: Vec::new(),
        }
    }

    fn wakes(&self) -> usize {
        self.wakes.load(Ordering::SeqCst)
    }

    // Waits for one wake, or the deadline, then drains as the owner's thread would.
    fn pump(&mut self, deadline: Instant) {
        let _ = self
            .woken
            .recv_timeout(deadline.saturating_duration_since(Instant::now()));
        self.events.extend(self.session.drain_events());
    }

    fn screen(&mut self) -> String {
        visible_text(self.view.fetch().unwrap())
    }

    fn shows(&mut self, needle: &str) -> bool {
        let deadline = Instant::now() + WAIT;
        loop {
            if self.screen().contains(needle) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            self.pump(deadline);
        }
    }

    // A line is read once the cursor leaves it, which can be a frame after its text shows on a loaded machine.
    #[cfg(unix)]
    fn announces(&mut self, expected: &str) -> String {
        let deadline = Instant::now() + WAIT;
        let mut said = Vec::new();
        loop {
            self.screen();
            said.extend(self.view.announcement());
            let joined = said.join("\n");
            if joined == expected || Instant::now() >= deadline {
                return joined;
            }
            self.pump(deadline);
        }
    }

    #[cfg(unix)]
    fn receives(&mut self, event: &SessionEvent) -> bool {
        let deadline = Instant::now() + WAIT;
        while !self.events.contains(event) && Instant::now() < deadline {
            self.pump(deadline);
        }
        self.events.contains(event)
    }

    fn exited(&mut self) -> Option<SessionEvent> {
        self.exited_within(WAIT)
    }

    fn exited_within(&mut self, timeout: Duration) -> Option<SessionEvent> {
        let deadline = Instant::now() + timeout;
        while self.last_exit().is_none() && Instant::now() < deadline {
            self.pump(deadline);
        }
        self.last_exit()
    }

    fn last_exit(&self) -> Option<SessionEvent> {
        self.events
            .last()
            .filter(|event| matches!(event, SessionEvent::Exited { .. }))
            .cloned()
    }

    fn exits(&self) -> usize {
        self.events
            .iter()
            .filter(|event| matches!(event, SessionEvent::Exited { .. }))
            .count()
    }

    // Whatever the session queues after Exited would land here; the queue is finished, so nothing may.
    fn assert_nothing_after_exit(&mut self) {
        let wakes = self.wakes();
        self.session.scroll(crate::vt::ScrollTarget::Bottom).unwrap();
        self.session.clear_selection();
        assert_eq!(self.session.drain_events(), []);
        assert_eq!(self.wakes(), wakes);
        assert_eq!(self.exits(), 1, "{:?}", self.events);
    }
}

// A loaded machine can stall this thread during one close; a close that waits for its program is slow every time.
fn closes_at_once(open: impl Fn() -> Session, close: impl Fn(Session)) -> bool {
    (0..5).any(|_| {
        let session = open();
        let started = Instant::now();
        close(session);
        started.elapsed() < Duration::from_millis(50)
    })
}

fn noop() -> Notify {
    Arc::new(|| {})
}

#[test]
fn errors_carry_stable_codes() {
    let pty = tablepro_process::pty::PtyError::Io {
        io_kind: std::io::ErrorKind::Other,
        os_code: None,
    };
    assert_eq!(SessionError::SpawnFailed(pty.clone()).code(), "terminal.spawn_failed");
    assert_eq!(SessionError::SpawnFailed(pty).cause_code(), Some("pty.io_failed"));
    assert_eq!(SessionError::Closed.code(), "terminal.closed");
    assert_eq!(
        SessionError::PasteTooLarge { len: 9, limit: 8 }.code(),
        "terminal.paste_too_large"
    );
    assert_eq!(
        SessionError::from(crate::vt::PasteRefusal::Unsafe).code(),
        "terminal.paste_unsafe"
    );
    assert_eq!(
        SessionError::from(crate::vt::VtError::ViewInUse).code(),
        "terminal.view_in_use"
    );
    assert_eq!(
        SessionError::InputFull {
            len: 1,
            queued: 2,
            limit: 2
        }
        .code(),
        "terminal.input_full"
    );
}

#[test]
fn the_handles_cross_threads() {
    fn shared<T: Send + Sync>() {}
    fn sendable<T: Send>() {}

    shared::<Session>();
    sendable::<SessionView>();
}

#[test]
fn a_zero_size_is_refused_before_anything_starts() {
    let config = SessionConfig::new(SessionCommand::LoginShell, TermSize { cols: 0, ..SIZE });

    let refused = Session::spawn(config, noop()).err();

    assert_eq!(refused.map(|error| error.code()), Some("terminal.invalid_size"));
}

#[test]
fn the_terminal_names_itself_and_falls_back_to_a_utf8_locale() {
    let env = |given: &[(&str, &str)], removed: &[&str], inherited: &'static [(&str, &str)]| {
        let given = given.iter().map(|(name, value)| (name.into(), value.into())).collect();
        let removed: Vec<std::ffi::OsString> = removed.iter().map(Into::into).collect();
        launch::environment(given, &removed, "1.2.3", |name| {
            inherited
                .iter()
                .find(|(key, _)| name == *key)
                .map(|(_, value)| value.into())
        })
    };
    let value = |variables: &[(std::ffi::OsString, std::ffi::OsString)], name: &str| {
        variables
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.to_string_lossy().into_owned())
    };

    let bare = env(&[], &[], &[]);
    assert_eq!(value(&bare, "TERM").as_deref(), Some("xterm-256color"));
    assert_eq!(value(&bare, "COLORTERM").as_deref(), Some("truecolor"));
    assert_eq!(value(&bare, "TERM_PROGRAM").as_deref(), Some("TablePro"));
    assert_eq!(value(&bare, "TERM_PROGRAM_VERSION").as_deref(), Some("1.2.3"));
    assert_eq!(
        value(&env(&[("TERM", "dumb")], &[], &[]), "TERM").as_deref(),
        Some("dumb")
    );

    let fallback = cfg!(unix).then_some("en_US.UTF-8");
    assert_eq!(value(&bare, "LANG").as_deref(), fallback);
    assert_eq!(value(&env(&[], &[], &[("LC_CTYPE", "UTF-8")]), "LANG"), None);
    assert_eq!(value(&env(&[("LC_ALL", "C.UTF-8")], &[], &[]), "LANG"), None);
    assert_eq!(
        value(&env(&[], &["LANG"], &[("LANG", "de_DE.UTF-8")]), "LANG").as_deref(),
        fallback
    );
    assert_eq!(value(&env(&[], &[], &[("LANG", "")]), "LANG").as_deref(), fallback);
}
