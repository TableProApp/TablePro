//! What the pool waited on before a call got its connection. A server
//! that stops answering for a few seconds and a slow statement look the
//! same from outside the call; these events tell them apart.

use std::time::Duration;

use tokio::time::Instant;

/// The target of the pool's events. `ping_ms` is how long a pooled
/// connection waited for the answer to its ping, reported from `SLOW`
/// on, and `login_ms` how long a new connection took to log in.
pub const POOL_STALL_TARGET: &str = "tablepro_driver_mysql::pool_stall";

// A ping crosses to the server and back and nothing else, so an answer this late is the server or the way to it.
const SLOW: Duration = Duration::from_millis(500);

/// The ping of a connection the pool is about to hand out, or `None` when
/// no answer came within `bound`. The pool drops this at a bound of its
/// own, so the wait is reported on drop rather than on return.
pub(crate) async fn ping_within<E>(
    bound: Duration,
    ping: impl Future<Output = Result<(), E>>,
) -> Option<Result<(), E>> {
    let mut wait = PingWait {
        started: Instant::now(),
        answered: false,
    };
    let answer = tokio::time::timeout(bound, ping).await.ok();
    wait.answered = answer.is_some();
    answer
}

struct PingWait {
    started: Instant,
    answered: bool,
}

impl Drop for PingWait {
    fn drop(&mut self) {
        let waited = self.started.elapsed();
        if waited >= SLOW {
            tracing::info!(
                target: POOL_STALL_TARGET,
                ping_ms = milliseconds(waited),
                answered = self.answered,
                "the server was slow to answer a pooled connection's ping"
            );
        }
    }
}

pub(crate) fn report_login(started: Instant) {
    tracing::debug!(
        target: POOL_STALL_TARGET,
        login_ms = milliseconds(started.elapsed()),
        "the pool opened a connection"
    );
}

fn milliseconds(waited: Duration) -> u64 {
    u64::try_from(waited.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::future::pending;
    use std::sync::{Arc, Mutex};

    use tracing::Subscriber;
    use tracing::field::{Field, Visit};
    use tracing::instrument::WithSubscriber;
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::{Context, SubscriberExt};

    use super::*;

    const BOUND: Duration = Duration::from_secs(5);

    #[derive(Clone, Default)]
    struct Reported(Arc<Mutex<Vec<(String, u64)>>>);

    impl<S: Subscriber> Layer<S> for Reported {
        fn on_event(&self, event: &tracing::Event<'_>, _context: Context<'_, S>) {
            if event.metadata().target() == POOL_STALL_TARGET {
                event.record(&mut self.clone());
            }
        }
    }

    impl Visit for Reported {
        fn record_u64(&mut self, field: &Field, value: u64) {
            self.0.lock().unwrap().push((field.name().to_owned(), value));
        }

        fn record_debug(&mut self, _field: &Field, _value: &dyn std::fmt::Debug) {}
    }

    async fn reported(waiting: impl Future<Output = ()>) -> Vec<(String, u64)> {
        let reported = Reported::default();
        waiting
            .with_subscriber(tracing_subscriber::registry().with(reported.clone()))
            .await;
        let events = reported.0.lock().unwrap();
        events.clone()
    }

    #[tokio::test(start_paused = true)]
    async fn a_ping_with_no_answer_is_reported_at_either_bound() {
        let own = reported(async {
            assert_eq!(ping_within::<()>(BOUND, pending()).await, None);
        })
        .await;
        let the_pools = reported(async {
            let sooner = BOUND - Duration::from_secs(1);
            assert!(
                tokio::time::timeout(sooner, ping_within::<()>(BOUND, pending()))
                    .await
                    .is_err()
            );
        })
        .await;

        assert_eq!(own, [("ping_ms".to_owned(), 5_000)]);
        assert_eq!(the_pools, [("ping_ms".to_owned(), 4_000)]);
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_late_answer_is_reported() {
        let answer_after = |wait: u64| async move {
            let ping = async {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                Ok::<_, ()>(())
            };
            assert_eq!(ping_within(BOUND, ping).await, Some(Ok(())));
        };

        assert_eq!(reported(answer_after(20)).await, []);
        assert_eq!(reported(answer_after(900)).await, [("ping_ms".to_owned(), 900)]);
    }

    #[tokio::test(start_paused = true)]
    async fn every_login_is_reported() {
        let events = reported(async {
            let started = Instant::now();
            tokio::time::sleep(Duration::from_millis(120)).await;
            report_login(started);
        })
        .await;

        assert_eq!(events, [("login_ms".to_owned(), 120)]);
    }
}
