use std::io;

use thiserror::Error;

/// What the auth layer could not do. Engine crates map this to their own
/// `DriverError`, so this stays free of `tablepro-core`.
#[derive(Debug, Error)]
pub enum AuthError {
    /// No Application Default Credentials were found: no
    /// `GOOGLE_APPLICATION_CREDENTIALS`, no gcloud well-known file, and
    /// the metadata server did not answer.
    #[error("no Google credentials were found")]
    NoCredentials,

    #[error("reading {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: io::Error,
    },

    #[error("the credentials file is not valid JSON: {0}")]
    Parse(String),

    /// The credentials file parsed but names a type or fields this crate
    /// does not handle yet.
    #[error("unsupported credential kind: {0}")]
    UnsupportedKind(String),

    /// The private key could not be read or used to sign.
    #[error("signing the token request failed: {0}")]
    Signing(String),

    /// The token endpoint could not be reached.
    #[error("reaching the token endpoint failed: {0}")]
    Transport(String),

    /// The token endpoint answered, but not with a token. `status` is the
    /// HTTP status, `body` the server's own words, trimmed.
    #[error("the token endpoint refused the request (HTTP {status}): {body}")]
    Refused { status: u16, body: String },

    /// The token endpoint answered 200 with a body this crate could not
    /// read.
    #[error("the token endpoint's answer could not be read: {0}")]
    Protocol(String),
}

impl AuthError {
    /// Whether the refusal is an authentication problem rather than a
    /// transient one, so a caller can turn it into an auth error rather
    /// than retry.
    pub fn is_auth(&self) -> bool {
        match self {
            Self::Refused { status, .. } => matches!(status, 400 | 401 | 403),
            Self::NoCredentials | Self::UnsupportedKind(_) | Self::Signing(_) => true,
            _ => false,
        }
    }
}
