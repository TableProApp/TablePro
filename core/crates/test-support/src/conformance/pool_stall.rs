use std::sync::{Mutex, Once};
use std::time::Duration;

use tracing::Subscriber;
use tracing::field::{Field, Visit};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};

use crate::lock;

// Drivers read on tasks they spawn, which take no subscriber along, so one listener serves the process.
static HEARD: Mutex<Vec<(&'static str, Waited)>> = Mutex::new(Vec::new());
static LISTENING: Once = Once::new();

/// What a driver's pool says a call waited on before it had a connection:
/// the ping of a pooled one, and the login of the one that replaced it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Waited {
    ping: Duration,
    login: Duration,
}

/// Times calls, and takes one stall of the server out of the first call
/// that ran past its limit because of it.
///
/// A container on a busy runner sometimes answers nothing for seconds.
/// The driver's pool pings a connection before each use, so its own
/// events say so: only a ping that went unanswered or came late counts,
/// never a login or a statement alone. Two such calls are no accident,
/// so the second keeps its whole time.
///
/// What the pool says is told apart by its target alone, so nothing else
/// in the process may use that pool meanwhile. The large-table case has a
/// process to itself anyway.
#[derive(Debug, Default)]
pub(crate) struct StallWatch {
    target: Option<&'static str>,
    excused: Option<Excused>,
}

/// A call that ran past its limit, and how much of its time the pool
/// spent on a server that did not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Excused {
    pub(crate) took: Duration,
    pub(crate) stalled: Duration,
}

impl StallWatch {
    /// `target` is where the driver's pool reports; `None` for one that
    /// reports nothing, whose calls all keep their whole time.
    pub(crate) fn new(target: Option<&'static str>) -> Self {
        if target.is_some() {
            // Refused where a test has a subscriber of its own; nothing is heard then, and every call keeps its time.
            LISTENING.call_once(|| {
                let _ = tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Listener));
            });
        }
        Self { target, excused: None }
    }

    /// Run `call`, and what it took, without the one stall it may leave
    /// out.
    pub(crate) async fn time<T>(&mut self, limit: Duration, call: impl Future<Output = T>) -> (T, Duration) {
        self.take_heard();
        let started = tokio::time::Instant::now();
        let answer = call.await;
        let took = started.elapsed();
        let waited = self.take_heard();
        (answer, self.judge(limit, took, waited))
    }

    // What this pool said since the last time, forgotten once read.
    fn take_heard(&self) -> Waited {
        let mut heard = lock(&HEARD);
        let mut waited = Waited::default();
        heard.retain(|(target, one)| {
            let ours = self.target == Some(*target);
            if ours {
                waited.ping += one.ping;
                waited.login += one.login;
            }
            !ours
        });
        waited
    }

    pub(crate) fn excused(&self) -> Option<Excused> {
        self.excused
    }

    fn judge(&mut self, limit: Duration, took: Duration, waited: Waited) -> Duration {
        if took <= limit || waited.ping.is_zero() || self.excused.is_some() {
            return took;
        }
        let stalled = waited.ping + waited.login;
        self.excused = Some(Excused { took, stalled });
        took.saturating_sub(stalled)
    }
}

struct Listener;

impl<S: Subscriber> Layer<S> for Listener {
    fn on_event(&self, event: &tracing::Event<'_>, _context: Context<'_, S>) {
        let mut waited = Waited::default();
        event.record(&mut Reading(&mut waited));
        if waited != Waited::default() {
            lock(&HEARD).push((event.metadata().target(), waited));
        }
    }
}

struct Reading<'a>(&'a mut Waited);

impl Visit for Reading<'_> {
    fn record_u64(&mut self, field: &Field, value: u64) {
        let value = Duration::from_millis(value);
        match field.name() {
            "ping_ms" => self.0.ping += value,
            "login_ms" => self.0.login += value,
            _ => {}
        }
    }

    fn record_debug(&mut self, _field: &Field, _value: &dyn std::fmt::Debug) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(2);

    // A page whose connection waited `ping` and then `login`, and whose statement ran for `query`, on a task of its
    // own as a driver reads. Each test names a target of its own, since they can share a process.
    macro_rules! page {
        ($target:literal, $ping:expr, $login:expr, $query:expr) => {
            async {
                let read = tokio::spawn(async {
                    let (ping, login, query): (u64, u64, u64) = ($ping, $login, $query);
                    tokio::time::sleep(Duration::from_millis(ping + login + query)).await;
                    if ping > 0 {
                        tracing::info!(target: $target, ping_ms = ping, answered = false, "late");
                    }
                    if login > 0 {
                        tracing::debug!(target: $target, login_ms = login, "opened");
                    }
                });
                read.await.unwrap();
            }
        };
    }

    async fn timed(watch: &mut StallWatch, page: impl Future<Output = ()>) -> u128 {
        watch.time(LIMIT, page).await.1.as_millis()
    }

    #[tokio::test(start_paused = true)]
    async fn one_stall_the_pool_reported_is_left_out_of_its_page() {
        let mut watch = StallWatch::new(Some("test::one"));

        assert_eq!(timed(&mut watch, page!("test::one", 0, 0, 7)).await, 7);
        assert_eq!(timed(&mut watch, page!("test::one", 5_000, 2_300, 50)).await, 50);

        let excused = watch.excused().unwrap();
        assert_eq!(excused.took, Duration::from_millis(7_350));
        assert_eq!(excused.stalled, Duration::from_millis(7_300));
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_stall_keeps_its_whole_time() {
        let mut watch = StallWatch::new(Some("test::second"));

        assert_eq!(timed(&mut watch, page!("test::second", 5_000, 100, 50)).await, 50);
        assert_eq!(timed(&mut watch, page!("test::second", 5_000, 100, 50)).await, 5_150);
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_statement_or_a_slow_login_alone_is_not_a_stall() {
        let mut watch = StallWatch::new(Some("test::alone"));

        assert_eq!(timed(&mut watch, page!("test::alone", 0, 0, 7_350)).await, 7_350);
        assert_eq!(timed(&mut watch, page!("test::alone", 0, 3_000, 50)).await, 3_050);
        assert_eq!(watch.excused(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_statement_slow_on_its_own_still_shows_after_a_stall() {
        let mut watch = StallWatch::new(Some("test::own"));

        assert_eq!(timed(&mut watch, page!("test::own", 5_000, 100, 2_500)).await, 2_500);
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_inside_the_limit_does_not_use_up_the_one_stall() {
        let mut watch = StallWatch::new(Some("test::inside"));

        assert_eq!(timed(&mut watch, page!("test::inside", 600, 0, 50)).await, 650);
        assert_eq!(timed(&mut watch, page!("test::inside", 5_000, 100, 50)).await, 50);
    }

    #[tokio::test(start_paused = true)]
    async fn a_driver_that_reports_nothing_has_no_stalls() {
        let mut watch = StallWatch::new(None);

        assert_eq!(timed(&mut watch, page!("test::none", 5_000, 100, 50)).await, 5_150);
    }
}
