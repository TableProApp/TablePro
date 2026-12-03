use tablepro_account::SyncProvider;
use tablepro_sync::api::control::{SyncPhase, SyncStatus, Unsynced};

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
        unsynced: Unsynced::NONE,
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

// E2E F14: the status said Up to Date while values waited. Only a team's values wait (0114, Approvals): they count on a
// device whose personal data is on iCloud or nowhere, and show in place of a resting phase.
#[test]
fn values_waiting_in_a_team_show_as_needing_approval_in_place_of_a_resting_phase() {
    let off = with_teams(status(SyncProvider::Off, SyncPhase::Off, 0), Some(&teams(1, 2, 3)));
    let icloud = with_teams(status(SyncProvider::ICloud, SyncPhase::Idle, 0), Some(&teams(2, 0, 0)));
    let nothing = with_teams(status(SyncProvider::Off, SyncPhase::Off, 0), Some(&teams(0, 0, 0)));
    let syncing = with_teams(status(SyncProvider::TableProSync, SyncPhase::Syncing, 4), None);

    assert_eq!(
        (off.phase, off.waiting_approvals, off.conflicts, off.held),
        (SyncPhase::NeedsApproval, 1, 2, 3)
    );
    assert_eq!((icloud.phase, icloud.waiting_approvals), (SyncPhase::NeedsApproval, 2));
    assert_eq!(nothing.phase, SyncPhase::Off);
    assert_eq!(syncing.phase, SyncPhase::Syncing);
}

// Team Library words its own refusals and collisions.
#[test]
fn what_stays_unsynced_is_the_personal_provider_s() {
    let unsynced = Unsynced {
        changed_on_server: 2,
        too_large: 1,
        ..Unsynced::NONE
    };
    let personal = HostStatus::from(SyncStatus {
        provider: None,
        phase: SyncPhase::Idle,
        problem: None,
        unsynced,
        ..SyncStatus::UNAVAILABLE
    });
    let team = SyncStatus {
        unsynced: Unsynced {
            refused: 3,
            ..Unsynced::NONE
        },
        ..SyncStatus::UNAVAILABLE
    };

    let shown = with_teams(personal, Some(&team));

    assert_eq!(shown.unsynced, unsynced);
    assert_eq!(shown.phase, SyncPhase::Idle);
}
