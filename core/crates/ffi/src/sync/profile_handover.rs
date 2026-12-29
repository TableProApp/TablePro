// A profile deletion a sync pull wrote, handed to the connections still linked to it where the Core keeps the profiles'
// secrets itself (core ADR 0111), as the Mac's `ConnectionStorage.handOverPulledProfileDeletions` does. The store plans
// each handover and writes it only if the file did not change since; this side moves the secrets in between.

use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::credentials::{SecretError, SecretKind as StoredKind, SecretLookup, SecretVault};
use tablepro_session::runtime::{TaskFailure, Tasks};
use tablepro_storage::{
    ConnectionListSnapshot, ConnectionStore, CredentialPassword, CredentialProfile, HandedProfile,
    PulledProfileDeletion, StorageError, english_secret_label,
};
use tokio::sync::watch;
use tokio_util::task::AbortOnDropHandle;
use uuid::Uuid;

use super::secrets::{HostSyncedSecrets, SyncedSecretParentTag, SyncedSecretRef};
use crate::host::HostSecretError;
use crate::library::LibraryWrites;

#[derive(Clone)]
pub(crate) struct ProfileHandover {
    vault: Arc<dyn SecretVault>,
    store: ConnectionStore,
    writes: LibraryWrites,
    profiles: Arc<dyn HostSyncedSecrets>,
    tasks: Tasks,
}

// A connection's secret as it was before a copy replaced it.
struct Replaced {
    connection: Uuid,
    kind: StoredKind,
    label: String,
    before: Option<SecretString>,
}

// The code of the step that failed, for the log.
struct Stopped(&'static str);

impl From<SecretError> for Stopped {
    fn from(error: SecretError) -> Self {
        Self(error.code())
    }
}

impl From<HostSecretError> for Stopped {
    fn from(error: HostSecretError) -> Self {
        Self(SecretError::from(error).code())
    }
}

impl From<StorageError> for Stopped {
    fn from(error: StorageError) -> Self {
        Self(error.code())
    }
}

impl From<TaskFailure> for Stopped {
    fn from(error: TaskFailure) -> Self {
        Self(if error.is_panic() {
            "task.panicked"
        } else {
            "task.aborted"
        })
    }
}

impl ProfileHandover {
    pub(crate) fn new(
        vault: Arc<dyn SecretVault>,
        store: ConnectionStore,
        writes: LibraryWrites,
        profiles: Arc<dyn HostSyncedSecrets>,
        tasks: Tasks,
    ) -> Self {
        Self {
            vault,
            store,
            writes,
            profiles,
            tasks,
        }
    }

    // The store keeps the deletions from before the engines start; ends when the handle drops, with the service.
    pub(crate) fn start(self) -> AbortOnDropHandle<()> {
        self.store.keep_pulled_profile_deletions();
        let changes = self.store.subscribe();
        let tasks = self.tasks.clone();
        tasks.spawn_owned(self.run(changes))
    }

    // Each store write may bring a deletion, or let one that waited go through. A handover runs as a task of its own,
    // so one under way finishes, or puts back what it copied, even when the service drops.
    async fn run(self, mut changes: watch::Receiver<ConnectionListSnapshot>) {
        loop {
            if self.store.has_pulled_profile_deletions() {
                let handover = self.clone();
                if let Err(error) = self.tasks.spawn_task(async move { handover.settle().await }).await {
                    tracing::warn!(code = Stopped::from(error).0, "a deleted profile's handover stopped");
                }
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    // The library's lock keeps a save or a pulled secret from landing between the plan and the finish; a pull's store
    // write does not take it, and the finish refuses a file that changed.
    async fn settle(&self) {
        let _held = Arc::clone(&self.writes).lock_owned().await;
        let mut replaced = Vec::new();
        if let Err(Stopped(code)) = self.hand_over(&mut replaced).await {
            tracing::warn!(code, "a deleted profile waits for the next library write");
            self.put_back(replaced).await;
        }
    }

    async fn hand_over(&self, replaced: &mut Vec<Replaced>) -> Result<(), Stopped> {
        let store = self.store.clone();
        let Some(mut plan) = self
            .tasks
            .spawn_blocking_task(move || store.plan_profile_handover_blocking())
            .await??
        else {
            return Ok(());
        };
        let mut handed = Vec::with_capacity(plan.profiles.len());
        for profile in plan.profiles {
            let mut copied = Vec::new();
            match self.copy(&profile, &mut copied).await {
                Ok(()) => {
                    replaced.extend(copied);
                    handed.push(profile);
                }
                Err(Stopped(code)) => {
                    tracing::warn!(code, "a deleted profile's secrets stay until the next library write");
                    self.put_back(copied).await;
                }
            }
        }
        plan.profiles = handed;
        let (store, profiles) = (self.store.clone(), Arc::clone(&self.profiles));
        let finished = self
            .tasks
            .spawn_blocking_task(move || {
                store.finish_profile_handover_blocking(plan, |profile| delete(profiles.as_ref(), profile))
            })
            .await??;
        if finished {
            replaced.clear();
            Ok(())
        } else {
            Err(Stopped("storage.library_changed"))
        }
    }

    // Each secret the connections take from the profile, and none where the profile holds none.
    async fn copy(&self, handed: &HandedProfile, replaced: &mut Vec<Replaced>) -> Result<(), Stopped> {
        if handed.connections.is_empty() {
            return Ok(());
        }
        let mut secrets = self.read(&handed.profile).await?;
        if asks(&handed.profile) {
            secrets.push((StoredKind::DatabasePassword, None));
        }
        for connection in &handed.connections {
            for (kind, secret) in &secrets {
                let label = english_secret_label(*kind, &connection.secret_target(*kind));
                let before = match self.vault.load(connection.id, *kind).await? {
                    SecretLookup::Found(before) => Some(before),
                    SecretLookup::NotStored => None,
                };
                replaced.push(Replaced {
                    connection: connection.id,
                    kind: *kind,
                    label: label.clone(),
                    before,
                });
                match secret {
                    Some(secret) => self.vault.store(connection.id, *kind, secret, &label).await?,
                    None => self.vault.delete_kind(connection.id, *kind).await?,
                }
            }
        }
        Ok(())
    }

    async fn read(&self, profile: &PulledProfileDeletion) -> Result<Vec<(StoredKind, Option<SecretString>)>, Stopped> {
        let (parent, id) = key(profile);
        let mut secrets = Vec::new();
        for kind in self.profiles.kinds(parent) {
            let Some(stored) = stored_kind(profile, &kind) else {
                continue;
            };
            let host = Arc::clone(&self.profiles);
            let named = reference(parent, id, kind);
            let secret = self.tasks.spawn_blocking_task(move || host.load(named)).await??;
            secrets.push((stored, secret));
        }
        Ok(secrets)
    }

    // Best effort: the connections stay linked either way.
    async fn put_back(&self, replaced: Vec<Replaced>) {
        let connections: Vec<Uuid> = replaced.iter().map(|entry| entry.connection).collect();
        for entry in replaced.into_iter().rev() {
            let put = match &entry.before {
                Some(before) => {
                    self.vault
                        .store(entry.connection, entry.kind, before, &entry.label)
                        .await
                }
                None => self.vault.delete_kind(entry.connection, entry.kind).await,
            };
            if let Err(error) = put {
                tracing::warn!(code = error.code(), "a connection's secret was not put back");
            }
        }
        self.store.secrets_changed(connections);
    }
}

// Every item the profile can hold, a kind no connection takes included. Called on a blocking thread.
fn delete(profiles: &dyn HostSyncedSecrets, profile: &PulledProfileDeletion) -> bool {
    let (parent, id) = key(profile);
    for kind in profiles.kinds(parent) {
        if let Err(error) = profiles.delete(reference(parent, id, kind)) {
            tracing::warn!(
                code = Stopped::from(error).0,
                "a deleted profile's items stay until the next library write"
            );
            return false;
        }
    }
    true
}

fn key(profile: &PulledProfileDeletion) -> (SyncedSecretParentTag, Uuid) {
    match profile {
        PulledProfileDeletion::Ssh(profile) => (SyncedSecretParentTag::SshProfile, profile.id),
        PulledProfileDeletion::Credential(profile) => (SyncedSecretParentTag::CredentialProfile, profile.id),
    }
}

// Where the connection's own store keeps the profile's secret of that name. A connection keeps no one-time code
// secret, and a password the profile does not keep as stored is never read.
fn stored_kind(profile: &PulledProfileDeletion, kind: &str) -> Option<StoredKind> {
    match (profile, kind) {
        (PulledProfileDeletion::Ssh(_), "ssh_password") => Some(StoredKind::SshPassword),
        (PulledProfileDeletion::Ssh(_), "ssh_key_passphrase") => Some(StoredKind::SshPassphrase),
        (PulledProfileDeletion::Credential(profile), "password") if profile.password == CredentialPassword::Stored => {
            Some(StoredKind::DatabasePassword)
        }
        _ => None,
    }
}

// A connection has no Ask or pgpass mode of its own, so a password it held from before the link would sign in where
// the profile asked.
fn asks(profile: &PulledProfileDeletion) -> bool {
    matches!(
        profile,
        PulledProfileDeletion::Credential(CredentialProfile {
            password: CredentialPassword::Prompt | CredentialPassword::Pgpass,
            ..
        })
    )
}

fn reference(parent: SyncedSecretParentTag, id: Uuid, kind: String) -> SyncedSecretRef {
    SyncedSecretRef {
        parent,
        parent_id: tablepro_records::record_id::uuid_id(id),
        kind,
    }
}
