//! The SQLite driver against real database files. No server is needed,
//! so these run in the fast CI job.
//!
//! Every module is test-only code: `cfg(test)` is what lets the shared
//! helpers fail a case with `unwrap`, as the case bodies do.

#[cfg(test)]
mod backup;
#[cfg(test)]
mod catalog;
#[cfg(test)]
mod conformance_engine;
#[cfg(test)]
mod crafted_schema;
#[cfg(test)]
mod ddl;
#[cfg(test)]
mod decode;
#[cfg(test)]
mod dialect;
#[cfg(test)]
mod dump;
#[cfg(all(test, any(not(target_vendor = "apple"), feature = "sqlcipher")))]
mod encryption;
#[cfg(test)]
mod file_locked;
#[cfg(all(test, any(not(target_vendor = "apple"), feature = "sqlcipher")))]
mod linked_sql;
#[cfg(test)]
mod lock_wait;
#[cfg(test)]
mod metadata;
#[cfg(test)]
mod open_semantics;
#[cfg(test)]
mod rebuild_script;
#[cfg(test)]
mod restore;
#[cfg(test)]
mod round_trip;
#[cfg(test)]
mod schema_sync;
#[cfg(test)]
mod sessions;
#[cfg(test)]
mod sqlite_engine;
#[cfg(test)]
mod stream_bound;
#[cfg(test)]
mod stream_close;
#[cfg(test)]
mod support;
mod value_corpus;
#[cfg(test)]
mod write_batch_foreign_keys;
