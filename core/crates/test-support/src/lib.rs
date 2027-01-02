//! Test doubles for the driver contract, shared by every crate's tests.
//!
//! The fakes keep the contract's own rules (deadlines, cancels, a lost
//! link, one run at a time) so code under test sees what a real driver
//! would do, and `conformance` holds the suites every driver runs.

#![allow(
    clippy::disallowed_methods,
    reason = "test support runs host tools such as install; shipped code goes through tablepro_process"
)]

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

mod call_counters;
mod cell_expressions;
mod close_behaviour;
#[cfg(test)]
mod close_race;
pub mod conformance;
mod connection_script;
mod csv_import;
mod executable;
mod fake_connection;
mod fake_copy_in;
mod fake_dialect;
mod fake_driver;
mod fake_editor_session;
mod fake_prompter;
mod fake_reply;
mod fake_run;
mod fake_secret_vault;
mod far_shell;
mod fault;
mod heap_peak;
pub mod history_cases;
mod replies;
mod round_trip_counter;
mod snippet_text;
#[cfg(test)]
mod sql_import_copy_in;
mod stream_end;

pub use call_counters::CallCounters;
pub use cell_expressions::{DEFAULTED_COLUMN, check_cell_expressions};
pub use close_behaviour::CloseBehaviour;
pub use connection_script::ConnectionScript;
pub use csv_import::{CsvImportFailure, import_csv};
pub use executable::write_executable;
pub use fake_connection::FakeConnection;
pub use fake_copy_in::FakeCopyIn;
pub use fake_dialect::{FakeDialect, FakeGrammarDialect};
pub use fake_driver::FakeDriver;
pub use fake_editor_session::FakeEditorSession;
pub use fake_prompter::FakePrompter;
pub use fake_reply::FakeReply;
pub use fake_run::{FakeRun, RunWait};
pub use fake_secret_vault::{Call, FakeSecretVault};
pub use far_shell::FarShell;
pub use fault::FaultTransport;
pub use heap_peak::{HeapCounter, heap_peak_of};
pub use replies::Replies;
pub use round_trip_counter::{RoundTripCounter, StreamTally};
pub use snippet_text::expand_snippet;
pub use stream_end::StreamEnd;

// Absolute on every platform, as a file endpoint needs; nothing is created there.
pub fn fake_db_path() -> PathBuf {
    std::env::temp_dir().join("fake.db")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
