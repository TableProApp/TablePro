use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rustls::client::ResolvesClientCert;
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, SignatureScheme};
use tablepro_core::{DriverError, LossPhase, TlsFailure};

/// Whether the server asked for a client certificate that the
/// connection has none of.
///
/// Under TLS 1.3 the client's handshake ends before the server refuses a
/// missing certificate, and the socket the server then closes can take
/// its alert with it. What reaches the driver is a connection that was
/// lost right after a handshake that worked, so the request is what tells
/// a refusal apart from a drop. A server may also ask and take no for an
/// answer, so one of these is good for one attempt to connect.
#[derive(Debug, Clone, Default)]
pub struct CertificateRequest(Arc<AtomicBool>);

impl CertificateRequest {
    /// `config` for one attempt, and what its handshakes were asked. A
    /// config that holds a certificate is used as it is: a server that
    /// hangs up on one does not want for it.
    pub fn watch(config: &Arc<ClientConfig>) -> (Arc<ClientConfig>, Self) {
        let request = Self::default();
        if config.client_auth_cert_resolver.has_certs() {
            return (config.clone(), request);
        }
        let mut watched = ClientConfig::clone(config);
        watched.client_auth_cert_resolver = Arc::new(NoCertificate(request.clone()));
        (Arc::new(watched), request)
    }

    /// A connect that was lost, as the refusal it most likely is when the
    /// server asked for a certificate. Every other error as it is.
    pub fn explain(&self, error: DriverError) -> DriverError {
        let lost = matches!(
            error,
            DriverError::ConnectionLost {
                during: LossPhase::Connect
            }
        );
        if !lost || !self.0.load(Ordering::Relaxed) {
            return error;
        }
        DriverError::Tls {
            failure: TlsFailure::HandshakeRejected,
            detail: "the server asked for a client certificate, this connection has none, and the server closed the \
                     connection after the TLS handshake; it may require one"
                .to_owned(),
        }
    }
}

#[derive(Debug)]
struct NoCertificate(CertificateRequest);

impl ResolvesClientCert for NoCertificate {
    fn resolve(&self, _root_hint_subjects: &[&[u8]], _sigschemes: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        self.0.0.store(true, Ordering::Relaxed);
        None
    }

    fn has_certs(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::TlsConfig;

    use super::*;
    use crate::tls::build_client_config;

    fn lost(during: LossPhase) -> DriverError {
        DriverError::ConnectionLost { during }
    }

    #[test]
    fn only_a_connect_lost_after_the_request_is_a_refusal() {
        let unasked = CertificateRequest::default();
        let asked = CertificateRequest::default();
        NoCertificate(asked.clone()).resolve(&[], &[]);

        assert_eq!(unasked.explain(lost(LossPhase::Connect)), lost(LossPhase::Connect));
        assert_eq!(asked.explain(lost(LossPhase::Statement)), lost(LossPhase::Statement));
        assert_eq!(asked.explain(DriverError::Cancelled), DriverError::Cancelled);
        assert!(matches!(
            asked.explain(lost(LossPhase::Connect)),
            DriverError::Tls {
                failure: TlsFailure::HandshakeRejected,
                ..
            }
        ));
    }

    #[test]
    fn what_one_attempt_was_asked_says_nothing_of_the_next() {
        let config = build_client_config(&TlsConfig::verify_full()).unwrap().unwrap();
        let (first, asked) = CertificateRequest::watch(&config);
        first.client_auth_cert_resolver.resolve(&[], &[]);

        let (_, next) = CertificateRequest::watch(&config);

        assert!(matches!(
            asked.explain(lost(LossPhase::Connect)),
            DriverError::Tls { .. }
        ));
        assert_eq!(next.explain(lost(LossPhase::Connect)), lost(LossPhase::Connect));
    }
}
