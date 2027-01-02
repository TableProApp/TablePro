use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::AuthMode;
use tablepro_core::credentials::{SecretKind, SecretLookup, SecretVault};
use tablepro_session::runtime::Tasks;
use tablepro_storage::{ConnectionStore, SavedConnection, SecretOwner, english_secret_label};
use uuid::Uuid;

use super::form::opens_file;
use super::{ConnectionLibrary, ConnectionRecord, LibraryWrites, secret_error};
use crate::drivers::AuthModeTag;
use crate::error::CoreError;
use crate::host::{SecretDeleter, SecretDeletionTag};
use crate::runtime::on_runtime;

// A kind as the vault held it before a save, None for no value or one that could not be read.
type HeldValue = (SecretKind, Option<SecretString>);

// An edit, a delete or a secret saved since the connect read the record wins: what it typed may unlock nothing now.
pub(crate) async fn keep_proved_secrets(
    store: &ConnectionStore,
    vault: &Arc<dyn SecretVault>,
    writes: &LibraryWrites,
    tasks: &Tasks,
    proved: &SavedConnection,
    typed: Vec<(SecretKind, SecretString)>,
    replaces_stored: bool,
) {
    if typed.is_empty() {
        return;
    }
    let _held = writes.lock().await;
    let reader = store.clone();
    let id = proved.id;
    let current = match tasks.spawn_blocking_task(move || reader.list_blocking()).await {
        Ok(Ok(list)) => list.connections.iter().find(|saved| saved.id == id).cloned(),
        Ok(Err(error)) => {
            tracing::warn!(%error, "could not read the connection to keep the secret its connect logged in with");
            return;
        }
        Err(failure) => {
            tracing::warn!(%failure, "could not read the connection to keep the secret its connect logged in with");
            return;
        }
    };
    let Some(current) = current.filter(|current| current.connects_like(proved)) else {
        return;
    };
    let mut kept = false;
    for (kind, secret) in typed {
        // The connect asked for it because none was stored, so one stored now came from a save since. Only one key opens
        // a file, and an SSH server refused what was stored before it took an answer, so both replace it. A token is asked
        // for again only once the stored one was turned down.
        let is_token = kind == SecretKind::DatabasePassword && proved.login_mode() == AuthMode::EntraToken;
        if !replaces_stored && !is_token && !matches!(vault.load(id, kind).await, Ok(SecretLookup::NotStored)) {
            continue;
        }
        let target = current.secret_target(kind);
        match vault
            .store(id, kind, &secret, &english_secret_label(kind, &target))
            .await
        {
            Ok(()) => kept = true,
            Err(error) => tracing::warn!(%error, "could not keep the secret a connect logged in with"),
        }
    }
    if kept {
        store.secrets_changed([id]);
    }
}

pub(crate) fn deleting(deleter: Arc<dyn SecretDeleter>) -> impl FnMut(SecretOwner) -> bool + Send + 'static {
    move |owner| match deleter.delete_secrets(owner) {
        // Secrets another app keeps are that app's to delete, so the list lets them go too.
        Ok(SecretDeletionTag::Deleted | SecretDeletionTag::NotOwned) => true,
        Err(error) => {
            tracing::warn!(%error, kind = ?owner.kind, "kept a removed record's secrets for the next library write");
            false
        }
    }
}

impl ConnectionLibrary {
    pub(crate) async fn delete_secrets(&self, ids: Vec<Uuid>) -> Result<(), CoreError> {
        let vault = self.secrets.clone();
        on_runtime(&self.tasks, async move {
            for id in ids {
                vault.delete_connection(id).await.map_err(secret_error)?;
            }
            Ok(())
        })
        .await
    }

    // A library write calls it while it holds the store's lock, on the blocking thread the write runs on.
    pub(crate) fn secret_deleter(&self) -> impl FnMut(SecretOwner) -> bool + Send + 'static {
        deleting(self.deleter.clone())
    }

    // A secret the store cannot read stops the copy, which would otherwise fail to connect for no reason it shows.
    pub(super) async fn copy_secrets(&self, source: &SavedConnection, copy: &SavedConnection) -> Result<(), CoreError> {
        let vault = self.secrets.clone();
        let (from, to) = (source.id, copy.clone());
        on_runtime(&self.tasks, async move {
            for kind in SecretKind::ALL {
                if let SecretLookup::Found(secret) = vault.load(from, kind).await.map_err(secret_error)? {
                    let label = english_secret_label(kind, &to.secret_target(kind));
                    vault.store(to.id, kind, &secret, &label).await.map_err(secret_error)?;
                }
            }
            Ok(())
        })
        .await
    }

    pub(super) async fn forget_secrets(&self, id: Uuid) {
        if let Err(error) = self.delete_secrets(vec![id]).await {
            tracing::warn!(
                code = error.code(),
                "the secrets of a copy that was not saved are still in the store"
            );
        }
    }

    // A value that cannot be read counts as none, so putting it back removes the new one rather than keep it.
    pub(super) async fn held_values(&self, id: Uuid, kinds: Vec<SecretKind>) -> Result<Vec<HeldValue>, CoreError> {
        let vault = self.secrets.clone();
        on_runtime(&self.tasks, async move {
            let mut held = Vec::new();
            for kind in kinds {
                held.push((kind, vault.load(id, kind).await.ok().and_then(SecretLookup::found)));
            }
            Ok(held)
        })
        .await
    }

    // A server's password would become the key of a new file or go out as an access token, and a key or a token would go
    // to a server as its password, so the other kind starts with none. Gone before the record changes, so no moment
    // pairs the two.
    pub(super) async fn drop_password_of_other_kind(
        &self,
        id: Uuid,
        record: &ConnectionRecord,
    ) -> Result<Option<(SavedConnection, SecretString)>, CoreError> {
        let stored = self
            .blocking(move |store| {
                let list = store.list_blocking()?;
                Ok(list.connections.iter().find(|saved| saved.id == id).cloned())
            })
            .await?;
        let changes_kind = |stored: &SavedConnection| {
            opens_file(&stored.driver_id) != opens_file(&record.driver_id)
                || (stored.login_mode() == AuthMode::EntraToken) != (record.auth_mode == AuthModeTag::EntraToken)
        };
        let Some(stored) = stored.filter(changes_kind) else {
            return Ok(None);
        };
        let vault = self.secrets.clone();
        let password = on_runtime(&self.tasks, async move {
            // One that cannot be read must not stay either; only putting it back is lost.
            let held = vault.load(id, SecretKind::DatabasePassword).await.ok();
            vault
                .delete_kind(id, SecretKind::DatabasePassword)
                .await
                .map_err(secret_error)?;
            Ok(held.and_then(SecretLookup::found))
        })
        .await?;
        Ok(password.map(|password| (stored, password)))
    }

    pub(super) async fn return_password(&self, entry: SavedConnection, password: SecretString) {
        let id = entry.id;
        let vault = self.secrets.clone();
        let returned = on_runtime(&self.tasks, async move {
            let kind = SecretKind::DatabasePassword;
            let label = english_secret_label(kind, &entry.secret_target(kind));
            vault
                .store(entry.id, kind, &password, &label)
                .await
                .map_err(secret_error)
        })
        .await;
        if let Err(error) = returned {
            tracing::warn!(
                code = error.code(),
                "could not put back the password of a connection whose edit was refused"
            );
        }
        self.store.secrets_changed([id]);
    }

    // Stops at the first refusal. The kinds tried end with the refused one, which a failed call may still have written.
    pub(super) async fn store_secrets(
        &self,
        saved: &SavedConnection,
        typed: Vec<(SecretKind, SecretString)>,
    ) -> Result<Option<(CoreError, Vec<SecretKind>)>, CoreError> {
        if typed.is_empty() {
            return Ok(None);
        }
        let vault = self.secrets.clone();
        let stored = saved.clone();
        let refused = on_runtime(&self.tasks, async move {
            let mut tried = Vec::new();
            for (kind, secret) in typed {
                tried.push(kind);
                let label = english_secret_label(kind, &stored.secret_target(kind));
                if let Err(error) = vault.store(stored.id, kind, &secret, &label).await {
                    return Ok(Some((secret_error(error), tried)));
                }
            }
            Ok(None)
        })
        .await?;
        self.store.secrets_changed([saved.id]);
        Ok(refused)
    }

    // So a second Save does not add the connection twice; it stays only to name a secret known to be held.
    pub(super) async fn take_back(&self, id: Uuid, wrote_one: bool) {
        if let Err(error) = self.delete_secrets(vec![id]).await {
            tracing::warn!(
                code = error.code(),
                "could not remove the secrets of a new connection whose save was refused"
            );
            if wrote_one {
                return;
            }
        }
        if let Err(error) = self.blocking(move |store| Ok(store.remove_blocking(id)?)).await {
            tracing::warn!(
                code = error.code(),
                "could not remove a new connection whose secrets were refused"
            );
        }
    }

    // Secrets are filed by id alone, so an edit left half done would send one host's password to another.
    pub(super) async fn put_back(&self, before: SavedConnection, previous: Vec<HeldValue>, tried: Vec<SecretKind>) {
        let vault = self.secrets.clone();
        let entry = before.clone();
        let restored = on_runtime(&self.tasks, async move {
            for (kind, value) in previous.into_iter().filter(|(kind, _)| tried.contains(kind)) {
                let put = match value {
                    Some(value) => {
                        let label = english_secret_label(kind, &entry.secret_target(kind));
                        vault.store(entry.id, kind, &value, &label).await
                    }
                    None => vault.delete_kind(entry.id, kind).await,
                };
                if let Err(error) = put {
                    tracing::warn!(
                        code = error.code(),
                        "could not put back a secret of a connection whose edit was refused"
                    );
                }
            }
            Ok(())
        })
        .await;
        if let Err(error) = restored {
            tracing::warn!(
                code = error.code(),
                "could not put back the secrets of a connection whose edit was refused"
            );
        }
        let id = before.id;
        self.store.secrets_changed([id]);
        if let Err(error) = self
            .blocking(move |store| Ok(store.update_blocking(id, |saved| *saved = before)?))
            .await
        {
            tracing::warn!(
                code = error.code(),
                "could not put back a connection whose edit was refused"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tablepro_core::credentials::SecretError;
    use tablepro_storage::{ChangeJournal, JournalEntry, RecordKind, RecordRef, StoragePaths};
    use tablepro_test_support::FakeSecretVault;

    use super::super::form::blank;
    use super::super::{ConnectionRecord, ConnectionSecrets};
    use super::*;
    use crate::host::SecretDeleter;

    struct NoItems;

    impl SecretDeleter for NoItems {
        fn delete_secrets(&self, _: SecretOwner) -> Result<SecretDeletionTag, SecretError> {
            Ok(SecretDeletionTag::NotOwned)
        }
    }

    #[derive(Default)]
    struct Heard(Mutex<Vec<JournalEntry>>);

    impl Heard {
        fn take(&self) -> Vec<JournalEntry> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl ChangeJournal for Heard {
        fn changed(&self, entries: &[JournalEntry]) {
            self.0.lock().unwrap().extend_from_slice(entries);
        }
    }

    // An envelope goes up with the pass its connection's change asks for, and a password alone changes no record.
    #[tokio::test]
    async fn a_password_saved_or_kept_alone_tells_sync_its_connection_changed() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConnectionStore::new(&StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro"));
        let vault: Arc<dyn SecretVault> = Arc::new(FakeSecretVault::new());
        let writes = LibraryWrites::default();
        let tasks = crate::runtime::tasks().unwrap();
        let library = ConnectionLibrary::new(
            store.clone(),
            vault.clone(),
            Arc::new(NoItems),
            tasks.clone(),
            writes.clone(),
        );
        let mut entry = blank(Uuid::new_v4());
        entry.name = "shop".to_owned();
        entry.driver_id = "postgres".to_owned();
        entry.host = "db.internal".to_owned();
        entry.port = 5432;
        store.upsert_blocking(entry.clone()).unwrap();
        let record = ConnectionRecord::from(&entry);
        library
            .save(record.clone(), ConnectionSecrets::default())
            .await
            .unwrap();
        let proved = store.list_blocking().unwrap().connections[0].clone();
        let heard = Arc::new(Heard::default());
        store.set_journal(Some(heard.clone()));
        let changed = [JournalEntry::new(RecordKind::Connection).wrote([RecordRef::Id(entry.id)])];

        library
            .save(record.clone(), ConnectionSecrets::default())
            .await
            .unwrap();
        let untouched = heard.take();
        let password = ConnectionSecrets {
            database_password: Some(SecretString::from("rotated")),
            ..ConnectionSecrets::default()
        };
        library.save(record, password).await.unwrap();
        let saved = heard.take();
        let typed = || vec![(SecretKind::DatabasePassword, SecretString::from("typed"))];
        keep_proved_secrets(&store, &vault, &writes, &tasks, &proved, typed(), false).await;
        let already_stored = heard.take();
        keep_proved_secrets(&store, &vault, &writes, &tasks, &proved, typed(), true).await;
        let kept = heard.take();

        assert_eq!((untouched, already_stored), (Vec::new(), Vec::new()));
        assert_eq!((saved, kept), (changed.to_vec(), changed.to_vec()));
    }
}
