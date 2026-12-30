#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod activity;
mod catalog;
mod cells;
mod column_defaults;
mod conformance_engine;
mod date_text;
mod debugger;
mod debugger_ends;
mod debugger_routines;
mod dump;
mod encryption;
mod login;
mod metadata;
mod namesakes;
mod plsql_terminators;
mod principals;
mod query_plan;
mod round_trip;
mod session_state;
mod sessions;
mod support;
mod table_scripts;
mod tls;
mod value_corpus;
mod values;
mod write_batch;
