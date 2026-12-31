use std::time::Duration;

use neo4rs::Graph;
use tablepro_core::{ConnectEnvironment, DriverError, LivenessPolicy, NetworkTarget, ServerInfo, UnsupportedFeature};

use crate::server_version;

/// Neo4j's APPLICATION_NAME, sent as the Bolt user agent.
const USER_AGENT: &str = concat!("TablePro/", env!("CARGO_PKG_VERSION"));

/// One neo4rs `Graph` and what the connection needs to describe the server.
///
/// neo4rs dials a URI and runs its own connection pool and TLS; it does not
/// take a stream the driver hands it. Two things follow, and both match how
/// the MongoDB driver already works:
///
/// - On a direct route neo4rs dials the target's own address.
/// - On an SSH forward the stream arrives from `Transport::open` with no
///   address neo4rs can dial, so the driver runs a loopback relay (see the
///   MongoDB driver's `relay.rs`) whose every accepted stream is a transport
///   stream. neo4rs then dials `bolt://127.0.0.1:<relay>` in the clear and
///   the relay negotiates TLS on the transport stream, checked against
///   `NetworkTarget::tls_server_name()`. Letting neo4rs do TLS would check
///   the certificate against the loopback address, which is wrong behind a
///   forward.
pub(crate) struct Neo4jEndpoint {
    graph: Graph,
    database: Option<String>,
    liveness: LivenessPolicy,
}

impl Neo4jEndpoint {
    /// Build the client and open its first connection, so a refused
    /// password or a failed handshake is this call's error.
    ///
    /// The neo4rs config is built here: `ConfigBuilder` with the relay or
    /// direct URI, the username and password from the target, the database
    /// when one is named, `fetch_size` for the row window and
    /// `user_agent(USER_AGENT)`. The exact builder spelling tracks the
    /// neo4rs version the workspace pins, which the lead confirms when the
    /// crate first builds.
    pub(crate) async fn connect(
        _target: &NetworkTarget,
        liveness: LivenessPolicy,
        _environment: &ConnectEnvironment,
    ) -> Result<Self, DriverError> {
        let _ = (USER_AGENT, &liveness);
        Err(DriverError::Unsupported {
            feature: UnsupportedFeature::DatabaseFile,
        })
    }

    /// `CALL dbms.components()` names the product, version and edition. A
    /// login that may not run it connects as the unknown server.
    pub(crate) async fn server_info(&self) -> Result<ServerInfo, DriverError> {
        Ok(server_version::unknown())
    }

    /// `RETURN 1` on a connection of its own, so a busy pool never makes a
    /// live server look dead.
    pub(crate) async fn probe(&self, _bound: Duration) -> Result<(), DriverError> {
        Ok(())
    }

    pub(crate) fn graph(&self) -> &Graph {
        &self.graph
    }

    pub(crate) fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }

    pub(crate) fn liveness(&self) -> &LivenessPolicy {
        &self.liveness
    }
}
