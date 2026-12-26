//! The suites every driver runs against a real server.
//!
//! A driver's integration target implements an engine adapter and
//! invokes `connection_conformance_suite!`, `ddl_conformance_suite!`,
//! `value_corpus_suite!`, `round_trip_suite!` and `tls_conformance_suite!`
//! with flags for what the engine supports. A key-value engine runs
//! `keyspace_conformance_suite!` and the TLS suite instead of the SQL ones,
//! and a document engine `document_conformance_suite!` and the TLS suite. A
//! flag that is off emits no test. The flags with a capability behind them (`endpoint`,
//! `editor_transactions` and the TLS `client_identity`) are checked
//! against the driver's capability table, so those cases cannot be
//! skipped by declaring less. `pool`, `unsupported_types` and
//! `bounded_ddl` describe the server rather than the driver (MySQL and
//! MariaDB differ on `bounded_ddl` under one driver), so the adapter
//! states them and no capability can contradict them.

mod bounded_ddl_engine;
pub mod cases;
mod client_identity_engine;
mod conformance_engine;
mod conformance_failure;
mod connection_suite_flags;
mod connection_suite_macro;
mod corpus_column;
mod ddl_conformance_engine;
mod ddl_suite_macro;
mod document_engine;
mod document_suite_macro;
mod dump_engine;
mod dump_suite_macro;
mod editor_transaction_engine;
#[cfg(test)]
mod fake_engine;
mod keyspace_engine;
mod keyspace_suite_macro;
mod large_table_engine;
mod large_table_suite_macro;
mod network_conformance_engine;
mod pool_stall;
mod pooled_conformance_engine;
mod resident_peak;
mod round_trip_suite_macro;
mod run_case;
mod suite_endpoint;
mod support;
mod test_liveness;
mod tls_conformance_engine;
mod tls_suite_macro;
mod typed_conformance_engine;
mod unsupported_type_case;
mod value_corpus_engine;
mod value_corpus_suite_macro;

pub use bounded_ddl_engine::BoundedDdlEngine;
pub use client_identity_engine::ClientIdentityEngine;
pub use conformance_engine::ConformanceEngine;
pub use conformance_failure::ConformanceFailure;
pub use connection_suite_flags::ConnectionSuiteFlags;
pub use corpus_column::{CorpusColumn, CorpusValue, ValueCorpus};
pub use ddl_conformance_engine::ConformanceDdlEngine;
pub use document_engine::DocumentEngine;
pub use dump_engine::{DumpEngine, NativeDump};
pub use editor_transaction_engine::EditorTransactionEngine;
pub use keyspace_engine::KeyspaceEngine;
pub use large_table_engine::LargeTableEngine;
pub use network_conformance_engine::{NetworkConformanceEngine, ServerStopEngine, StatementListEngine};
pub use pooled_conformance_engine::PooledConformanceEngine;
pub use resident_peak::ResidentPeak;
pub use run_case::{CASE_LIMIT, run_case, run_case_within};
pub use suite_endpoint::SuiteEndpoint;
pub use test_liveness::test_liveness;
pub use tls_conformance_engine::TlsConformanceEngine;
pub use typed_conformance_engine::TypedConformanceEngine;
pub use unsupported_type_case::UnsupportedTypeCase;
pub use value_corpus_engine::ValueCorpusEngine;
