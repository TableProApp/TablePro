//! The Kafka driver: rskafka over streams the target's transport opens,
//! wrapped in TLS here so rustls stays on aws-lc-rs.
//!
//! Kafka has no SQL and no keys. A topic is an append-only log, so the
//! workspace lists topics the way a key-value engine lists keys, each of
//! kind `Stream`, and reads a topic a window of messages at a time by
//! offset. This first pass is read-only: it browses topics and messages
//! and never produces, deletes a topic or runs an editor command.
//!
//! rskafka connects to broker addresses itself, so each broker it dials
//! goes through a relay on the connection's transport (`relay`), the way
//! the MongoDB driver relays the mongodb crate.

#![expect(
    dead_code,
    reason = "first pass; error and metadata helpers are wired as writes and admin land"
)]

mod capabilities;
mod client;
mod connection;
mod dialect;
mod driver;
mod endpoint;
mod errors;
mod message_read;
mod relay;
mod server_version;
mod topic_list;

pub use dialect::KafkaDialect;
pub use driver::KafkaDriver;
