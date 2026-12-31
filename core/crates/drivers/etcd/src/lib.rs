//! The etcd driver: etcd's v3 gRPC-gateway JSON API over HTTP, reached
//! through a stream the target's transport opens and TLS the driver wraps
//! itself, so rustls stays on aws-lc-rs and an SSH forward carries it.
//!
//! etcd has no SQL. The workspace lists keys with a bounded `Range` and
//! reads one key's value with another; the editor sends one etcdctl-style
//! command per line. Every request runs on its own HTTP stream over the
//! pooled connection, so a long read holds nothing else up. How a
//! key-value engine meets the contract is in
//! [adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql).

#![expect(
    dead_code,
    reason = "first pass; some wire fields and helpers are wired as more of the API lands"
)]

mod capabilities;
mod client;
mod command;
mod connection;
mod dialect;
mod driver;
mod editor_run;
mod editor_session;
mod endpoint;
mod errors;
mod export;
mod key_name;
mod keys;
mod wire;

pub use dialect::EtcdDialect;
pub use driver::EtcdDriver;
pub use key_name::{key_bytes, key_text};
