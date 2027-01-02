// What the change signal reads of the passes (0159): whether the server offers a stream, and when every scope was read.

use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tokio::time::Instant;

use super::{ServiceMode, ServiceSync};
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::events::EVENTS;
use crate::api::ids::ScopeName;
use crate::api::scopes::{ScopeInfo, ScopesBody};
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
        self.signal.live_in(&live_vaults(&body.scopes));
        self.signal.offer(
            syncs && body.lists(EVENTS),
            personal && self.categories().syncs(Kind::HistoryEntry),
        );
    }
}

// A lapsed plan keeps `live_editing` and refuses the calls.
fn live_vaults(scopes: &[ScopeInfo]) -> Vec<TeamId> {
    let live = scopes.iter().filter(|info| info.live_editing && info.writable);
    live.filter_map(|info| match info.scope {
        ScopeName::Team(vault) => Some(vault),
        _ => None,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::api::scopes::ScopePolicies;

    #[test]
    fn a_vault_takes_live_editing_only_while_it_takes_writes() {
        let vault = |n, live_editing, writable| ScopeInfo {
            scope: ScopeName::Team(TeamId(Uuid::from_u128(n))),
            role: None,
            horizon: 0,
            epochs: Vec::new(),
            writable,
            policies: ScopePolicies::default(),
            quota: None,
            rotation_due: false,
            members: Vec::new(),
            stopped: Vec::new(),
            approved: None,
            library: None,
            live_editing,
            team: None,
            name: None,
        };
        let scopes = [vault(1, true, true), vault(2, true, false), vault(3, false, true)];

        assert_eq!(live_vaults(&scopes), [TeamId(Uuid::from_u128(1))]);
    }
}
