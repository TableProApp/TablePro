use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::verify_server_name;
use rustls::server::ParsedCertificate;
use rustls::{CertificateError, DigitallySignedStruct, Error, SignatureScheme};
use rustls_pki_types::{CertificateDer, ServerName, UnixTime};
use x509_cert::Certificate;
use x509_cert::der::Decode;
use x509_cert::der::asn1::ObjectIdentifier;
use x509_cert::ext::pkix::ExtendedKeyUsage;

const SERVER_AUTH: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.3.1");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameCheck {
    Checked,
    Skipped,
}

/// Accepts a server whose own certificate is in the file the person chose, though it is marked as an authority.
/// `openssl req -x509` marks what it makes so, and webpki takes no authority for a server.
#[derive(Debug)]
pub(super) struct ChosenCertificateVerifier {
    inner: Arc<dyn ServerCertVerifier>,
    chosen: Vec<CertificateDer<'static>>,
    name_check: NameCheck,
}

impl ChosenCertificateVerifier {
    pub(super) fn new(
        inner: Arc<dyn ServerCertVerifier>,
        chosen: Vec<CertificateDer<'static>>,
        name_check: NameCheck,
    ) -> Self {
        Self {
            inner,
            chosen,
            name_check,
        }
    }

    // The whole certificate, since another one can have the same name and key.
    fn is_chosen(&self, certificate: &CertificateDer<'_>) -> bool {
        self.chosen.iter().any(|chosen| chosen.as_ref() == certificate.as_ref())
    }
}

impl ServerCertVerifier for ChosenCertificateVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        match self
            .inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
        {
            Err(Error::InvalidCertificate(refused)) if is_an_authority(&refused) => {
                // Choosing it is what helps, which is what an unknown issuer tells people to do.
                if !self.is_chosen(end_entity) {
                    return Err(CertificateError::UnknownIssuer.into());
                }
                check_dates_and_purpose(end_entity, now)?;
                if self.name_check == NameCheck::Checked {
                    verify_server_name(&ParsedCertificate::try_from(end_entity)?, server_name)?;
                }
                Ok(ServerCertVerified::assertion())
            }
            outcome => outcome,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Whether webpki refused a server's certificate for being marked as an authority.
pub(super) fn is_an_authority(error: &CertificateError) -> bool {
    matches!(error, CertificateError::Other(other)
        if matches!(other.0.downcast_ref(), Some(webpki::Error::CaUsedAsEndEntity)))
}

// webpki reads the purpose only after the mark it refused.
fn check_dates_and_purpose(certificate: &CertificateDer<'_>, now: UnixTime) -> Result<(), Error> {
    let unreadable = |_| Error::from(CertificateError::BadEncoding);
    let certificate = Certificate::from_der(certificate).map_err(unreadable)?.tbs_certificate;
    let not_before = UnixTime::since_unix_epoch(certificate.validity.not_before.to_unix_duration());
    let not_after = UnixTime::since_unix_epoch(certificate.validity.not_after.to_unix_duration());
    if now < not_before {
        return Err(CertificateError::NotValidYetContext { time: now, not_before }.into());
    }
    if now > not_after {
        return Err(CertificateError::ExpiredContext { time: now, not_after }.into());
    }
    match certificate.get::<ExtendedKeyUsage>().map_err(unreadable)? {
        Some((_, purposes)) if !purposes.0.contains(&SERVER_AUTH) => Err(CertificateError::InvalidPurpose.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "chosen_certificate_tests.rs"]
mod tests;
