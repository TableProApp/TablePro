// K7-2's flows against the fake server: device approval with the SAS session and its trust merge, rotation with the
// removal review, recovery with R, and reset. Each refusal is checked by its code.

#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod approval;
mod harness;
mod key_change;
mod owed_steps;
mod recovery_cut_off;
mod removal;
mod reset;
mod reset_kinds;
mod rotation;
mod team_join;
