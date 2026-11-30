use tablepro_account::SyncProvider;
use tablepro_sync::api::control::{SyncPhase, SyncStatus};

use super::{HostStatus, with_teams};

fn status(provider: SyncProvider, phase: SyncPhase, waiting: u32) -> HostStatus {
    HostStatus {
        provider: Some(provider),
        phase,
        last_pass_ms: None,
        last_synced_ms: None,
        problem: None,
        waiting_approvals: waiting,
        conflicts: 0,
        held: 0,
        queued_changes: 0,
    }
}

fn teams(waiting: u32, conflicts: u32, held: u32) -> SyncStatus {
    SyncStatus {
        waiting_approvals: waiting,
        conflicts,
        held,
        ..SyncStatus::UNAVAILABLE
    }
}

// E2E F14: the status said Up to Date while values waited. What waits in a team counts on a device whose personal data
// is on iCloud or nowhere, and any value waiting shows in place of a resting phase.
#[test]
fn values_waiting_anywhere_show_as_needing_approval_in_place_of_a_resting_phase() {
    let off = with_teams(status(SyncProvider::Off, SyncPhase::Off, 0), Some(&teams(1, 2, 3)));
    let icloud = with_teams(status(SyncProvider::ICloud, SyncPhase::Idle, 1), Some(&teams(2, 0, 0)));
    let nothing = with_teams(status(SyncProvider::Off, SyncPhase::Off, 0), Some(&teams(0, 0, 0)));
    let syncing = with_teams(status(SyncProvider::TableProSync, SyncPhase::Syncing, 4), None);

    assert_eq!(
        (off.phase, off.waiting_approvals, off.conflicts, off.held),
        (SyncPhase::NeedsApproval, 1, 2, 3)
    );
    assert_eq!((icloud.phase, icloud.waiting_approvals), (SyncPhase::NeedsApproval, 3));
    assert_eq!(nothing.phase, SyncPhase::Off);
    assert_eq!(syncing.phase, SyncPhase::Syncing);
}
