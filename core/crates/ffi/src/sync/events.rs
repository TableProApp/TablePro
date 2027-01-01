// The engine signals from inside its passes and flows, some under its own locks. The app's listener hears them from a
// task of its own, so no foreign call runs under a lock (core ADR 0002), and a burst of signals reaches it as one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tablepro_session::runtime::Tasks;
use tablepro_sync::engine::EngineEvents;
use tokio::sync::Notify;
use tokio_util::task::AbortOnDropHandle;

use super::service::SyncListener;
use crate::plan_cleanup::PlanCleanup;

#[derive(Debug, Default)]
pub(crate) struct Signals {
    status: AtomicBool,
    keys: AtomicBool,
    approvals: AtomicBool,
    raised: Notify,
}

impl EngineEvents for Signals {
    fn status_changed(&self) {
        self.status.store(true, Ordering::SeqCst);
        self.raised.notify_one();
    }

    fn keys_changed(&self) {
        self.keys.store(true, Ordering::SeqCst);
        self.raised.notify_one();
    }

    fn approvals_changed(&self) {
        self.approvals.store(true, Ordering::SeqCst);
        self.raised.notify_one();
    }
}

// Ends when the handle drops, with the service. A status change may be a team's connection going, so the saved plans
// hear of each.
pub(crate) fn forward(
    signals: Arc<Signals>,
    listener: Arc<dyn SyncListener>,
    plans: Option<PlanCleanup>,
    tasks: &Tasks,
) -> AbortOnDropHandle<()> {
    tasks.spawn_owned(async move {
        loop {
            signals.raised.notified().await;
            if signals.status.swap(false, Ordering::SeqCst) {
                if let Some(plans) = &plans {
                    plans.ask();
                }
                listener.status_changed();
            }
            if signals.keys.swap(false, Ordering::SeqCst) {
                listener.keys_changed();
            }
            if signals.approvals.swap(false, Ordering::SeqCst) {
                listener.approvals_changed();
            }
        }
    })
}
