use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use oo7::AsAttributes;
use tokio::sync::{Mutex, MutexGuard};

use super::portal;

// Boxed: oo7::Error is large enough that clippy refuses it as an Err variant.
pub(super) type Result<T> = std::result::Result<T, Box<oo7::Error>>;

pub(super) struct Backend {
    keyring: oo7::Keyring,
    // Only the sandbox's file keyring, which every write rewrites whole from memory.
    pub(super) file: Option<FileWrites>,
}

#[derive(Default)]
pub(super) struct FileWrites {
    // A relabel rewrites the item with the secret it read, so a store landing in between would be undone.
    // The file is local, so holding this never waits on the user.
    pub(super) turn: Mutex<()>,
    // oo7 0.7's create_item drops the replaced item from memory when the file write fails, and the next
    // write of any item would then delete it from disk.
    stale: AtomicBool,
}

impl Backend {
    pub(super) async fn open() -> Result<Self> {
        if !oo7::ashpd::is_sandboxed() {
            return Ok(Self {
                keyring: oo7::Keyring::host().await?,
                file: None,
            });
        }
        // Not oo7's Keyring::new: without the portal it falls back to the host Secret Service, which the
        // sandbox cannot reach, and it reads the key with no time limit.
        let secret = portal::retrieve_secret()
            .await
            .map_err(|error| Box::new(oo7::file::Error::from(error).into()))?;
        // The same file and key oo7's Keyring::new opens, so the passwords earlier builds saved still read.
        let path = oo7::file::api::Keyring::default_path().map_err(|error| Box::new(error.into()))?;
        Self::open_file(path, secret).await
    }

    pub(super) async fn open_file(path: impl AsRef<Path>, secret: oo7::Secret) -> Result<Self> {
        Ok(Self {
            keyring: oo7::Keyring::sandboxed_with_path(path, secret).await?,
            file: Some(FileWrites::default()),
        })
    }

    pub(super) fn is_stale(&self) -> bool {
        self.file
            .as_ref()
            .is_some_and(|file| file.stale.load(Ordering::Acquire))
    }

    // Unlocking before the read is what turns a silent empty result into a prompt the user can answer.
    pub(super) async fn unlock(&self) -> Result<()> {
        if self.keyring.is_locked().await? {
            self.keyring.unlock().await?;
        }
        Ok(())
    }

    pub(super) async fn find_secret(&self, attributes: &impl AsAttributes) -> Result<Option<oo7::Secret>> {
        let _turn = self.take_turn().await?;
        let Some(item) = self.keyring.search_items(attributes).await?.into_iter().next() else {
            return Ok(None);
        };
        // An item can be locked even when the collection is not.
        if item.is_locked().await? {
            item.unlock().await?;
        }
        Ok(Some(item.secret().await?))
    }

    pub(super) async fn store(&self, label: &str, attributes: &impl AsAttributes, secret: oo7::Secret) -> Result<()> {
        self.write(async |keyring| {
            keyring.create_item(label, attributes, secret, true).await?;
            Ok(())
        })
        .await
    }

    pub(super) async fn relabel(&self, attributes: &impl AsAttributes, label: &str) -> Result<()> {
        self.write(async |keyring| {
            for item in keyring.search_items(attributes).await? {
                item.set_label(label).await?;
            }
            Ok(())
        })
        .await
    }

    pub(super) async fn delete(&self, attributes: &impl AsAttributes) -> Result<()> {
        self.write(async |keyring| Ok(keyring.delete(attributes).await?)).await
    }

    async fn write(&self, operation: impl AsyncFnOnce(&oo7::Keyring) -> Result<()>) -> Result<()> {
        let _turn = self.take_turn().await?;
        let result = operation(&self.keyring).await;
        if result.is_err()
            && let Some(file) = &self.file
        {
            file.stale.store(true, Ordering::Release);
        }
        result
    }

    // Reads take turns too. One queued behind a write that fails would find memory without the item the
    // write replaced, while the disk still holds its password.
    async fn take_turn(&self) -> Result<Option<MutexGuard<'_, ()>>> {
        let Some(file) = &self.file else {
            return Ok(None);
        };
        let turn = file.turn.lock().await;
        if file.stale.load(Ordering::Acquire) {
            // The store reopens the keyring for the next call.
            let error = std::io::Error::other("an earlier write to the keyring file failed");
            return Err(Box::new(oo7::file::Error::Io(error).into()));
        }
        Ok(Some(turn))
    }
}
