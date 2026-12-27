use std::path::PathBuf;

use thiserror::Error;

use crate::{
    ErrorCategory, InstanceProblem, LocalSocketProblem, NetworkEndpoint, RedirectProblem, SshFailure, TimeoutPhase,
};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum TransportError {
    #[error("could not resolve {host}: {detail}")]
    NameResolution { host: String, detail: String },

    #[error("{endpoint} refused the connection")]
    Refused { endpoint: NetworkEndpoint },

    #[error("could not reach {endpoint}: {detail}")]
    Unreachable { endpoint: NetworkEndpoint, detail: String },

    // Android drops the packets of an app without its local network permission, which looks like a timeout otherwise.
    #[error("the system keeps this app from the local network, where {endpoint} is")]
    LocalNetworkBlocked { endpoint: NetworkEndpoint },

    #[error("timed out during {phase}")]
    Timeout { phase: TimeoutPhase },

    #[error("could not connect to the socket {}: {problem}", .path.display())]
    LocalSocket { path: PathBuf, problem: LocalSocketProblem },

    #[error("could not find the port of {host}\\{instance}: {problem}")]
    NamedInstance {
        host: String,
        instance: String,
        problem: InstanceProblem,
    },

    /// The listener sent the login to `target`, which is `None` where it
    /// could not be read.
    #[error("the listener redirected the login{}: {problem}", .target.as_ref().map(|target| format!(" to {target}")).unwrap_or_default())]
    Redirect {
        target: Option<NetworkEndpoint>,
        problem: RedirectProblem,
    },

    #[error(transparent)]
    Ssh(#[from] SshFailure),
}

impl TransportError {
    /// A name for the variant that stays the same across releases, for
    /// a caller outside Rust, such as another platform's UI, that words the error itself. The variant's fields are its parameters.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NameResolution { .. } => "transport.name_resolution",
            Self::Refused { .. } => "transport.refused",
            Self::Unreachable { .. } => "transport.unreachable",
            Self::LocalNetworkBlocked { .. } => "transport.local_network_blocked",
            Self::Timeout { .. } => "transport.timeout",
            Self::LocalSocket { .. } => "transport.local_socket",
            Self::NamedInstance { .. } => "transport.named_instance",
            Self::Redirect { .. } => "transport.redirect",
            Self::Ssh(..) => "transport.ssh",
        }
    }
}

impl TransportError {
    pub fn category(&self) -> ErrorCategory {
        match self {
            Self::NameResolution { .. }
            | Self::Refused { .. }
            | Self::Unreachable { .. }
            | Self::LocalNetworkBlocked { .. }
            | Self::LocalSocket { .. }
            | Self::NamedInstance { .. }
            | Self::Redirect { .. } => ErrorCategory::Network,
            Self::Timeout { .. } => ErrorCategory::Timeout,
            Self::Ssh(failure) => failure.category(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync_error<E: std::error::Error + Send + Sync + 'static>() {}

    #[test]
    fn is_send_sync_error() {
        assert_send_sync_error::<TransportError>();
    }

    #[test]
    fn category_follows_the_variant_and_delegates_ssh() {
        let endpoint = NetworkEndpoint::new("db.example.com", 5432).unwrap();
        let cases = [
            (
                TransportError::NameResolution {
                    host: "db.example.com".to_owned(),
                    detail: "no such host".to_owned(),
                },
                ErrorCategory::Network,
            ),
            (
                TransportError::Refused {
                    endpoint: endpoint.clone(),
                },
                ErrorCategory::Network,
            ),
            (
                TransportError::LocalNetworkBlocked {
                    endpoint: endpoint.clone(),
                },
                ErrorCategory::Network,
            ),
            (
                TransportError::Unreachable {
                    endpoint,
                    detail: "no route to host".to_owned(),
                },
                ErrorCategory::Network,
            ),
            (
                TransportError::Timeout {
                    phase: TimeoutPhase::Connect,
                },
                ErrorCategory::Timeout,
            ),
            (
                TransportError::Ssh(SshFailure::InteractionCancelled),
                ErrorCategory::Authentication,
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error.category(), expected, "{error:?}");
        }
    }
}
