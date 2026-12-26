use std::error::Error as StdError;
use std::io;

use tablepro_core::{DriverError, LossPhase, TlsFailure, TransportError};

/// Where a request failed, which decides what a lost stream or a refused
/// access means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestStage {
    /// The first request of a connect, where a refused access is a login
    /// the server did not accept.
    Login {
        tls_requested: bool,
    },
    Statement,
}

/// A failure below the HTTP answer, classified by what is in its source
/// chain rather than by its words: a message can mention a certificate
/// without being a TLS failure.
pub fn network_error(error: &(dyn StdError + 'static), stage: RequestStage) -> DriverError {
    if let Some(transport) = find::<TransportError>(error) {
        return DriverError::Transport(transport.clone());
    }
    if let Some((failure, detail)) = crate::tls::classify(error) {
        return DriverError::Tls { failure, detail };
    }
    match stage {
        RequestStage::Login { tls_requested: true } if connect_phase(error) => DriverError::Tls {
            failure: TlsFailure::Other,
            detail: describe(error),
        },
        RequestStage::Login { .. } => DriverError::ConnectionLost {
            during: LossPhase::Connect,
        },
        RequestStage::Statement => DriverError::ConnectionLost {
            during: LossPhase::Statement,
        },
    }
}

/// Whether hyper failed while it was still opening the connection, which
/// with TLS on is the handshake. Nothing of the request was sent then.
pub fn connect_phase(error: &(dyn StdError + 'static)) -> bool {
    find::<hyper_util::client::legacy::Error>(error).is_some_and(hyper_util::client::legacy::Error::is_connect)
}

/// The first error of type `T` in the chain, looking inside `io::Error`
/// too, since that is where hyper and tokio-rustls keep the cause.
fn find<'a, T: StdError + 'static>(error: &'a (dyn StdError + 'static)) -> Option<&'a T> {
    let mut current = Some(error);
    while let Some(candidate) = current {
        if let Some(found) = candidate.downcast_ref::<T>() {
            return Some(found);
        }
        current = match candidate.downcast_ref::<io::Error>() {
            Some(io_error) => io_error.get_ref().map(|inner| inner as &(dyn StdError + 'static)),
            None => candidate.source(),
        };
    }
    None
}

/// The whole chain in one line, for a detail the user can act on.
fn describe(error: &(dyn StdError + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use tablepro_core::NetworkEndpoint;

    use super::*;

    #[test]
    fn a_failure_is_read_by_its_source() {
        let refused = TransportError::Refused {
            endpoint: NetworkEndpoint::new("db.example.com", 443).expect("an endpoint"),
        };
        let wrapped = io::Error::other(refused.clone());
        assert_eq!(
            network_error(&wrapped, RequestStage::Statement),
            DriverError::Transport(refused)
        );

        let certificate = io::Error::new(
            io::ErrorKind::InvalidData,
            rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer),
        );
        assert!(matches!(
            network_error(&certificate, RequestStage::Statement),
            DriverError::Tls {
                failure: TlsFailure::UnknownIssuer,
                ..
            }
        ));
    }

    #[test]
    fn a_reset_is_a_lost_connection_of_the_stage_it_came_in() {
        let reset = io::Error::from(io::ErrorKind::ConnectionReset);

        assert_eq!(
            network_error(&reset, RequestStage::Statement),
            DriverError::ConnectionLost {
                during: LossPhase::Statement
            }
        );
        assert_eq!(
            network_error(&reset, RequestStage::Login { tls_requested: false }),
            DriverError::ConnectionLost {
                during: LossPhase::Connect
            }
        );
    }
}
