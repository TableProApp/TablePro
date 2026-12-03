// The device's secrets as TablePro Sync seals and writes them (core ADR 0044, Secrets; 0056, Envelopes and history):
// each kind the app names through the app, which writes a pulled one as this device's own item, and a connection's
// password, SSH password and key passphrase it does not name through the host's own secret store.

use std::sync::Arc;

use async_trait::async_trait;
use secrecy::SecretString;
use tablepro_core::credentials::{SecretError, SecretKind as StoredKind, SecretLookup, SecretVault};
use tablepro_records::Kind;
use tablepro_records::envelope::SecretKind;
use tablepro_session::runtime::Tasks;
use tablepro_storage::{ConnectionStore, english_secret_label};
use tablepro_sync::api::AdapterError;
use tablepro_sync::api::secrets::{DeviceSecrets, SecretRef};

// The secrets of synced records the app keeps itself, named as ADR 0056's envelope table names them. A pulled secret
// is kept on this device only, never in iCloud Keychain (ADR 0044, iCloud Keychain), whatever the app's own password
// sync switch says at that moment.
#[async_trait]
pub trait KeptSecrets: Send + Sync {
    // The secret kinds of `parent` the app keeps here; asked once as sync opens. A kind named here goes through these
    // calls, a connection's password, SSH password and key passphrase included; those three go through the host's
    // vault only when the app leaves them out.
    fn kinds(&self, parent: Kind) -> Vec<SecretKind>;

    async fn load(&self, secret: &SecretRef) -> Result<Option<SecretString>, AdapterError>;

    async fn store(&self, secret: &SecretRef, value: &SecretString) -> Result<(), AdapterError>;

    // Deleting a secret that is not there succeeds.
    async fn delete(&self, secret: &SecretRef) -> Result<(), AdapterError>;

    // As `DeviceSecrets::writes`: every write or removal of the item, the app's own included, never going back.
    async fn writes(&self, secret: &SecretRef) -> Result<Option<u64>, AdapterError> {
        let _ = secret;
        Ok(None)
    }
}

// The parents whose secrets the app may keep itself.
const PARENTS: [Kind; 3] = [Kind::Connection, Kind::SshProfile, Kind::CredentialProfile];

// The connection secrets the host's own store keeps.
fn stored_kind(parent: Kind, secret: &SecretKind) -> Option<StoredKind> {
    match (parent, secret) {
        (Kind::Connection, SecretKind::Password) => Some(StoredKind::DatabasePassword),
        (Kind::Connection, SecretKind::SshPassword) => Some(StoredKind::SshPassword),
        (Kind::Connection, SecretKind::SshKeyPassphrase) => Some(StoredKind::SshPassphrase),
        _ => None,
    }
}

const STORE: &str = "secrets";

pub fn store_error(error: impl std::fmt::Display) -> AdapterError {
    AdapterError::Store {
        store: STORE.to_owned(),
        detail: error.to_string(),
    }
}

pub fn unkept() -> AdapterError {
    store_error("a secret this device does not keep")
}

fn secret_error(error: &SecretError) -> AdapterError {
    AdapterError::Store {
        store: STORE.to_owned(),
        detail: error.to_string(),
    }
}

// The app's secrets with the kinds it said it keeps.
struct HostKept {
    host: Arc<dyn KeptSecrets>,
    kinds: Vec<(Kind, Vec<SecretKind>)>,
}

impl HostKept {
    fn new(host: Arc<dyn KeptSecrets>) -> Self {
        let kinds = PARENTS
            .iter()
            .map(|parent| {
                // A kind named twice would list its envelope twice, and the server refuses a push that names a
                // record twice.
                let mut kinds: Vec<SecretKind> = Vec::new();
                for secret in host.kinds(*parent) {
                    if !kinds.contains(&secret) {
                        kinds.push(secret);
                    }
                }
                (*parent, kinds)
            })
            .collect();
        Self { host, kinds }
    }

    fn keeps(&self, parent: Kind, secret: &SecretKind) -> bool {
        self.kinds
            .iter()
            .any(|(kind, kinds)| *kind == parent && kinds.contains(secret))
    }
}

pub struct CoreSecrets {
    vault: Arc<dyn SecretVault>,
    store: ConnectionStore,
    // The lock a library write holds while it saves a record and its secrets, which `hold` takes.
    writes: Arc<tokio::sync::Mutex<()>>,
    host: Option<HostKept>,
    tasks: Tasks,
}

impl CoreSecrets {
    pub fn new(
        vault: Arc<dyn SecretVault>,
        store: ConnectionStore,
        writes: Arc<tokio::sync::Mutex<()>>,
        host: Option<Arc<dyn KeptSecrets>>,
        tasks: Tasks,
    ) -> Self {
        Self {
            vault,
            store,
            writes,
            host: host.map(HostKept::new),
            tasks,
        }
    }

    // The app's calls for a kind it named.
    fn host_for(&self, secret: &SecretRef) -> Option<Arc<dyn KeptSecrets>> {
        match &self.host {
            Some(kept) if kept.keeps(secret.parent, &secret.secret) => Some(Arc::clone(&kept.host)),
            _ => None,
        }
    }

    // The label the library gives the same item, so a pulled password reads in the store as one saved here does.
    async fn label(&self, secret: &SecretRef, kind: StoredKind) -> Result<String, AdapterError> {
        let store = self.store.clone();
        let id = secret.parent_id;
        let list = self
            .tasks
            .spawn_blocking_task(move || store.list_blocking())
            .await
            .map_err(store_error)?
            .map_err(store_error)?;
        let target = list
            .connections
            .iter()
            .find(|saved| saved.id == id)
            .map(|saved| saved.secret_target(kind))
            .unwrap_or_default();
        Ok(english_secret_label(kind, &target))
    }
}

#[async_trait]
impl DeviceSecrets for CoreSecrets {
    fn kinds(&self, parent: Kind) -> Vec<SecretKind> {
        let mut kinds: Vec<SecretKind> = self
            .host
            .iter()
            .flat_map(|kept| kept.kinds.iter())
            .filter(|(kind, _)| *kind == parent)
            .flat_map(|(_, kinds)| kinds.iter().cloned())
            .collect();
        if parent == Kind::Connection {
            for secret in [
                SecretKind::Password,
                SecretKind::SshPassword,
                SecretKind::SshKeyPassphrase,
            ] {
                if !kinds.contains(&secret) {
                    kinds.push(secret);
                }
            }
        }
        kinds
    }

    async fn hold(&self) -> Box<dyn Send> {
        Box::new(Arc::clone(&self.writes).lock_owned().await)
    }

    async fn load(&self, secret: &SecretRef) -> Result<Option<SecretString>, AdapterError> {
        if let Some(host) = self.host_for(secret) {
            return host.load(secret).await;
        }
        if let Some(kind) = stored_kind(secret.parent, &secret.secret) {
            return match self.vault.load(secret.parent_id, kind).await {
                Ok(SecretLookup::Found(value)) => Ok(Some(value)),
                Ok(SecretLookup::NotStored) => Ok(None),
                Err(error) => Err(secret_error(&error)),
            };
        }
        Err(unkept())
    }

    async fn store(&self, secret: &SecretRef, value: &SecretString) -> Result<(), AdapterError> {
        if let Some(host) = self.host_for(secret) {
            return host.store(secret, value).await;
        }
        if let Some(kind) = stored_kind(secret.parent, &secret.secret) {
            let label = self.label(secret, kind).await?;
            return self
                .vault
                .store(secret.parent_id, kind, value, &label)
                .await
                .map_err(|error| secret_error(&error));
        }
        Err(unkept())
    }

    async fn delete(&self, secret: &SecretRef) -> Result<(), AdapterError> {
        if let Some(host) = self.host_for(secret) {
            return host.delete(secret).await;
        }
        if let Some(kind) = stored_kind(secret.parent, &secret.secret) {
            return self
                .vault
                .delete_kind(secret.parent_id, kind)
                .await
                .map_err(|error| secret_error(&error));
        }
        Err(unkept())
    }

    // The host's vault counts no writes, so a mark over one of its secrets reads only what it holds.
    async fn writes(&self, secret: &SecretRef) -> Result<Option<u64>, AdapterError> {
        match self.host_for(secret) {
            Some(host) => host.writes(secret).await,
            None => Ok(None),
        }
    }
}
