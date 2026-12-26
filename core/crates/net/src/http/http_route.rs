use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{DriverError, LivenessPolicy, NetworkTarget, TlsFailure, TlsMode, Transport};

/// The route one server's requests take, for what only the route can
/// say about a failure.
pub struct HttpRoute {
    transport: Arc<dyn Transport>,
    tls_requested: bool,
    tls_server_name: String,
    login_timeout: Duration,
}

impl HttpRoute {
    pub fn new(target: &NetworkTarget, liveness: &LivenessPolicy) -> Self {
        Self {
            transport: target.transport.clone(),
            tls_requested: target.tls.mode != TlsMode::Disable,
            tls_server_name: target.tls_server_name().to_owned(),
            login_timeout: liveness.login_timeout,
        }
    }

    pub fn tls_requested(&self) -> bool {
        self.tls_requested
    }

    /// The URL names the service the transport reaches, not the socket it
    /// opens, since that name is what the Host header and the certificate
    /// are about.
    pub fn service_url(&self) -> String {
        let scheme = if self.tls_requested { "https" } else { "http" };
        let service = self.transport.service_endpoint();
        let host = service.host();
        if host.contains(':') {
            format!("{scheme}://[{host}]:{}", service.port())
        } else {
            format!("{scheme}://{host}:{}", service.port())
        }
    }

    /// A stream that closed may be the transport's doing, such as an SSH
    /// master that exited, which says more than "connection lost".
    pub async fn explain(&self, error: DriverError) -> DriverError {
        if !matches!(error, DriverError::ConnectionLost { .. }) {
            return error;
        }
        match self.transport.explain_closed_stream().await {
            Some(transport) => DriverError::Transport(transport),
            None => error,
        }
    }

    /// A server that takes only TLS drops a login in the clear unanswered,
    /// which a handshake of its own tells apart.
    pub async fn refused_in_the_clear(&self, failed: DriverError) -> DriverError {
        if self.tls_requested || !matches!(failed, DriverError::ConnectionLost { .. }) {
            return failed;
        }
        let within = self.login_timeout;
        if !crate::tls::serves_tls(self.transport.as_ref(), &self.tls_server_name, within).await {
            return failed;
        }
        DriverError::Tls {
            failure: TlsFailure::ServerRequiresTls,
            detail: failed.to_string(),
        }
    }
}
