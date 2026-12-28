use secrecy::{ExposeSecret, SecretString};
use tablepro_core::{DriverError, TransportError};
use tablepro_ssh::app_key;

use crate::error::CoreError;
use crate::library::Redacted;

// A private key for an app that copies keys into its own folder, as a phone app must. The app writes `text` to the
// file `SshAuthTag::PrivateKey` names. `made_passphrase` opens a key that came without one, and goes with the
// connection's secrets as its passphrase.
#[derive(uniffi::Record)]
pub struct AppSshKey {
    pub text: SecretString,
    pub made_passphrase: Option<SecretString>,
    // The key's own words, as `ssh-keygen -l` shows them. None where the file hides them until it is opened.
    pub algorithm: Option<String>,
    pub fingerprint: Option<String>,
}

impl std::fmt::Debug for AppSshKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppSshKey")
            .field("text", &Redacted)
            .field("made_passphrase", &self.made_passphrase.as_ref().map(|_| Redacted))
            .field("algorithm", &self.algorithm)
            .field("fingerprint", &self.fingerprint)
            .finish()
    }
}

// What the app writes to a file is always encrypted. A key with a passphrase of its own stays as it came.
#[uniffi::export]
pub fn app_ssh_key(text: SecretString) -> Result<AppSshKey, CoreError> {
    let key = app_key(text.expose_secret())
        .map_err(|error| DriverError::from(TransportError::Ssh(error)))?
        .ok_or_else(|| CoreError::failed("ssh.not_a_private_key", "the text holds no private key SSH can use"))?;
    let (algorithm, fingerprint) = key
        .public_half
        .map(|half| (half.algorithm, half.sha256_fingerprint))
        .unzip();
    Ok(AppSshKey {
        text: key.text,
        made_passphrase: key.made_passphrase,
        algorithm,
        fingerprint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_that_is_no_key_has_a_code_of_its_own() {
        let refused = app_ssh_key(SecretString::from("ssh-ed25519 AAAA someone")).unwrap_err();

        assert_eq!(refused.code(), "ssh.not_a_private_key");
        assert!(!refused.to_string().contains("AAAA"));
    }

    #[test]
    fn debug_output_holds_no_key() {
        let key = AppSshKey {
            text: SecretString::from("-----BEGIN"),
            made_passphrase: Some(SecretString::from("horse")),
            algorithm: Some("ssh-ed25519".to_owned()),
            fingerprint: None,
        };

        assert_eq!(
            format!("{key:?}"),
            "AppSshKey { text: [REDACTED], made_passphrase: Some([REDACTED]), algorithm: Some(\"ssh-ed25519\"), \
             fingerprint: None }"
        );
    }
}
