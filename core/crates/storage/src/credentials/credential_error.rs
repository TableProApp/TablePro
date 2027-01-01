use tablepro_core::ConfigError;
use tablepro_core::credentials::{SecretError, SecretKind};
use thiserror::Error;

/// Why the keyring could not supply a secret a connection needs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KeyringError {
    /// Nothing is stored. Never turned into an empty secret: that would
    /// reach the server and come back as a misleading login failure.
    #[error("no {} is stored for this connection", kind_text(*.kind))]
    SecretNotStored { kind: SecretKind },
    #[error("the {} could not be read from the keyring: {error}", kind_text(*.kind))]
    Secret { kind: SecretKind, error: SecretError },
}

impl KeyringError {
    /// A name for the variant that stays the same across releases, for
    /// a caller outside Rust, such as another platform's UI, that words the error itself. The variant's fields are its parameters.
    pub fn code(&self) -> &'static str {
        match self {
            Self::SecretNotStored { .. } => "keyring.secret_not_stored",
            Self::Secret { .. } => "keyring.secret",
        }
    }
}

impl KeyringError {
    pub fn kind(&self) -> SecretKind {
        match self {
            Self::SecretNotStored { kind } | Self::Secret { kind, .. } => *kind,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CredentialError {
    #[error(transparent)]
    Keyring(#[from] KeyringError),
    /// The user dismissed the prompt.
    #[error("the credential prompt was cancelled")]
    Cancelled,
    // The record asks for a login no driver here has, and there is no password to use in its place.
    #[error(transparent)]
    SignIn(#[from] ConfigError),
}

impl CredentialError {
    /// A name for the variant that stays the same across releases, for
    /// a caller outside Rust, such as another platform's UI, that words the error itself. The variant's fields are its parameters.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Keyring(..) => "credential.keyring",
            Self::Cancelled => "credential.cancelled",
            Self::SignIn(..) => "credential.sign_in",
        }
    }
}

fn kind_text(kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::DatabasePassword => "database password",
        SecretKind::SshPassword => "SSH password",
        SecretKind::SshPassphrase => "SSH key passphrase",
    }
}
