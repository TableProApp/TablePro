// The sealed copies a write replaces, as an item's history (0161). Which copy goes past the limit is the server's own rule,
// so this one keeps to the simplest: the oldest.

use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_records::Kind;
use tablepro_sync::api::history::KeptCopy;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::transport::{DpopKey, Proof, TransportError};
use tablepro_sync::api::vaults::VaultRefusal;

use super::{Approval, FakeClient, FakeServer, ScopeOwner, State, StoredRecord, sealed};

const MOST: usize = 10;
const BURST_US: i64 = 10 * 60 * 1_000_000;

// One item's copies, newest first, and when the newest was kept.
#[derive(Debug, Clone, Default)]
pub(crate) struct Kept {
    copies: Vec<KeptCopy>,
    last_us: i64,
}

type Slot = (TeamId, String, String);

fn slot(vault: TeamId, kind: Kind, id: &str) -> Slot {
    (vault, kind.as_str().to_owned(), id.to_owned())
}

pub(crate) fn keep_replaced(
    state: &mut State,
    owner: ScopeOwner,
    old: StoredRecord,
    writer: Option<AccountId>,
    asked: bool,
) {
    let ScopeOwner::Team(vault) = owner else { return };
    let from = state.teams.get(&vault).and_then(|data| data.sealed_from);
    let item = sealed::is_team_data(owner, &old.kind) && old.kind.as_str() != Kind::LibraryState.as_str();
    let Some(fields) = old
        .fields
        .filter(|fields| item && old.deleted.is_none() && sealed::is_sealed_body(fields))
        .filter(|_| from.is_none_or(|from| old.revision > from))
    else {
        return;
    };
    let writer_name = old
        .updated_by
        .and_then(|account| state.writer_names.get(&account.to_wire()).cloned());
    let now = state.clock_us;
    let kept = state
        .versions
        .entry((vault, old.kind.as_str().to_owned(), old.record_id))
        .or_default();
    if !asked && old.updated_by == writer && !kept.copies.is_empty() && now - kept.last_us < BURST_US {
        return;
    }
    kept.last_us = now;
    kept.copies.insert(
        0,
        KeptCopy {
            version: old.version,
            written_at_ms: old.updated_at_us / 1_000,
            writer: old.updated_by,
            writer_name,
            device: old.updated_device,
            fields,
        },
    );
    kept.copies.truncate(MOST);
}

impl FakeServer {
    // A server release with 0161: its scopes body lists `record_versions`. One from before keeps nothing and refuses
    // `keep_replaced`.
    pub fn set_record_versions(&self, listed: bool) {
        self.lock().record_versions = listed;
    }

    pub fn set_clear_vault_versions(&self, listed: bool) {
        self.lock().clear_vault_versions = listed;
    }

    pub fn versions(&self, vault: TeamId, kind: Kind, id: &str) -> Vec<KeptCopy> {
        let state = self.lock();
        let kept = state.versions.get(&slot(vault, kind, id));
        kept.map(|kept| kept.copies.clone()).unwrap_or_default()
    }

    // What a dishonest server answers in their place.
    pub fn set_versions(&self, vault: TeamId, kind: Kind, id: &str, copies: Vec<KeptCopy>) {
        self.lock().versions.entry(slot(vault, kind, id)).or_default().copies = copies;
    }
}

impl FakeClient {
    fn history_gate(&self, state: &mut State, vault: TeamId) -> Result<(), TransportError> {
        self.admit(state, Some(ScopeName::Team(vault)))?;
        if state.record_versions {
            Ok(())
        } else {
            Err(TransportError::NotFound)
        }
    }

    pub(crate) fn versions_of(&self, vault: TeamId, kind: Kind, id: &str) -> Result<Vec<KeptCopy>, TransportError> {
        let mut state = self.server.lock();
        self.history_gate(&mut state, vault)?;
        drop(state);
        Ok(self.server.versions(vault, kind, id))
    }

    // One item's, or every one of the vault without `item`.
    pub(crate) fn clear_versions(
        &self,
        vault: TeamId,
        item: Option<(Kind, &str)>,
        proof: DpopKey,
    ) -> Result<(), TransportError> {
        let mut state = self.server.lock();
        self.history_gate(&mut state, vault)?;
        if item.is_none() && !state.clear_vault_versions {
            return Err(TransportError::NotFound);
        }
        if state.license_key_rows.contains(&self.device_row) {
            return Err(TransportError::InteractiveSignInRequired);
        }
        if self.approval(&state, &Proof::Dpop(proof)) != Approval::Approved {
            return Err(TransportError::DeviceNotApproved);
        }
        if !self
            .role(&state, ScopeName::Team(vault))
            .is_some_and(Role::manages_keys)
        {
            return Err(TransportError::Vault(VaultRefusal::Role));
        }
        match item {
            Some((kind, id)) => {
                state.versions.remove(&slot(vault, kind, id));
            }
            None => state.versions.retain(|(held, ..), _| *held != vault),
        }
        Ok(())
    }
}
