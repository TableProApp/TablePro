use std::fmt;
use std::sync::Arc;

use secrecy::{ExposeSecret, SecretString};
use uuid::Uuid;

use crate::credentials::{SecretKind, SecretLookup, SecretVault};

/// The key of an encrypted database file: a passphrase, or a raw key as SQL writes one, `x'…'`.
///
/// It is the connection's password (core ADR 0150), so it is stored, synced and forgotten as one.
#[derive(Clone)]
pub struct FileKey(Source);

#[derive(Clone)]
enum Source {
    Given(SecretString),
    Stored {
        vault: Arc<dyn SecretVault>,
        connection: Uuid,
    },
}

impl FileKey {
    /// A key the app holds, typed or already read. The connection says so when the file did not need it.
    pub fn given(key: SecretString) -> Self {
        Self(Source::Given(key))
    }

    /// The key kept for a saved connection, read only once the file turns out to need one. A store may ask the user
    /// to unlock it, which nobody who opens a file without encryption should see.
    pub fn stored(vault: Arc<dyn SecretVault>, connection: Uuid) -> Self {
        Self(Source::Stored { vault, connection })
    }

    /// The key itself, unless it is still in its store.
    pub fn as_given(&self) -> Option<&SecretString> {
        match &self.0 {
            Source::Given(key) => Some(key),
            Source::Stored { .. } => None,
        }
    }

    /// The key, or `None` when none is stored or the store cannot be read, which leaves the app to ask for it.
    pub async fn read(&self) -> Option<SecretString> {
        let key = match &self.0 {
            Source::Given(key) => key.clone(),
            Source::Stored { vault, connection } => match vault.load(*connection, SecretKind::DatabasePassword).await {
                Ok(SecretLookup::Found(key)) => key,
                Ok(SecretLookup::NotStored) => return None,
                Err(error) => {
                    tracing::warn!(%error, "the key of an encrypted file could not be read");
                    return None;
                }
            },
        };
        Some(key).filter(|key| !key.expose_secret().is_empty())
    }
}

impl fmt::Debug for FileKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match &self.0 {
            Source::Given(_) => "FileKey(given)",
            Source::Stored { .. } => "FileKey(stored)",
        })
    }
}

/// Equal when both open the same files: one key, or one connection's.
impl PartialEq for FileKey {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Source::Given(key), Source::Given(other)) => key.expose_secret() == other.expose_secret(),
            (Source::Stored { connection, .. }, Source::Stored { connection: other, .. }) => connection == other,
            _ => false,
        }
    }
}

impl Eq for FileKey {}
