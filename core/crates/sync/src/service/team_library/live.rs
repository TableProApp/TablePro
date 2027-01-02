// What a live session needs of a vault's saved query (0164): the record's own id, the text and its change tag, as last
// agreed with the server.

use serde_json::Value;
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;
use tablepro_records::record_id::library_ids_match;

use super::super::ServiceSync;
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, ScopeName};
use crate::api::scopes::Role;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedVaultQuery {
    // Every device has to name the query the same, so this is the id as the server has it.
    pub record_id: String,
    pub change_tag: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VaultEditing {
    pub role: Role,
    // The vault takes writes, its server has live editing, and the role may change queries.
    pub together: bool,
}

impl ServiceSync {
    // None for a vault this account is not in, and before the first poll.
    pub fn vault_editing(&self, vault: TeamId) -> Option<VaultEditing> {
        let scopes = self.scopes_seen();
        let info = scopes.iter().find(|info| info.scope == ScopeName::Team(vault))?;
        let role = info.role?;
        Some(VaultEditing {
            role,
            together: info.live_editing && info.writable && role != Role::Member,
        })
    }

    // None for a query that never went up, or is deleted.
    pub async fn saved_vault_query(&self, vault: TeamId, id: &str) -> Result<Option<SavedVaultQuery>, SyncError> {
        let bases = self.bases_in(ScopeName::Team(vault), Kind::LibraryQuery).await?;
        let found = bases
            .iter()
            .find(|base| base.key.record_id == id)
            .or_else(|| bases.iter().find(|base| library_ids_match(&base.key.record_id, id)));
        let Some(base) = found.filter(|base| base.deleted.is_none()) else {
            return Ok(None);
        };
        let text = base
            .fields
            .as_ref()
            .and_then(|fields| fields.get("query"))
            .and_then(Value::as_str);
        let (ChangeTag::Service(tag), Some(text)) = (&base.tag, text) else {
            return Ok(None);
        };
        Ok(Some(SavedVaultQuery {
            record_id: base.key.record_id.clone(),
            change_tag: tag.clone(),
            text: text.to_owned(),
        }))
    }
}
