use std::error::Error as StdError;

use rustls::{CertificateError, Error as RustlsError};
use tablepro_core::TlsFailure;

use super::chosen_certificate::is_an_authority;

pub fn classify(error: &(dyn StdError + 'static)) -> Option<(TlsFailure, String)> {
    rustls_error(error).map(|error| (failure_for(error), error.to_string()))
}

/// Whether a client library's own check refused the server's certificate for being marked as an authority.
pub fn refused_as_an_authority(error: &(dyn StdError + 'static)) -> bool {
    matches!(rustls_error(error), Some(RustlsError::InvalidCertificate(refused)) if is_an_authority(refused))
}

fn rustls_error<'a>(error: &'a (dyn StdError + 'static)) -> Option<&'a RustlsError> {
    let mut current: Option<&(dyn StdError + 'static)> = Some(error);
    while let Some(candidate) = current {
        if let Some(rustls_error) = candidate.downcast_ref::<RustlsError>() {
            return Some(rustls_error);
        }
        current = match candidate.downcast_ref::<std::io::Error>() {
            Some(io_error) => io_error.get_ref().map(|inner| inner as &(dyn StdError + 'static)),
            None => candidate.source(),
        };
    }
    None
}

fn failure_for(error: &RustlsError) -> TlsFailure {
    match error {
        RustlsError::InvalidCertificate(certificate) => match certificate {
            CertificateError::UnknownIssuer => TlsFailure::UnknownIssuer,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                TlsFailure::NameMismatch
            }
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => TlsFailure::Expired,
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => TlsFailure::NotYetValid,
            CertificateError::Revoked => TlsFailure::Revoked,
            #[cfg(target_vendor = "apple")]
            CertificateError::Other(other) => apple_failure(&other.to_string()),
            _ => TlsFailure::Other,
        },
        RustlsError::AlertReceived(_) => TlsFailure::HandshakeRejected,
        RustlsError::InvalidMessage(_) => TlsFailure::ServerRefusedTls,
        _ => TlsFailure::Other,
    }
}

// The platform verifier hands these over only as text, with Security's own code at the end.
#[cfg(target_vendor = "apple")]
fn apple_failure(text: &str) -> TlsFailure {
    const NOT_TRUSTED: &str = "-67843";
    const EXPIRED: &str = "-67818";
    const NOT_VALID_YET: &str = "-67819";
    match text.trim_end_matches(['"', ')']).rsplit(": ").next() {
        Some(NOT_TRUSTED) => TlsFailure::UnknownIssuer,
        Some(EXPIRED) => TlsFailure::Expired,
        Some(NOT_VALID_YET) => TlsFailure::NotYetValid,
        _ => TlsFailure::Other,
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Arc;

    use rustls::{AlertDescription, InvalidMessage, OtherError};
    use thiserror::Error;

    use super::*;

    #[derive(Debug, Error)]
    #[error("connecting failed")]
    struct ConnectFailed(#[source] RustlsError);

    fn failure(error: &(dyn StdError + 'static)) -> Option<TlsFailure> {
        classify(error).map(|(failure, _)| failure)
    }

    #[test]
    fn rustls_error_boxed_in_io_error_reached_via_get_ref() {
        let io_error = io::Error::new(
            io::ErrorKind::InvalidData,
            RustlsError::InvalidCertificate(CertificateError::UnknownIssuer),
        );
        assert_eq!(failure(&io_error), Some(TlsFailure::UnknownIssuer));
        assert_eq!(failure(&io::Error::other("plain")), None);
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_code_of_the_mac_s_own_verifier_is_read_from_its_text() {
        for (code, expected) in [
            (-67843, TlsFailure::UnknownIssuer),
            (-67818, TlsFailure::Expired),
            (-67819, TlsFailure::NotYetValid),
            (-1, TlsFailure::Other),
        ] {
            let text = io::Error::other(format!("“localhost” certificate: no: {code}"));
            let other = CertificateError::Other(OtherError(Arc::new(text)));
            assert_eq!(failure(&RustlsError::InvalidCertificate(other)), Some(expected));
        }
    }

    #[test]
    fn only_the_mark_of_an_authority_reads_as_refused_for_it() {
        let marked = CertificateError::Other(OtherError(Arc::new(webpki::Error::CaUsedAsEndEntity)));
        let other = CertificateError::Other(OtherError(Arc::new(webpki::Error::BadDer)));
        let refused = |error: CertificateError| {
            refused_as_an_authority(&io::Error::new(
                io::ErrorKind::InvalidData,
                RustlsError::InvalidCertificate(error),
            ))
        };

        assert!(refused(marked));
        assert!(!refused(other));
        assert!(!refused(CertificateError::UnknownIssuer));
        assert!(!refused_as_an_authority(&io::Error::other("plain")));
    }

    #[test]
    fn thiserror_wrapper_source_chain_reaches_rustls_error() {
        let wrapped = ConnectFailed(RustlsError::InvalidCertificate(CertificateError::NotValidForName));
        assert_eq!(failure(&wrapped), Some(TlsFailure::NameMismatch));
    }

    #[test]
    fn mapping_table() {
        let cases = [
            (
                RustlsError::InvalidCertificate(CertificateError::UnknownIssuer),
                TlsFailure::UnknownIssuer,
            ),
            (
                RustlsError::InvalidCertificate(CertificateError::NotValidForName),
                TlsFailure::NameMismatch,
            ),
            (
                RustlsError::InvalidCertificate(CertificateError::Expired),
                TlsFailure::Expired,
            ),
            (
                RustlsError::InvalidCertificate(CertificateError::NotValidYet),
                TlsFailure::NotYetValid,
            ),
            (
                RustlsError::InvalidCertificate(CertificateError::Revoked),
                TlsFailure::Revoked,
            ),
            (
                RustlsError::InvalidCertificate(CertificateError::BadSignature),
                TlsFailure::Other,
            ),
            (
                RustlsError::AlertReceived(AlertDescription::HandshakeFailure),
                TlsFailure::HandshakeRejected,
            ),
            (
                RustlsError::InvalidMessage(InvalidMessage::InvalidContentType),
                TlsFailure::ServerRefusedTls,
            ),
            (RustlsError::DecryptError, TlsFailure::Other),
            // A client library's own check of a certificate marked as an authority. Its driver knows if choosing it helps.
            (
                RustlsError::InvalidCertificate(CertificateError::Other(OtherError(Arc::new(
                    webpki::Error::CaUsedAsEndEntity,
                )))),
                TlsFailure::Other,
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(failure(&error), Some(expected), "{error:?}");
        }
    }
}
