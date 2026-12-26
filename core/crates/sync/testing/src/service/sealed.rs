// 0114 and 0152: the personal scope's data kinds go up sealed whole under keyed ids, and the server reads only their `kv`.

use serde_json::Value;
use tablepro_keys::body::parse_sealed;
use tablepro_keys::encoding::TeamId;
use tablepro_records::kind;
use tablepro_sync::api::ids::KindName;
use tablepro_sync::api::scopes::LibraryState;

use super::{ScopeOwner, State};

pub(crate) fn is_personal_data(owner: ScopeOwner, kind: &KindName) -> bool {
    matches!(owner, ScopeOwner::Personal(_)) && kind::is_personal_data(kind.as_str())
}

// Exactly `suite` `tp1`, an integer `kv`, a 12-byte `nonce` and a `ct` of a padded length plus the tag.
pub(crate) fn is_sealed_body(fields: &Value) -> bool {
    serde_json::to_vec(fields).is_ok_and(|bytes| parse_sealed(&bytes).is_ok())
}

pub(crate) fn is_wire_id(record_id: &str) -> bool {
    tablepro_keys::record::is_wire_id(record_id)
}

pub(crate) fn is_team_data(owner: ScopeOwner, kind: &KindName) -> bool {
    matches!(owner, ScopeOwner::Team(_)) && kind::is_team_data(kind.as_str())
}

// 0152, Completion: in the write that leaves no live unsealed item, the unsealed tombstones lose their fields and the team
// is `sealed`.
pub(crate) fn complete(state: &mut State, team: TeamId) {
    let owner = ScopeOwner::Team(team);
    if state.teams.get(&team).and_then(|data| data.library) != Some(LibraryState::Sealing) {
        return;
    }
    if let Some(data) = state.scopes.get_mut(&owner) {
        let unsealed = |record: &super::StoredRecord| {
            is_team_data(owner, &record.kind) && !record.fields.as_ref().is_some_and(is_sealed_body)
        };
        if data
            .records
            .values()
            .any(|record| record.deleted.is_none() && unsealed(record))
        {
            return;
        }
        for record in data.records.values_mut() {
            if unsealed(record) {
                record.fields = None;
            }
        }
    }
    if let Some(data) = state.teams.get_mut(&team) {
        data.library = Some(LibraryState::Sealed);
    }
}
