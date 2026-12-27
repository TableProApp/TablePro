#[cfg(not(target_os = "android"))]
mod platform {
    use std::sync::Arc;

    use rustls::client::danger::ServerCertVerifier;
    use rustls::crypto::CryptoProvider;
    use rustls_pki_types::CertificateDer;

    use crate::tls::TlsSetupError;

    pub(crate) fn verifier(
        extra_roots: Vec<CertificateDer<'static>>,
        provider: Arc<CryptoProvider>,
    ) -> Result<Arc<dyn ServerCertVerifier>, TlsSetupError> {
        Ok(Arc::new(rustls_platform_verifier::Verifier::new_with_extra_roots(
            extra_roots,
            provider,
        )?))
    }

    pub(crate) fn certificates() -> Vec<CertificateDer<'static>> {
        let native = rustls_native_certs::load_native_certs();
        if !native.errors.is_empty() {
            tracing::warn!(
                errors = native.errors.len(),
                "some system CA certificates could not be loaded"
            );
        }
        native.certs
    }
}

// Android gives native code no trust store, so the app reads the phone's authorities and hands them over
// (core/docs/decisions/0156-android-checks-certificates-against-authorities-the-app-hands-over.md).
#[cfg(any(target_os = "android", test))]
mod handed_over {
    use std::sync::{Arc, PoisonError, RwLock};

    use rustls::RootCertStore;
    use rustls::client::WebPkiServerVerifier;
    use rustls::client::danger::ServerCertVerifier;
    use rustls::crypto::CryptoProvider;
    use rustls_pki_types::CertificateDer;

    use crate::tls::TlsSetupError;

    static AUTHORITIES: RwLock<Vec<CertificateDer<'static>>> = RwLock::new(Vec::new());

    /// Replaces the authorities every later connection trusts. One that cannot be read is left out, as a platform's own
    /// store does, and the count of those kept comes back.
    pub fn trust_authorities(certificates: impl IntoIterator<Item = Vec<u8>>) -> usize {
        let mut scratch = RootCertStore::empty();
        let kept: Vec<_> = certificates
            .into_iter()
            .map(CertificateDer::from)
            .filter(|certificate| scratch.add(certificate.clone()).is_ok())
            .collect();
        let count = kept.len();
        *AUTHORITIES.write().unwrap_or_else(PoisonError::into_inner) = kept;
        count
    }

    pub fn certificates() -> Vec<CertificateDer<'static>> {
        AUTHORITIES.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn verifier(
        extra_roots: Vec<CertificateDer<'static>>,
        provider: Arc<CryptoProvider>,
    ) -> Result<Arc<dyn ServerCertVerifier>, TlsSetupError> {
        let mut roots = RootCertStore::empty();
        roots.add_parsable_certificates(certificates());
        for certificate in extra_roots {
            roots.add(certificate)?;
        }
        WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .map(|verifier| verifier as Arc<dyn ServerCertVerifier>)
            .map_err(|error| rustls::Error::General(error.to_string()).into())
    }
}

#[cfg(target_os = "android")]
pub(crate) use handed_over::verifier;
#[cfg(target_os = "android")]
pub use handed_over::{certificates, trust_authorities};
#[cfg(not(target_os = "android"))]
pub(crate) use platform::{certificates, verifier};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    use rustls::crypto::aws_lc_rs;
    use rustls_pki_types::{CertificateDer, ServerName, UnixTime};

    use super::handed_over::{certificates, trust_authorities, verifier};

    struct Authority {
        certificate: CertificateDer<'static>,
        issuer: Issuer<'static, KeyPair>,
    }

    fn authority() -> Authority {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let certificate = params.self_signed(&key).unwrap().der().clone();
        Authority {
            certificate,
            issuer: Issuer::new(params, key),
        }
    }

    fn server(name: &str, authority: &Authority) -> CertificateDer<'static> {
        let key = KeyPair::generate().unwrap();
        let params = CertificateParams::new(vec![name.to_owned()]).unwrap();
        params.signed_by(&key, &authority.issuer).unwrap().der().clone()
    }

    fn accepts(
        extra_roots: Vec<CertificateDer<'static>>,
        certificate: &CertificateDer<'_>,
        name: &'static str,
    ) -> bool {
        verifier(extra_roots, Arc::new(aws_lc_rs::default_provider()))
            .unwrap()
            .verify_server_cert(
                certificate,
                &[],
                &ServerName::try_from(name).unwrap(),
                &[],
                UnixTime::now(),
            )
            .is_ok()
    }

    // One case, since the authorities belong to the whole process.
    #[test]
    fn a_server_is_checked_against_the_phones_authorities_and_the_connections_own() {
        let provider = Arc::new(aws_lc_rs::default_provider());
        assert!(verifier(Vec::new(), provider).is_err(), "nothing to check against");

        let (phone, company, stranger) = (authority(), authority(), authority());
        let kept = trust_authorities([phone.certificate.to_vec(), b"not a certificate".to_vec()]);
        assert_eq!(kept, 1);
        assert_eq!(certificates(), std::slice::from_ref(&phone.certificate));

        let public = server("db.example.com", &phone);
        assert!(accepts(Vec::new(), &public, "db.example.com"));
        assert!(!accepts(Vec::new(), &public, "other.example.com"));

        let internal = server("db.internal", &company);
        assert!(!accepts(Vec::new(), &internal, "db.internal"));
        assert!(accepts(vec![company.certificate.clone()], &internal, "db.internal"));
        assert!(accepts(vec![company.certificate.clone()], &public, "db.example.com"));
        assert!(!accepts(
            vec![company.certificate],
            &server("db.internal", &stranger),
            "db.internal"
        ));

        trust_authorities([stranger.certificate.to_vec()]);
        assert!(!accepts(Vec::new(), &public, "db.example.com"));
    }
}
