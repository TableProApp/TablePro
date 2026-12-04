// The app's side of the device's secrets (core ADR 0044, Secrets; 0056, Envelopes and history): the kinds the app
// keeps itself, which the core's `CoreSecrets` reaches through these calls, and this Core's own secret store for the
// rest.

use std::sync::Arc;

use async_trait::async_trait;
use secrecy::SecretString;
use tablepro_core::credentials::SecretVault;
use tablepro_records::Kind;
use tablepro_records::envelope::SecretKind;
use tablepro_session::runtime::Tasks;
use tablepro_storage::ConnectionStore;
use tablepro_sync::api::AdapterError;
use tablepro_sync::api::secrets::SecretRef;
use tablepro_sync_host::secrets::{CoreSecrets, KeptSecrets, store_error, unkept};

use crate::host::HostSecretError;
use crate::library::LibraryWrites;

// The secrets of synced records as TablePro Sync reads and lands them, named as ADR 0056's envelope table names them.
// A pulled secret is kept on this device only, never in iCloud Keychain (ADR 0044, iCloud Keychain), whatever the
// app's own password sync switch says at that moment. Each call may block, so the core makes it on a blocking thread.
#[uniffi::export(callback_interface)]
pub trait HostSyncedSecrets: Send + Sync {
    // The secret kinds of `parent` the app keeps here, as `ssh_password` or `password`; asked once as sync opens. A
    // kind named here goes through these calls, a connection's password, SSH password and key passphrase included;
    // those three go through `HostSecrets` only when the app leaves them out.
    fn kinds(&self, parent: SyncedSecretParentTag) -> Vec<String>;

    fn load(&self, secret: SyncedSecretRef) -> Result<Option<SecretString>, HostSecretError>;

    fn store(&self, secret: SyncedSecretRef, value: SecretString) -> Result<(), HostSecretError>;

    // Deleting a secret that is not there succeeds.
    fn delete(&self, secret: SyncedSecretRef) -> Result<(), HostSecretError>;

    // How many times the app has written or removed this item, through `store` and `delete` and its own saves alike,
    // never going back, or None when it does not count. A secret saved and cleared again between two of the core's
    // reads reads the same, while its count moved (core ADR 0121).
    fn writes(&self, secret: SyncedSecretRef) -> Result<Option<u64>, HostSecretError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum SyncedSecretParentTag {
    Connection,
    SshProfile,
    CredentialProfile,
}

// `parent_id` is the record's upper-case UUID text, `kind` the envelope table's name for the secret.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct SyncedSecretRef {
    pub parent: SyncedSecretParentTag,
    pub parent_id: String,
    pub kind: String,
}

const PARENTS: [(Kind, SyncedSecretParentTag); 3] = [
    (Kind::Connection, SyncedSecretParentTag::Connection),
    (Kind::SshProfile, SyncedSecretParentTag::SshProfile),
    (Kind::CredentialProfile, SyncedSecretParentTag::CredentialProfile),
];

fn tag_of(parent: Kind) -> Option<SyncedSecretParentTag> {
    PARENTS.iter().find(|(kind, _)| *kind == parent).map(|(_, tag)| *tag)
}

fn reference(secret: &SecretRef) -> Option<SyncedSecretRef> {
    Some(SyncedSecretRef {
        parent: tag_of(secret.parent)?,
        parent_id: tablepro_records::record_id::uuid_id(secret.parent_id),
        kind: secret.secret.to_string(),
    })
}

// The app's calls under the core's trait, each on a blocking thread.
struct HostKept {
    host: Arc<dyn HostSyncedSecrets>,
    tasks: Tasks,
}

impl HostKept {
    async fn on_host<T: Send + 'static>(
        &self,
        call: impl FnOnce() -> Result<T, HostSecretError> + Send + 'static,
    ) -> Result<T, AdapterError> {
        self.tasks
            .spawn_blocking_task(call)
            .await
            .map_err(store_error)?
            .map_err(store_error)
    }

    fn named(&self, secret: &SecretRef) -> Result<(Arc<dyn HostSyncedSecrets>, SyncedSecretRef), AdapterError> {
        Ok((Arc::clone(&self.host), reference(secret).ok_or_else(unkept)?))
    }
}

#[async_trait]
impl KeptSecrets for HostKept {
    fn kinds(&self, parent: Kind) -> Vec<SecretKind> {
        let Some(tag) = tag_of(parent) else {
            return Vec::new();
        };
        self.host
            .kinds(tag)
            .iter()
            .filter_map(|name| SecretKind::parse(parent, name))
            .collect()
    }

    async fn load(&self, secret: &SecretRef) -> Result<Option<SecretString>, AdapterError> {
        let (host, named) = self.named(secret)?;
        self.on_host(move || host.load(named)).await
    }

    async fn store(&self, secret: &SecretRef, value: &SecretString) -> Result<(), AdapterError> {
        let ((host, named), value) = (self.named(secret)?, value.clone());
        self.on_host(move || host.store(named, value)).await
    }

    async fn delete(&self, secret: &SecretRef) -> Result<(), AdapterError> {
        let (host, named) = self.named(secret)?;
        self.on_host(move || host.delete(named)).await
    }

    async fn writes(&self, secret: &SecretRef) -> Result<Option<u64>, AdapterError> {
        let (host, named) = self.named(secret)?;
        self.on_host(move || host.writes(named)).await
    }
}

// The device's secrets over this Core's vault, and over the app for the kinds `host` names.
pub(crate) fn core_secrets(
    vault: Arc<dyn SecretVault>,
    store: ConnectionStore,
    writes: LibraryWrites,
    host: Option<Arc<dyn HostSyncedSecrets>>,
    tasks: Tasks,
) -> CoreSecrets {
    let host = host.map(|host| {
        Arc::new(HostKept {
            host,
            tasks: tasks.clone(),
        }) as Arc<dyn KeptSecrets>
    });
    CoreSecrets::new(vault, store, writes, host, tasks)
}

#[cfg(test)]
#[path = "secrets_tests.rs"]
mod tests;
