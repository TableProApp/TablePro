use std::fmt;
use std::sync::Arc;

use tablepro_core::{Connection, Transport};

use crate::connect::SshTunnel;

/// A connection and the SSH session it runs through, if any.
///
/// The connection's transport already holds the SSH session; it is kept
/// here as well so the monitor can watch the master exit without asking
/// the driver.
pub struct EstablishedConnection {
    pub connection: Arc<dyn Connection>,
    pub ssh_session: Option<Arc<dyn SshTunnel>>,
    // The forward the driver dialled through the SSH session, on which a client's relay opens its own streams.
    pub ssh_transport: Option<Arc<dyn Transport>>,
}

impl fmt::Debug for EstablishedConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EstablishedConnection")
            .field("server", self.connection.server_info())
            .field("ssh", &self.ssh_session.as_ref().map(|session| session.destination()))
            .finish()
    }
}
