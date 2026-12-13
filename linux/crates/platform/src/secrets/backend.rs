use oo7::AsAttributes;
use tokio::sync::Mutex;

pub(super) type Result<T> = std::result::Result<T, Box<oo7::Error>>;

pub(super) struct Backend {
    keyring: oo7::Keyring,
    // A file item relabel rewrites the secret it read. A store or delete in between would be undone.
    pub(super) writes: Mutex<()>,
}

impl Backend {
    fn new(keyring: oo7::Keyring) -> Self {
        Self {
            keyring,
            writes: Mutex::new(()),
        }
    }

    pub(super) async fn open() -> Result<Self> {
        // Keeping the portal request inline exceeds the compiler's layout depth in callers.
        Ok(Self::new(Box::pin(oo7::Keyring::new()).await?))
    }

    #[cfg(test)]
    pub(super) async fn open_file(path: impl AsRef<std::path::Path>, secret: oo7::Secret) -> Result<Self> {
        Ok(Self::new(oo7::Keyring::sandboxed_with_path(path, secret).await?))
    }

    // Unlocking before the read is what turns a silent empty result into a prompt the user can answer.
    pub(super) async fn unlock(&self) -> Result<()> {
        if self.keyring.is_locked().await? {
            self.keyring.unlock().await?;
        }
        Ok(())
    }

    pub(super) async fn find_secret(&self, attributes: &impl AsAttributes) -> Result<Option<oo7::Secret>> {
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
        let _writing = self.writes.lock().await;
        Ok(self.keyring.create_item(label, attributes, secret, true).await?)
    }

    pub(super) async fn relabel(&self, attributes: &impl AsAttributes, label: &str) -> Result<()> {
        let _writing = self.writes.lock().await;
        for item in self.keyring.search_items(attributes).await? {
            item.set_label(label).await?;
        }
        Ok(())
    }

    pub(super) async fn delete(&self, attributes: &impl AsAttributes) -> Result<()> {
        let _writing = self.writes.lock().await;
        Ok(self.keyring.delete(attributes).await?)
    }
}
