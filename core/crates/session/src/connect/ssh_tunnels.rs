use std::fmt;
use std::sync::Arc;

use futures::future::BoxFuture;
use tablepro_core::credentials::CredentialInteraction;
use tablepro_core::{LivenessPolicy, NetworkEndpoint, Transport, TransportError};
use tablepro_process::{PtyChannel, PtySize};
use tablepro_ssh::{ShellPermit, SshConfig, SshShellError};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

/// How a connect reaches a server through SSH. The app passes in its
/// platform's transport, as it passes a `ProcessHold`: on Linux
/// `tablepro_ssh::SshServices`, the system OpenSSH client, and on Windows
/// `tablepro_ssh::InProcessSsh` (core ADR 0009).
pub trait SshTunnels: fmt::Debug + Send + Sync {
    fn open(
        &self,
        config: &SshConfig,
        liveness: LivenessPolicy,
        interaction: CredentialInteraction,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<Arc<dyn SshTunnel>, TransportError>>;
}

/// One SSH session, which ends when the last holder drops it.
pub trait SshTunnel: Send + Sync {
    /// A transport to `target` through the session.
    fn forward(
        self: Arc<Self>,
        target: NetworkEndpoint,
        liveness: LivenessPolicy,
    ) -> BoxFuture<'static, Result<Arc<dyn Transport>, TransportError>>;

    // A login shell on the destination, on a pseudo-terminal of the server's, with no login of its own (core ADR 0144).
    // `permit` is asked right before it starts. The caller holds the session while the shell runs.
    fn open_shell(
        self: Arc<Self>,
        _size: PtySize,
        _liveness: LivenessPolicy,
        _permit: ShellPermit,
    ) -> BoxFuture<'static, Result<PtyChannel, SshShellError>> {
        Box::pin(std::future::ready(Err(SshShellError::Unsupported)))
    }

    /// Fires when the session ends.
    fn closed(&self) -> WaitForCancellationFutureOwned;

    /// The destination the user named, for the log.
    fn destination(&self) -> &str;

    /// Where the session's first TCP connection goes, when the transport
    /// knows it.
    fn first_hop_endpoint(&self) -> Option<&NetworkEndpoint>;

    /// The process that carries the session, if one does.
    fn process_id(&self) -> Option<u32>;
}
