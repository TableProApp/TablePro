// The engine and the key flows together, as the apps run them: one `KeyService` is the engine's key flows, its proofs
// included, and its hooks are the engine's, against the fake `/v2/sync` server.

#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]
#![expect(
    clippy::disallowed_types,
    reason = "the key flows take and give JSON as serde values, which compare as values whatever the member order"
)]

#[path = "../account_keys/harness.rs"]
#[expect(dead_code, reason = "the shared harness carries helpers only the account tests use")]
mod harness;

#[path = "../engine/harness.rs"]
#[expect(
    dead_code,
    reason = "the engine tests' harness, of which these tests use the in-memory stores"
)]
mod stores;

mod approval;
mod crash;
mod device;
mod envelope_life;
mod key_state;
mod newer_suite;
mod offline_start;
mod password_review;
mod personal_secrets;
mod push_back;
mod recovers_after_restore;
mod replay;
mod restored_approval;
mod settles;
mod team_encryption;
mod team_keys;
mod team_library_sealed;
mod team_recovers;
mod team_rejoin;
mod team_returns;
mod team_scopes;
mod team_secrets;
mod vault_edits;
mod vault_history;
mod vault_keys;
mod vaults;
