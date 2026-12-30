//! The InfluxDB driver: InfluxQL over the HTTP `/query` API, with every
//! connection dialled through the target's transport, so a request
//! reaches the server over SSH the same as any other driver.
//!
//! InfluxDB is a timeseries engine. The core has no timeseries data
//! model, so a database's measurements show as tables and their tags and
//! fields as columns, the `Relational` sidebar. Reads run InfluxQL on a
//! fresh HTTP request each; the server stops a query whose request was
//! dropped. The engine has no row-level update or delete and line
//! protocol carries no changed-row count, so grid saves and structure
//! changes are not offered: the driver is a read client, enforced by
//! `ReadOnlyEnforcement::ClientGuard`.
//!
//! The HTTP wire is built here on hyper, not on the `influxdb` crate: that
//! crate pulls in reqwest, which brings its own TLS and dials a URL by
//! itself, so it would honour neither the aws-lc-rs rule nor the SSH
//! transport (`core/docs/adding-drivers.md`, section 1).

#![expect(dead_code, reason = "first pass; paging helpers are wired as larger reads land")]

mod capabilities;
mod client;
mod connection;
mod dialect;
mod driver;
mod editor_run;
mod editor_session;
mod endpoint;
mod errors;
mod history;
mod influxql;
mod response;

pub use dialect::InfluxDialect;
pub use driver::InfluxDriver;
