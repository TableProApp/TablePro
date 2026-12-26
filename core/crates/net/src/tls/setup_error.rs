use tablepro_core::{ConfigError, DriverError, TlsFailure};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TlsSetupError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// rustls refused the client certificate and key, as when the key
    /// is not the certificate's.
    #[error("the client certificate cannot be used: {0}")]
    ClientIdentity(rustls::Error),
    /// Anything else rustls refused while the config was built, such as
    /// a system trust store it could not load.
    #[error("TLS setup failed: {0}")]
    Rustls(#[from] rustls::Error),
    #[error("could not encode a certificate as PEM: {0}")]
    PemEncoding(pem_rfc7468::Error),
}

impl TlsSetupError {
    /// A name for the variant that stays the same across releases, for
    /// a caller outside Rust, such as another platform's UI, that words the error itself. The variant's fields are its parameters.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Config(..) => "tls_setup.config",
            Self::ClientIdentity(..) => "tls_setup.client_identity",
            Self::Rustls(..) => "tls_setup.rustls",
            Self::PemEncoding(..) => "tls_setup.pem_encoding",
        }
    }
}

impl From<TlsSetupError> for DriverError {
    fn from(error: TlsSetupError) -> Self {
        match error {
            TlsSetupError::Config(error) => Self::Config(error),
            TlsSetupError::ClientIdentity(error) => Self::Tls {
                failure: TlsFailure::ClientIdentityInvalid,
                detail: error.to_string(),
            },
            other => Self::Tls {
                failure: TlsFailure::Other,
                detail: other.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_refused_client_certificate_is_a_client_identity_failure() {
        let refused_identity = DriverError::from(TlsSetupError::ClientIdentity(rustls::Error::InconsistentKeys(
            rustls::InconsistentKeys::KeyMismatch,
        )));
        let no_trust_store = DriverError::from(TlsSetupError::Rustls(rustls::Error::General(
            "no system certificates".to_owned(),
        )));

        assert!(matches!(
            refused_identity,
            DriverError::Tls {
                failure: TlsFailure::ClientIdentityInvalid,
                ..
            }
        ));
        assert!(
            matches!(
                no_trust_store,
                DriverError::Tls {
                    failure: TlsFailure::Other,
                    ..
                }
            ),
            "{no_trust_store:?}"
        );
    }
}
