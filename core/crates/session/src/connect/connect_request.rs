use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{Connection, ConnectionWarning, DatabaseDriver, SafeModeLevel, WorkspaceSettings};

use super::{ConnectionMetadata, RequestTarget};

/// Everything one connect attempt needs, secrets included.
#[derive(Clone)]
pub struct ConnectRequest {
    pub metadata: ConnectionMetadata,
    pub driver: Arc<dyn DatabaseDriver>,
    pub target: RequestTarget,
    pub workspace_settings: WorkspaceSettings,
    /// The level the session starts at. Read-Only also opens the
    /// connection read-only, through `workspace_settings`.
    pub safe_mode: SafeModeLevel,
    /// How long the whole of opening the connection may take, `None`
    /// for the liveness policy's own bound on each step.
    pub connect_timeout: Option<Duration>,
    /// The record asks for TLS where the server offers it, and its engine opens that without any.
    pub tls_not_used: bool,
}

impl ConnectRequest {
    /// What to tell the user about how `connection` opened from this request.
    pub(crate) fn warnings(&self, connection: &dyn Connection) -> Vec<ConnectionWarning> {
        let mut warnings = connection.warnings();
        if self.tls_not_used && !warnings.contains(&ConnectionWarning::TlsNotUsed) {
            warnings.push(ConnectionWarning::TlsNotUsed);
        }
        warnings
    }

    /// Open read-only whatever level was asked for, as a file the user
    /// chose to open read-only is.
    pub fn open_read_only(&mut self) {
        self.safe_mode = SafeModeLevel::ReadOnly;
        self.workspace_settings.read_only = true;
    }

    /// The same server, user and settings opening another of the server's
    /// databases, for a window that follows a query tab there. `None` for
    /// a file, which is the one database it opens.
    pub fn in_database(&self, database: &str) -> Option<Self> {
        let mut request = self.for_reconnect();
        match &mut request.target {
            RequestTarget::Network { database: opened, .. } => *opened = Some(database.to_owned()),
            RequestTarget::File(_) => return None,
        }
        Some(request)
    }

    /// The request a reconnect sends: the same server, user and
    /// settings, never a retarget.
    pub fn for_reconnect(&self) -> Self {
        Self {
            target: self.target.for_reconnect(),
            ..self.clone()
        }
    }
}

/// Only what identifies the request: a log line must never carry a host
/// list or a user name the user did not choose to share.
impl fmt::Debug for ConnectRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectRequest")
            .field("id", &self.metadata.id)
            .field("name", &self.metadata.name)
            .finish_non_exhaustive()
    }
}
