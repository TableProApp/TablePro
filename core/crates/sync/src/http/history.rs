// An item's earlier copies on the wire (0161).

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::Value;
use tablepro_keys::encoding::TeamId;
use tablepro_records::Kind;

use super::wire::{self, Malformed};
use crate::api::history::KeptCopy;
use crate::api::ids::{DeviceRowId, ScopeName};

// RFC 3986's unreserved characters stay, so a UUID goes as it is written.
pub(super) const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

pub(super) fn path(vault: TeamId, kind: Kind, id: &str) -> String {
    format!(
        "/sync/scopes/{}/records/{}/{}/versions",
        ScopeName::Team(vault).wire(),
        kind.as_str(),
        utf8_percent_encode(id, SEGMENT)
    )
}

#[derive(Deserialize)]
struct Versions {
    versions: Vec<Version>,
}

#[derive(Deserialize)]
struct Version {
    version: u64,
    updated_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    updated_by: Option<String>,
    #[serde(default)]
    updated_by_name: Option<String>,
    #[serde(default)]
    updated_device: Option<String>,
    fields: Value,
}

pub(super) fn copies(body: &[u8]) -> Result<Vec<KeptCopy>, Malformed> {
    let answer: Versions = serde_json::from_slice(body).map_err(|_| Malformed)?;
    Ok(answer
        .versions
        .into_iter()
        .map(|version| KeptCopy {
            version: version.version,
            written_at_ms: version.updated_at.timestamp_millis(),
            writer: version.updated_by.as_deref().and_then(wire::account),
            writer_name: version.updated_by_name,
            device: version.updated_device.map(DeviceRowId),
            fields: version.fields,
        })
        .collect())
}
