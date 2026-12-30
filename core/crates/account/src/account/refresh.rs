use std::sync::atomic::Ordering;
use std::time::Duration;

use aws_lc_rs::rand::{SecureRandom as _, SystemRandom};
use chrono::{DateTime, TimeDelta, Utc};
use tokio::sync::watch;
use tokio::time::Instant;

use super::{Account, REFRESH_INTERVAL, RETRY_INTERVAL};
use crate::account_error::AccountError;
use crate::account_status::AccountStatus;

// How soon after a wake a refresh that came due during the sleep runs.
pub(super) const WALL_CLOCK_CHECK: Duration = Duration::from_secs(5 * 60);

const FIRST_RETRY: Duration = Duration::from_secs(5);

impl Account {
    pub(super) async fn keep_refreshing(&self) {
        let mut due = self.inner.due.subscribe();
        loop {
            let refreshed = self.refresh_entitlement().await;
            if let Err(error) = &refreshed
                && !matches!(error, AccountError::SignedOut | AccountError::DeviceRevoked)
            {
                tracing::warn!(code = error.code(), %error, "the entitlement refresh failed");
            }
            wait_until_due(&mut due, Utc::now).await;
        }
    }

    // A sign-in with a current entitlement reads the catalog, so a gate can name the plan. Signed out, the app makes no
    // call. A read that failed is tried again at the status's next change.
    pub(super) async fn read_plans_once_signed_in(&self) {
        let mut status = self.status();
        loop {
            let current = matches!(
                &*status.borrow_and_update(),
                AccountStatus::SignedIn(held) if held.problem.is_none() && held.entitlement.is_some()
            );
            if current {
                match self.read_plans().await {
                    Ok(()) if self.inner.plans.borrow().is_some() => return,
                    Ok(()) => {}
                    Err(error) => tracing::debug!(code = error.code(), %error, "the plan catalog was not read"),
                }
            }
            if status.changed().await.is_err() {
                return;
            }
        }
    }

    pub(super) fn reschedule(&self, refreshed: &Result<(), AccountError>) {
        let missed = match refreshed {
            Err(error) if unanswered(error) => self.inner.missed.fetch_add(1, Ordering::SeqCst),
            _ => {
                self.inner.missed.store(0, Ordering::SeqCst);
                0
            }
        };
        let wait = next_refresh(refreshed, missed);
        let now = Instant::now();
        let due = now.checked_add(wait + spread(wait)).unwrap_or(now + REFRESH_INTERVAL);
        self.inner.due.send_replace(due);
    }
}

// The network or the server failed, so the same call can work a moment later.
fn unanswered(error: &AccountError) -> bool {
    match error {
        AccountError::Unreachable(_) => true,
        AccountError::Refused { status, .. } => *status >= 500,
        _ => false,
    }
}

// Up to half a retry's wait more, so the apps an outage failed together don't come back together.
fn spread(wait: Duration) -> Duration {
    if wait >= RETRY_INTERVAL {
        return Duration::ZERO;
    }
    let mut drawn = [0; 1];
    match SystemRandom::new().fill(&mut drawn) {
        Ok(()) => wait * u32::from(drawn[0]) / 510,
        Err(_) => Duration::ZERO,
    }
}

// clients.md, Shared rules: a day after a refresh that worked, an hour after one that failed or hit the device limit,
// and never before a 429's Retry-After. One that got no answer is tried again sooner, three times later after each
// miss: the server takes the token of a lost answer once more for 30 seconds, and `ANSWER_TIMEOUT` is 10 of them.
fn next_refresh(refreshed: &Result<(), AccountError>, missed: u32) -> Duration {
    match refreshed {
        Err(error) if unanswered(error) => FIRST_RETRY
            .saturating_mul(3_u32.saturating_pow(missed))
            .min(RETRY_INTERVAL),
        Ok(()) | Err(AccountError::SignedOut | AccountError::DeviceRevoked) => REFRESH_INTERVAL,
        Err(AccountError::RateLimited {
            retry_after: Some(retry_after),
        }) => RETRY_INTERVAL.max(*retry_after),
        Err(_) => RETRY_INTERVAL,
    }
}

// The time can move while it waits, earlier or later. Instant stops while the machine sleeps and the wall clock does
// not, so the wait also looks at the wall clock now and then.
pub(super) async fn wait_until_due(due: &mut watch::Receiver<Instant>, wall_clock: impl Fn() -> DateTime<Utc>) {
    let deadline = |at: Instant| {
        TimeDelta::from_std(at.saturating_duration_since(Instant::now()))
            .ok()
            .and_then(|left| wall_clock().checked_add_signed(left))
            .unwrap_or(DateTime::<Utc>::MAX_UTC)
    };
    let mut at = *due.borrow_and_update();
    let mut wall = deadline(at);
    loop {
        if wall_clock() >= wall {
            return;
        }
        tokio::select! {
            () = tokio::time::sleep_until(at) => return,
            () = tokio::time::sleep(WALL_CLOCK_CHECK) => {}
            Ok(()) = due.changed() => {
                at = *due.borrow_and_update();
                wall = deadline(at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_cloud_api::ANSWER_TIMEOUT;

    use super::*;
    use crate::entitlement::EntitlementError;

    #[test]
    fn a_day_follows_a_refresh_that_worked_or_signed_out_and_an_hour_one_the_server_refused() {
        let daily = [Ok(()), Err(AccountError::SignedOut), Err(AccountError::DeviceRevoked)];
        let hourly = [
            AccountError::DeviceLimitReached { devices: Vec::new() },
            AccountError::Entitlement(EntitlementError::Signature),
        ];

        for refreshed in &daily {
            assert_eq!(next_refresh(refreshed, 0), REFRESH_INTERVAL, "{refreshed:?}");
        }
        for error in hourly {
            assert_eq!(next_refresh(&Err(error), 0), RETRY_INTERVAL);
        }
    }

    #[test]
    fn a_refresh_with_no_answer_is_tried_again_within_the_servers_grace_then_less_and_less() {
        let unreachable = Err(AccountError::Unreachable("connection refused".to_owned()));
        let unavailable = Err(AccountError::Refused {
            status: 503,
            code: "unavailable".to_owned(),
            detail: String::new(),
        });

        let waits: Vec<u64> = (0..8)
            .map(|missed| next_refresh(&unreachable, missed).as_secs())
            .collect();

        assert_eq!(waits, [5, 15, 45, 135, 405, 1215, 3600, 3600]);
        assert_eq!(next_refresh(&unavailable, 0), FIRST_RETRY);
        assert_eq!(next_refresh(&unreachable, u32::MAX), RETRY_INTERVAL);
        assert!(ANSWER_TIMEOUT + FIRST_RETRY * 3 / 2 < Duration::from_secs(30));
        assert!(spread(FIRST_RETRY) <= FIRST_RETRY / 2);
    }

    #[test]
    fn a_retry_after_longer_than_the_hour_moves_the_next_refresh_past_it() {
        let limited = |seconds: Option<u64>| {
            next_refresh(
                &Err(AccountError::RateLimited {
                    retry_after: seconds.map(Duration::from_secs),
                }),
                0,
            )
        };

        assert_eq!(limited(Some(2 * 60 * 60)), Duration::from_secs(2 * 60 * 60));
        assert_eq!(limited(Some(30)), RETRY_INTERVAL);
        assert_eq!(limited(None), RETRY_INTERVAL);
    }
}
