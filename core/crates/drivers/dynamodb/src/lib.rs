//! The DynamoDB driver: aws-sdk-dynamodb over AWS SigV4, reaching a
//! regional HTTPS endpoint (or a local endpoint such as DynamoDB Local).
//!
//! DynamoDB has no SQL. A table is a collection of items, so the data
//! model is `Document`: the sidebar lists tables, an item opens in the
//! table tab, and the editor runs PartiQL through `ExecuteStatement`.
//! There is no server-side stop, so a read that is cut off drops its
//! HTTP request (`StatementStop::Abandon`).
//!
//! # First-pass scope
//!
//! This crate ships the parts that stand on `tablepro-core` alone:
//! capability declaration, endpoint and region resolution, and service
//! error classification. The parts that call the SDK and the editor
//! (`driver`, `connection`, `dialect`, `editor_session`) are not wired
//! here yet. They need core changes that an additive lane must not make:
//!
//! - A `SqlGrammar::DynamoDb` variant and a `sql_syntax::dynamodb` module
//!   for PartiQL, the way Redis and MongoDB have theirs. `SqlDialect`
//!   cannot be implemented without the variant.
//! - A way to carry DynamoDB's connection parameters. `Credentials` holds
//!   only a username and a password, and `NetworkTarget`/`NetworkOption`
//!   have no field for the region, the AWS profile, SSO, a session token
//!   or a custom endpoint URL. DynamoDB needs all of these.
//! - A `ServerCode::DynamoDb` variant to keep the service's own error
//!   codes stable through `DriverError`. Until then the error mapping
//!   classifies by category without a stable code.

#![expect(
    dead_code,
    reason = "first-pass scope; wired once the core changes above land, see the crate doc"
)]

mod capabilities;
mod endpoint;
mod errors;
mod operations;

pub use capabilities::CAPABILITIES;
pub use endpoint::{ResolvedEndpoint, resolve_endpoint};
pub use operations::Operation;
