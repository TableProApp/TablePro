// The connections another device deleted. Their secrets and what the app keeps for them go as for one deleted here, and
// both lists are written with the deletion itself, so a quit in between leaves nothing behind (core ADR 0170).

use uuid::Uuid;

use super::secret_owner::{SecretOwner, SecretOwnerKind};
use super::{ConnectionStore, ConnectionsDocument, Reported};
use crate::error::StorageError;

impl ConnectionStore {
    /// The app let go of what it keeps for these. Their waiting secrets go first, and one `delete` could not clear keeps
    /// its connection listed. `over` names the file the host vouched for, and any other refuses; None asks for none.
    pub fn forget_deleted_elsewhere_blocking(
        &self,
        ids: &[Uuid],
        over: Option<&str>,
        delete: impl FnMut(SecretOwner) -> bool,
    ) -> Result<(), StorageError> {
        let mut state = self.lock_to_write();
        match over {
            Some(_) => self.vouched(&mut state, over)?,
            None => self.ensure_current(&mut state)?,
        };
        self.settle_secrets(&mut state, Reported::Recorded, delete)?;
        let before = self.ensure_current(&mut state)?;
        let mut document = before.clone();
        document.deleted_elsewhere.retain(|id| {
            let waits = SecretOwner::new(SecretOwnerKind::Connection, *id);
            !ids.contains(id) || before.secrets_to_delete.contains(&waits)
        });
        if document != before {
            self.commit(&mut state, document)?;
        }
        Ok(())
    }

    /// The host says which library file it vouches for, so nothing goes by a file's word alone.
    pub fn is_vouched_for_by_its_host(&self) -> bool {
        self.report_key().is_some()
    }

    pub fn has_secrets_to_delete_blocking(&self) -> Result<bool, StorageError> {
        let mut state = self.lock();
        Ok(!self.ensure_loaded(&mut state)?.secrets_to_delete.is_empty())
    }

    /// The secrets a pull's deletion left listed. One `delete` could not clear stays for the next call.
    pub fn delete_waiting_secrets_blocking(&self, delete: impl FnMut(SecretOwner) -> bool) -> Result<(), StorageError> {
        let mut state = self.lock_to_write();
        self.ensure_current(&mut state)?;
        self.settle_secrets(&mut state, Reported::Recorded, delete)
    }
}

impl ConnectionsDocument {
    pub(super) fn delete_elsewhere(&mut self, id: Uuid) {
        if !self.connection_ids().contains(&id) {
            return;
        }
        self.connections.remove_id(id);
        self.favorites.retain(|held| *held != id);
        self.delete_secrets_of(SecretOwner::new(SecretOwnerKind::Connection, id));
        if !self.deleted_elsewhere.contains(&id) {
            self.deleted_elsewhere.push(id);
        }
    }

    pub(super) fn delete_secrets_of(&mut self, owner: SecretOwner) {
        if !self.secrets_to_delete.contains(&owner) {
            self.secrets_to_delete.push(owner);
        }
    }
}

#[cfg(test)]
mod tests;
