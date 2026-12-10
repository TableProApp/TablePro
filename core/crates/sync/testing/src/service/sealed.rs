// 0114: the personal scope's data kinds go up sealed whole under keyed ids, and the server reads only their `kv`.

use serde_json::Value;
use tablepro_keys::body::parse_sealed;
use tablepro_records::kind;
use tablepro_sync::api::ids::KindName;

use super::ScopeOwner;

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
