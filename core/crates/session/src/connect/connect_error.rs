use tablepro_core::{DriverError, ErrorCategory, TimeoutPhase, TransportError};
use tablepro_storage::{CredentialError, KeyringError};
use thiserror::Error;

use crate::health::FailureCause;
use crate::runtime::TaskPanic;

/// Why a connect attempt produced no session.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ConnectError {
    #[error(transparent)]
    Driver(#[from] DriverError),
    /// A Supabase direct host could not be reached. It has an IPv6
    /// address only, unless the project has the IPv4 add-on.
    #[error("could not reach the Supabase direct host {host}, which is IPv6 only by default: {source}")]
    SupabaseDirectHost { host: String, source: Box<DriverError> },
    #[error(transparent)]
    Keyring(#[from] KeyringError),
    #[error("the {0} driver is not available")]
    UnknownDriver(String),
    #[error("cancelled")]
    Cancelled,
    #[error("the connect task panicked: {0}")]
    Panicked(TaskPanic),
}

impl ConnectError {
    /// A name for the variant that stays the same across releases, for
    /// a caller outside Rust, such as another platform's UI, that words the error itself. The variant's fields are its parameters.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Driver(..) => "connect.driver",
            Self::SupabaseDirectHost { .. } => "connect.supabase_direct_host",
            Self::Keyring(..) => "connect.keyring",
            Self::UnknownDriver(..) => "connect.unknown_driver",
            Self::Cancelled => "connect.cancelled",
            Self::Panicked(..) => "connect.panicked",
        }
    }
}

impl From<CredentialError> for ConnectError {
    fn from(error: CredentialError) -> Self {
        match error {
            CredentialError::Keyring(error) => Self::Keyring(error),
            CredentialError::Cancelled => Self::Cancelled,
        }
    }
}

impl ConnectError {
    /// Name a Supabase direct host as the cause of an address or routing
    /// failure. Any other failure means the host answered.
    pub(crate) fn explaining_host(self, direct_host: Option<&str>) -> Self {
        match (self, direct_host) {
            (
                Self::Driver(
                    source @ (DriverError::Transport(
                        TransportError::NameResolution { .. }
                        | TransportError::Unreachable { .. }
                        | TransportError::Timeout {
                            phase: TimeoutPhase::Connect,
                        },
                    )
                    | DriverError::Timeout {
                        phase: TimeoutPhase::Connect,
                        ..
                    }),
                ),
                Some(host),
            ) => Self::SupabaseDirectHost {
                host: host.to_owned(),
                source: Box::new(source),
            },
            (error, _) => error,
        }
    }

    /// The cause to park on when retrying cannot help, `None` when a
    /// retry on a backoff might.
    ///
    /// A missing or unreadable secret needs the user, so it parks as an
    /// authentication failure; so does a file that is gone.
    pub fn failure_cause(&self) -> Option<FailureCause> {
        match self {
            Self::Driver(error) if error.category() == ErrorCategory::File => Some(FailureCause::Configuration),
            Self::Driver(error) => FailureCause::of(error),
            Self::SupabaseDirectHost { source, .. } => FailureCause::of(source),
            Self::Keyring(_) => Some(FailureCause::Authentication),
            Self::UnknownDriver(_) => Some(FailureCause::Configuration),
            Self::Cancelled | Self::Panicked(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tablepro_core::credentials::SecretKind;
    use tablepro_core::{LossPhase, SshFailure, TransportError};

    use super::*;

    #[test]
    fn missing_secrets_and_files_park_and_losses_retry() {
        let not_stored = ConnectError::Keyring(KeyringError::SecretNotStored {
            kind: SecretKind::DatabasePassword,
        });
        let gone = ConnectError::Driver(DriverError::FileNotFound {
            path: PathBuf::from("/srv/app.db"),
        });
        let lost = ConnectError::Driver(DriverError::ConnectionLost {
            during: LossPhase::Connect,
        });
        let unanswered = ConnectError::Driver(DriverError::Transport(TransportError::Ssh(
            SshFailure::InteractionCancelled,
        )));

        assert_eq!(not_stored.failure_cause(), Some(FailureCause::Authentication));
        assert_eq!(gone.failure_cause(), Some(FailureCause::Configuration));
        assert_eq!(unanswered.failure_cause(), Some(FailureCause::Authentication));
        assert_eq!(lost.failure_cause(), None);
        assert_eq!(
            ConnectError::UnknownDriver("oracle".to_owned()).failure_cause(),
            Some(FailureCause::Configuration)
        );
    }

    #[test]
    fn only_an_address_or_routing_failure_names_the_supabase_direct_host() {
        let host = "db.abcdefghijklmnopqrst.supabase.co";
        let endpoint = tablepro_core::NetworkEndpoint::new(host, 5432).unwrap();
        let timed_out = |phase| DriverError::Transport(TransportError::Timeout { phase });
        let explained = [
            DriverError::Transport(TransportError::NameResolution {
                host: host.to_owned(),
                detail: "no address".to_owned(),
            }),
            DriverError::Transport(TransportError::Unreachable {
                endpoint: endpoint.clone(),
                detail: "network is unreachable".to_owned(),
            }),
            timed_out(TimeoutPhase::Connect),
        ];
        let kept = [
            DriverError::auth(None),
            DriverError::Transport(TransportError::Refused { endpoint }),
            timed_out(TimeoutPhase::Login),
            DriverError::server("no such tenant"),
        ];

        for source in explained {
            let error = ConnectError::Driver(source.clone());
            assert_eq!(error.clone().explaining_host(None), error);
            let named = error.explaining_host(Some(host));
            assert_eq!(named.failure_cause(), None, "a retry might still connect");
            assert_eq!(
                named,
                ConnectError::SupabaseDirectHost {
                    host: host.to_owned(),
                    source: Box::new(source),
                }
            );
        }
        for source in kept {
            let error = ConnectError::Driver(source);
            assert_eq!(error.clone().explaining_host(Some(host)), error);
        }
    }

    #[test]
    fn a_cancelled_prompt_is_a_cancelled_connect() {
        assert_eq!(ConnectError::from(CredentialError::Cancelled), ConnectError::Cancelled);
    }
}
