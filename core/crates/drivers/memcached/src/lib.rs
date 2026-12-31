//! The Memcached driver: the text protocol wired over a stream the
//! target's transport opens, wrapped in TLS here so rustls stays on
//! aws-lc-rs.
//!
//! Memcached has no SQL and no server-side key enumeration. The
//! workspace lists keys with `lru_crawler metadump`, or `stats
//! cachedump` on a server without the crawler, and reads one key's value
//! with `gets`. The editor sends one command per line. A link speaks one
//! request at a time, since the text protocol has no request ids: a
//! stopped request closes its link, which the next call opens anew.

mod calls;
mod capabilities;
mod command;
mod connection;
mod dialect;
mod driver;
mod editor_run;
mod editor_session;
mod endpoint;
mod errors;
mod key_read;
mod key_scan;
mod link;
mod protocol;
mod reply_rows;
mod server_version;
mod stream_read;
mod tls_watch;

pub use dialect::MemcachedDialect;
pub use driver::MemcachedDriver;
pub use protocol::{key_bytes, key_text};
