use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rustls::client::ResolvesClientCert;
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, SignatureScheme};
use tablepro_core::{DriverError, LossPhase, TlsFailure};

/// How often servers asked for a client certificate that the connection
/// has none of.
///
/// Under TLS 1.3 the client's handshake ends before the server refuses a
/// missing certificate, and the socket the server then closes can take
/// its alert with it. What reaches the driver is a connection that was
/// lost right after a handshake that worked, so the request is what tells
/// a refusal apart from a drop.
#[derive(Debug, Clone, Default)]
pub struct CertificateRequests(Arc<AtomicU64>);

impl CertificateRequests {
    /// Watches every handshake made with `config` from now on. rustls
    /// resumes a session only while the config keeps the same resolver,
    /// so one watch serves all the attempts. A config that holds a
    /// certificate is left as it is: a server that hangs up on one does
    /// not want for it.
    pub fn watch(config: &mut Arc<ClientConfig>) -> Self {
        let requests = Self::default();
        if !config.client_auth_cert_resolver.has_certs() {
            Arc::make_mut(config).client_auth_cert_resolver = Arc::new(NoCertificate(requests.clone()));
        }
        requests
    }

    /// Taken before each connect: a server may also ask and take no for
    /// an answer, which says nothing of a later connection it drops.
    pub fn attempt(&self) -> CertificateAttempt {
        CertificateAttempt {
            requests: self.clone(),
            before: self.0.load(Ordering::Relaxed),
        }
    }
}

/// One attempt to connect, and whether the server asked in it.
#[derive(Debug)]
pub struct CertificateAttempt {
    requests: CertificateRequests,
    before: u64,
}

impl CertificateAttempt {
    /// A connect that was lost, as the refusal it most likely is when the
    /// server asked for a certificate. Every other error as it is.
    pub fn explain(&self, error: DriverError) -> DriverError {
        let lost = matches!(
            error,
            DriverError::ConnectionLost {
                during: LossPhase::Connect
            }
        );
        if !lost || self.requests.0.load(Ordering::Relaxed) == self.before {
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
struct NoCertificate(CertificateRequests);

impl ResolvesClientCert for NoCertificate {
    fn resolve(&self, _root_hint_subjects: &[&[u8]], _sigschemes: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        self.0.0.fetch_add(1, Ordering::Relaxed);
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
        let mut config = build_client_config(&TlsConfig::verify_full()).unwrap().unwrap();
        let requests = CertificateRequests::watch(&mut config);

        let attempt = requests.attempt();
        assert_eq!(attempt.explain(lost(LossPhase::Connect)), lost(LossPhase::Connect));

        config.client_auth_cert_resolver.resolve(&[], &[]);
        assert_eq!(attempt.explain(lost(LossPhase::Statement)), lost(LossPhase::Statement));
        assert_eq!(attempt.explain(DriverError::Cancelled), DriverError::Cancelled);
        assert!(matches!(
            attempt.explain(lost(LossPhase::Connect)),
            DriverError::Tls {
                failure: TlsFailure::HandshakeRejected,
                ..
            }
        ));
    }

    #[test]
    fn what_one_attempt_was_asked_says_nothing_of_the_next() {
        let mut config = build_client_config(&TlsConfig::verify_full()).unwrap().unwrap();
        let requests = CertificateRequests::watch(&mut config);
        config.client_auth_cert_resolver.resolve(&[], &[]);

        let next = requests.attempt();

        assert_eq!(next.explain(lost(LossPhase::Connect)), lost(LossPhase::Connect));
    }
}
