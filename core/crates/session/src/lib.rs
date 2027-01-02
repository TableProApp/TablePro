//! Generation-leased sessions over driver contract v2, free of GTK.
//!
//! A window holds one `Session`. Every use of its connection goes
//! through the `OperationRunner`, a monitor reconnects it on a backoff,
//! and the `SessionRegistry` keeps one database to one window. The app
//! adopts these on the GTK thread; nothing here needs an entered
//! runtime to be created.

mod client_relay;
pub mod completion;
pub mod connect;
pub mod diagram;
pub mod editor_read;
#[cfg(any(test, feature = "fakes"))]
pub mod fakes;
pub mod health;
pub mod link;
pub mod operation;
pub mod processes;
pub mod reference_lookup;
pub mod registry;
pub mod runtime;
pub mod schema_diff;
pub mod session;
mod ssh_shell;
#[cfg(test)]
mod test_support;

pub use client_relay::{ClientRelay, ClientRelayError, RelayHold, RelayPeer};
pub use connect::{
    AttemptOutcome, ConnectAttempts, ConnectError, ConnectIntent, ConnectRequest, ConnectServices, ConnectSource,
    ConnectionMetadata, Connector, CredentialSource, DriverConnector, NoStoredCredentials, PendingSave, PendingSession,
    PersistReport, RefreshedRequest, RequestTarget, persist_pending_save, resolve_saved,
};
pub use health::{
    FailureCause, LinkGeneration, MonitorSignal, Reachability, ReachabilityTarget, ReviewedHostKey, SessionHealth,
};
pub use link::{CloseReport, ConnectionLease, EstablishedConnection};
pub use operation::{DeadlinePolicy, DefaultDeadlines, OperationError, OperationKind, OperationRunner};
pub use registry::{ClaimError, RegistryEvent, SessionClaim, SessionKey, SessionRegistry};
pub use session::{ObjectListSnapshot, SchemaCatalog, Session, SessionDeps, close_editor_sessions};
pub use ssh_shell::{SessionShellError, SshShell, SshShellEnd, SshShellHold};
