// What the change signal reads of the passes (0159): whether the server offers a stream, and when every scope was read.

use tablepro_records::Kind;
use tokio::time::Instant;

use super::{ServiceMode, ServiceSync};
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::events::EVENTS;
use crate::api::ids::ScopeName;
use crate::api::scopes::ScopesBody;
use crate::api::transport::TransportError;
use crate::engine::ChangeSignal;

impl ServiceSync {
    pub fn signal(&self) -> &ChangeSignal {
        &self.signal
    }

    pub(super) fn told_the_signal<T>(&self, why: PassReason, began: Instant, outcome: &Result<T, SyncError>) {
        match outcome {
            Ok(_) if why != PassReason::ApprovalPoll => self.signal.read_every_scope(began),
            Err(SyncError::Transport(TransportError::SignedOut | TransportError::DeviceRemoved)) => {
                self.signal.offer(false, false);
            }
            _ => {}
        }
    }

    // With personal data resting and no team to sync, sync is off to the person, and no stream says otherwise.
    pub(super) fn offer_events(&self, body: &ScopesBody) {
        let personal = self.mode() == ServiceMode::Personal;
        let syncs = if personal {
            !self.policy_rests()
        } else {
            !self.team_library_off() && body.scopes.iter().any(|info| matches!(info.scope, ScopeName::Team(_)))
        };
        self.signal.offer(
            syncs && body.lists(EVENTS),
            personal && self.categories().syncs(Kind::HistoryEntry),
        );
    }
}
