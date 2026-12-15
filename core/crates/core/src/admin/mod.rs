//! The server's own sessions, read where the engine lists them and ended
//! one at a time.
//!
//! The statement and its columns belong to the engine's dialect, and a
//! row is read by the column names the statement aliases, so no engine's
//! row type reaches an app. An engine with no process list answers
//! `None`, and the app then offers nothing rather than an error to word.

mod processes;

pub use processes::{
    ActivityDialect, PROCESS_CLIENT, PROCESS_COMMAND, PROCESS_DATABASE, PROCESS_ID, PROCESS_QUERY, PROCESS_SECONDS,
    PROCESS_STATE, PROCESS_USER, ProcessAction, ProcessColumns, ProcessError, ServerProcess, process_at,
};
