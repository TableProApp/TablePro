use aws_lc_rs::rand;
use russh::keys::ssh_key::{Algorithm, Cipher, HashAlg, Kdf, LineEnding, PrivateKey};
use secrecy::SecretString;
use tablepro_core::SshFailure;
use zeroize::Zeroizing;

use super::identity;

/// A private key as an app that keeps its own copy writes it to a file:
/// always encrypted, since a phone has no folder the user guards as they
/// do `~/.ssh`.
#[derive(Debug)]
pub struct AppKey {
    pub text: SecretString,
    /// Opens `text` where the key came without a passphrase of its own.
    /// The app keeps it in its secret store.
    pub made_passphrase: Option<SecretString>,
    /// Unknown for a file that says nothing before it is opened.
    pub public_half: Option<AppKeyPublicHalf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppKeyPublicHalf {
    pub algorithm: String,
    pub sha256_fingerprint: String,
}

/// Read a key the user picked or pasted. One with a passphrase stays as it
/// is, and the passphrase is asked for when a server takes the key. None
/// when `text` is no key this transport signs with.
pub fn app_key(text: &str) -> Result<Option<AppKey>, SshFailure> {
    match identity::decode_text(text, None) {
        Ok(key) if identity::signs_in_process(&key) => sealed(&key).map(Some),
        Ok(_) => Ok(None),
        Err(error) if identity::needs_passphrase(&error, text) => Ok(Some(AppKey {
            text: SecretString::from(text),
            made_passphrase: None,
            public_half: PrivateKey::from_openssh(text.as_bytes())
                .ok()
                .map(|key| public_half(&key)),
        })),
        Err(_) => Ok(None),
    }
}

fn sealed(key: &PrivateKey) -> Result<AppKey, SshFailure> {
    let mut secret = Zeroizing::new([0_u8; 32]);
    let mut salt = [0_u8; 16];
    let mut check = [0_u8; 4];
    for bytes in [secret.as_mut_slice(), &mut salt, &mut check] {
        rand::fill(bytes).map_err(|_| SshFailure::Internal)?;
    }
    let passphrase = Zeroizing::new(secret.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
    // The rounds slow down guessing a word, and nobody guesses 256 random bits.
    let kdf = Kdf::Bcrypt {
        salt: salt.to_vec(),
        rounds: 1,
    };
    let text = key
        .encrypt_with(Cipher::Aes256Ctr, kdf, u32::from_be_bytes(check), passphrase.as_bytes())
        .and_then(|key| key.to_openssh(LineEnding::LF))
        .map_err(|error| {
            tracing::warn!(%error, "a private key could not be encrypted");
            SshFailure::Internal
        })?;
    Ok(AppKey {
        text: SecretString::from(text.as_str()),
        made_passphrase: Some(SecretString::from(passphrase.as_str())),
        public_half: Some(public_half(key)),
    })
}

fn public_half(key: &PrivateKey) -> AppKeyPublicHalf {
    AppKeyPublicHalf {
        algorithm: match key.algorithm() {
            // A key signs with a hash the server picks, so the name leaves it out.
            Algorithm::Rsa { .. } => "ssh-rsa".to_owned(),
            algorithm => algorithm.as_str().to_owned(),
        },
        sha256_fingerprint: key.public_key().fingerprint(HashAlg::Sha256).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use russh::keys::ssh_key::private::Ed25519Keypair;
    use secrecy::ExposeSecret;

    use super::*;

    fn key() -> PrivateKey {
        PrivateKey::from(Ed25519Keypair::from_seed(&[3; 32]))
    }

    fn text_of(key: &PrivateKey) -> String {
        key.to_openssh(LineEnding::LF).unwrap().to_string()
    }

    #[test]
    fn a_plain_key_is_written_encrypted_and_opens_with_the_passphrase_made_for_it() {
        let made = app_key(&text_of(&key())).unwrap().unwrap();

        let text = made.text.expose_secret();
        assert!(matches!(
            identity::decode_text(text, None),
            Err(russh::keys::Error::KeyIsEncrypted)
        ));
        let passphrase = made.made_passphrase.unwrap();
        let opened = identity::decode_text(text, Some(passphrase.expose_secret())).unwrap();
        assert_eq!(opened.public_key().key_data(), key().public_key().key_data());
        let public_half = made.public_half.unwrap();
        assert_eq!(public_half.algorithm, "ssh-ed25519");
        assert!(public_half.sha256_fingerprint.starts_with("SHA256:"), "{public_half:?}");
    }

    #[test]
    fn two_copies_of_one_key_share_no_passphrase() {
        let text = text_of(&key());

        let [first, second] = [(); 2].map(|()| app_key(&text).unwrap().unwrap().made_passphrase.unwrap());

        assert_ne!(first.expose_secret(), second.expose_secret());
    }

    #[test]
    fn a_key_with_a_passphrase_stays_as_it_came() {
        let kdf = Kdf::Bcrypt {
            salt: vec![5; 16],
            rounds: 4,
        };
        let text = text_of(&key().encrypt_with(Cipher::Aes256Ctr, kdf, 7, "horse").unwrap());

        let kept = app_key(&text).unwrap().unwrap();

        assert_eq!(kept.text.expose_secret(), text);
        assert!(kept.made_passphrase.is_none());
        assert_eq!(kept.public_half.unwrap(), public_half(&key()));
    }

    #[test]
    fn text_that_holds_no_private_key_is_refused() {
        for text in ["", "hello", &key().public_key().to_openssh().unwrap()] {
            assert!(app_key(text).unwrap().is_none(), "{text}");
        }
    }

    #[test]
    fn debug_output_holds_neither_the_key_nor_its_passphrase() {
        let made = app_key(&text_of(&key())).unwrap().unwrap();

        let printed = format!("{made:?}");

        assert!(!printed.contains("PRIVATE KEY"), "{printed}");
        assert!(!printed.contains(made.made_passphrase.as_ref().unwrap().expose_secret()));
    }
}
