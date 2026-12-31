//! The Snowflake driver: the SQL REST API over HTTP, every request
//! dialled through the target's transport.
//!
//! Snowflake has no maintained Rust client that fits the supply-chain and
//! transport rules, so the wire is the v2 statements API spoken directly
//! over hyper: POST a statement, read `data` and the result-set metadata,
//! and fetch the rest of a large result one partition at a time. A long
//! statement answers 202 with a handle the driver polls, and a stop posts
//! to the handle's cancel endpoint. A save is a sequence of autocommit
//! statements, each landing on its own (`StatementByStatement`).

mod auth;
mod capabilities;
mod client;
mod connection;
mod dialect;
mod driver;
mod editor_run;
mod editor_session;
mod endpoint;
mod errors;
mod rest;
mod value;
mod write_batch;

pub use dialect::SnowflakeDialect;
pub use driver::SnowflakeDriver;
