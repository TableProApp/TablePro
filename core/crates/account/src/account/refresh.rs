use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use tokio::sync::watch;
use tokio::time::Instant;

use super::{Account, REFRESH_INTERVAL, RETRY_INTERVAL};
use crate::account_error::AccountError;
use crate::account_status::AccountStatus;

// How soon after a wake a refresh that came due during the sleep runs.
pub(super) const WALL_CLOCK_CHECK: Duration = Duration::from_secs(5 * 60);

impl Account {
    pub(super) async fn keep_refreshing(&self) {
        let mut due = self.inner.due.subscribe();
        loop {
            let refreshed = self.refresh_entitlement().await;
            if let Err(error) = &refreshed
                && next_refresh(&refreshed) == RETRY_INTERVAL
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
        let now = Instant::now();
        let due = now
            .checked_add(next_refresh(refreshed))
            .unwrap_or(now + REFRESH_INTERVAL);
        self.inner.due.send_replace(due);
    }
}

// clients.md, Shared rules: a day after a refresh that worked, an hour after one that failed or hit the device limit,
// and never before a 429's Retry-After.
fn next_refresh(refreshed: &Result<(), AccountError>) -> Duration {
    match refreshed {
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
    use super::*;
    use crate::entitlement::EntitlementError;

    #[test]
    fn a_day_follows_a_refresh_that_worked_or_signed_out_and_an_hour_any_other() {
        let daily = [Ok(()), Err(AccountError::SignedOut), Err(AccountError::DeviceRevoked)];
        let hourly = [
            AccountError::Unreachable("connection refused".to_owned()),
            AccountError::Refused {
                status: 503,
                code: "unavailable".to_owned(),
                detail: String::new(),
            },
            AccountError::DeviceLimitReached { devices: Vec::new() },
            AccountError::Entitlement(EntitlementError::Signature),
        ];

        for refreshed in &daily {
            assert_eq!(next_refresh(refreshed), REFRESH_INTERVAL, "{refreshed:?}");
        }
        for error in hourly {
            assert_eq!(next_refresh(&Err(error)), RETRY_INTERVAL);
        }
    }

    #[test]
    fn a_retry_after_longer_than_the_hour_moves_the_next_refresh_past_it() {
        let limited = |seconds: Option<u64>| {
            next_refresh(&Err(AccountError::RateLimited {
                retry_after: seconds.map(Duration::from_secs),
            }))
        };

        assert_eq!(limited(Some(2 * 60 * 60)), Duration::from_secs(2 * 60 * 60));
        assert_eq!(limited(Some(30)), RETRY_INTERVAL);
        assert_eq!(limited(None), RETRY_INTERVAL);
    }
}
