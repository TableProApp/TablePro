// The profiles a sync pull deleted, kept for a host that keeps the profiles' secrets itself until it hands each to the
// connections still linked to it (core ADR 0111). The whole handover runs under the store's write lock, so no pull or
// save changes those connections or brings the profile back between its steps.

use std::collections::HashMap;
use std::sync::MutexGuard;

use uuid::Uuid;

use super::{ConnectionStore, ConnectionsDocument, CredentialPassword, CredentialProfile, SavedConnection, SshProfile};
use crate::error::StorageError;

/// A profile a sync pull deleted, as the store held it at that write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PulledProfileDeletion {
    Ssh(SshProfile),
    Credential(CredentialProfile),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Ssh,
    Credential,
}

pub(super) type Pending = HashMap<(Kind, Uuid), PulledProfileDeletion>;

impl PulledProfileDeletion {
    fn key(&self) -> (Kind, Uuid) {
        match self {
            Self::Ssh(profile) => (Kind::Ssh, profile.id),
            Self::Credential(profile) => (Kind::Credential, profile.id),
        }
    }

    pub fn links(&self, saved: &SavedConnection) -> bool {
        match self {
            Self::Ssh(profile) => saved.details.ssh_profile_id == Some(profile.id),
            Self::Credential(profile) => saved.details.credential_profile_id == Some(profile.id),
        }
    }

    /// The connection as it stands once it takes the profile's settings as its own.
    pub fn hand_to(&self, saved: &mut SavedConnection) {
        match self {
            Self::Ssh(profile) => {
                let mut ssh = profile.ssh.clone();
                ssh.enabled = true;
                // The remote file and the keys a newer build wrote are the connection's, not the profile's.
                if let Some(own) = &saved.ssh {
                    ssh.remote_file.clone_from(&own.remote_file);
                    ssh.unknown.clone_from(&own.unknown);
                } else {
                    ssh.unknown.clear();
                }
                saved.ssh = Some(ssh);
                saved.details.ssh_profile_id = None;
                // Else the next pass reads the missing link as an older build's copy and sends nothing.
                saved.device.ssh_profile_unlinked = true;
            }
            Self::Credential(profile) => {
                saved.username.clone_from(&profile.username);
                saved.details.credential_profile_id = None;
                // Each source is written, so a stale one never stands in for the password the profile gave.
                saved.details.credential_reference = match &profile.password {
                    CredentialPassword::Reference { reference } => Some(reference.clone()),
                    _ => None,
                };
                saved.device.password_source = match &profile.password {
                    CredentialPassword::Local { source } => Some(source.clone()),
                    _ => None,
                };
            }
        }
    }
}

/// A handover planned under the store's write lock: each kept profile with its linked connections as they stand once
/// they take its settings. The host gives those connections the profile's secrets, keeps in `profiles` only the
/// profiles whose secrets it gave, and finishes the handover, which writes nothing if the file changed since.
#[derive(Debug)]
pub struct ProfileHandoverPlan {
    pub profiles: Vec<HandedProfile>,
    // Kept profiles a later pull brought back, which go without a handover.
    brought_back: Vec<(Kind, Uuid)>,
    before: ConnectionsDocument,
}

#[derive(Debug, Clone)]
pub struct HandedProfile {
    pub profile: PulledProfileDeletion,
    pub connections: Vec<SavedConnection>,
}

impl ConnectionStore {
    /// From now on the store keeps each profile a synced write deletes until a handover takes it. A write of the
    /// person's, a rebuild and a reset keep none.
    pub fn keep_pulled_profile_deletions(&self) {
        self.pending_slot().get_or_insert_with(Pending::new);
    }

    pub fn has_pulled_profile_deletions(&self) -> bool {
        self.pending_slot().as_ref().is_some_and(|pending| !pending.is_empty())
    }

    /// None when nothing waits.
    pub fn plan_profile_handover_blocking(&self) -> Result<Option<ProfileHandoverPlan>, StorageError> {
        if !self.has_pulled_profile_deletions() {
            return Ok(None);
        }
        let mut state = self.lock_to_write();
        let before = self.ensure_current(&mut state)?;
        let waiting: Vec<PulledProfileDeletion> = self
            .pending_slot()
            .as_ref()
            .map(|pending| pending.values().cloned().collect())
            .unwrap_or_default();
        let (mut profiles, mut brought_back) = (Vec::new(), Vec::new());
        for profile in waiting {
            if before.holds(&profile) {
                brought_back.push(profile.key());
                continue;
            }
            let connections = before
                .connections
                .iter()
                .filter(|saved| profile.links(saved))
                .map(|saved| {
                    let mut handed = saved.clone();
                    profile.hand_to(&mut handed);
                    handed
                })
                .collect();
            profiles.push(HandedProfile { profile, connections });
        }
        Ok(Some(ProfileHandoverPlan {
            profiles,
            brought_back,
            before,
        }))
    }

    /// Writes the plan's connections in one write, then deletes each profile's items through `delete` unless the file
    /// holds a connection this build cannot read, which may still use them. False writes and deletes nothing: the file
    /// changed since the plan, or another process may be writing it, and the host takes back what it gave.
    pub fn finish_profile_handover_blocking(
        &self,
        plan: ProfileHandoverPlan,
        mut delete: impl FnMut(&PulledProfileDeletion) -> bool,
    ) -> Result<bool, StorageError> {
        let mut state = self.lock_to_write();
        if !state.holds_file_lock() {
            return Ok(false);
        }
        let current = self.ensure_current(&mut state)?;
        if current != plan.before {
            return Ok(false);
        }
        let mut document = current.clone();
        // Each profile's change goes onto the same copy, so a connection both deleted profiles linked takes both.
        for handed in &plan.profiles {
            for connection in &handed.connections {
                if let Some(slot) = document.connections.iter_mut().find(|saved| saved.id == connection.id) {
                    handed.profile.hand_to(slot);
                }
            }
        }
        document.tidy();
        if document != current {
            self.commit(&mut state, document)?;
        }
        let mut done = plan.brought_back;
        if current.connections.held_count() == 0 {
            for handed in &plan.profiles {
                if delete(&handed.profile) {
                    done.push(handed.profile.key());
                }
            }
        }
        if let Some(pending) = self.pending_slot().as_mut() {
            for key in done {
                pending.remove(&key);
            }
        }
        Ok(true)
    }

    // Called under the write lock of the synced write that deleted them; a later deletion of the same profile replaces
    // the value an earlier one kept.
    pub(super) fn keep_deleted_profiles(&self, before: &ConnectionsDocument, after: &ConnectionsDocument) {
        let mut slot = self.pending_slot();
        let Some(pending) = slot.as_mut() else {
            return;
        };
        for profile in deleted_profiles(before, after) {
            pending.insert(profile.key(), profile);
        }
    }

    // A rebuild or a reset leaves the file the deletions were kept against, whose connections may still need the items.
    pub(super) fn forget_pulled_deletions(&self) {
        if let Some(pending) = self.pending_slot().as_mut() {
            pending.clear();
        }
    }

    fn pending_slot(&self) -> MutexGuard<'_, Option<Pending>> {
        match self.inner.pulled_deletions.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

impl ConnectionsDocument {
    fn holds(&self, profile: &PulledProfileDeletion) -> bool {
        match profile {
            PulledProfileDeletion::Ssh(profile) => {
                self.ssh_profiles.iter().any(|held| held.id == profile.id)
                    || self.ssh_profiles.held_ids().contains(&profile.id)
            }
            PulledProfileDeletion::Credential(profile) => {
                self.credential_profiles.iter().any(|held| held.id == profile.id)
                    || self.credential_profiles.held_ids().contains(&profile.id)
            }
        }
    }
}

// The readable profiles `before` held that `after` holds in no form.
fn deleted_profiles(before: &ConnectionsDocument, after: &ConnectionsDocument) -> Vec<PulledProfileDeletion> {
    before
        .ssh_profiles
        .iter()
        .cloned()
        .map(PulledProfileDeletion::Ssh)
        .chain(
            before
                .credential_profiles
                .iter()
                .cloned()
                .map(PulledProfileDeletion::Credential),
        )
        .filter(|profile| !after.holds(profile))
        .collect()
}

#[cfg(test)]
#[path = "handover_tests.rs"]
mod tests;
