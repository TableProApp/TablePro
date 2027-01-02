// `/v2/sync`'s bodies as the engine reads them (0051, Pull; Push; Scopes). A page is read with each record's fields as
// the raw text the server sent, so a key object parses from that text and a duplicate member is refused, not
// collapsed (0051, Key object bodies).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use tablepro_cloud_api::v2::types;
use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId, Version};

use crate::api::ids::{ChangeTag, Cursor, DeviceRowId, EpochId, KindName, ScopeName, parse_typeid, typeid};
use crate::api::key_flows::VaultMaker;
use crate::api::scopes::{
    LibraryInfo, LibraryState, LineageEpoch, Role, ScopeInfo, ScopePolicies, ScopesBody, ServerLimits, StopReport,
    TeamMember,
};
use crate::api::team_encryption::TeamRiskDevice;
use crate::api::transport::{
    AppliedStamp, Change, ChangeOp, ChangeOutcome, DeletedReason, LibraryPerson, LibraryReadiness, LibrarySeal,
    PulledPage, PulledRecord, RejectedCode, RowKeyDevice, ServiceMeta, StoredCopy, StoredStamp,
};
use crate::api::vaults::{TeamVaults, Vault, VaultPerson};

const EPOCH: &str = "epoch_";
const ACCOUNT: &str = "acct_";

// A body that does not read as the document says, which no retry mends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Malformed;

pub(super) fn epoch(text: &str) -> Result<EpochId, Malformed> {
    parse_typeid(EPOCH, text).map(EpochId).ok_or(Malformed)
}

pub(super) fn epoch_text(epoch: EpochId) -> String {
    typeid(EPOCH, epoch.0)
}

pub(super) fn account(text: &str) -> Option<AccountId> {
    parse_typeid(ACCOUNT, text).map(AccountId)
}

fn unsigned(value: i64) -> Result<u64, Malformed> {
    u64::try_from(value).map_err(|_| Malformed)
}

#[derive(Deserialize)]
struct Page<'a> {
    #[serde(borrow)]
    records: Vec<Record<'a>>,
    cursor: Option<String>,
    changes_cursor: Option<String>,
}

#[derive(Deserialize)]
struct Record<'a> {
    kind: String,
    record_id: String,
    version: i64,
    revision: i64,
    epoch: String,
    change_tag: String,
    deleted: bool,
    deleted_reason: Option<String>,
    #[serde(borrow)]
    fields: Option<&'a RawValue>,
    updated_at: chrono::DateTime<chrono::Utc>,
    taken_at: i64,
    held_until: Option<i64>,
    expires_at: Option<i64>,
    updated_by: Option<String>,
    updated_device: Option<String>,
    updated_by_name: Option<String>,
}

pub(super) fn page(body: &[u8]) -> Result<PulledPage, Malformed> {
    let page: Page<'_> = serde_json::from_slice(body).map_err(|_| Malformed)?;
    let records = page.records.into_iter().map(record).collect::<Result<Vec<_>, _>>()?;
    Ok(PulledPage {
        caught_up: records.is_empty(),
        records,
        cursor: page.cursor.map(Cursor::Service),
        changes_cursor: page.changes_cursor.map(Cursor::Service),
        unread: Vec::new(),
    })
}

fn record(record: Record<'_>) -> Result<PulledRecord, Malformed> {
    // A tombstone never carries fields; one that does reads as the tombstone it says it is.
    let (fields, fields_json) = match (record.deleted, record.fields) {
        (false, Some(raw)) => (
            Some(serde_json::from_str::<Value>(raw.get()).map_err(|_| Malformed)?),
            Some(raw.get().to_owned()),
        ),
        (false, None) => return Err(Malformed),
        (true, _) => (None, None),
    };
    // A reason this build does not know keeps the device's copy, as a policy's does.
    let reason = match record.deleted_reason.as_deref() {
        Some("user") => DeletedReason::User,
        _ => DeletedReason::Policy,
    };
    let deleted = record.deleted.then_some(reason);
    Ok(PulledRecord {
        kind: KindName::parse(&record.kind).map_err(|_| Malformed)?,
        record_id: record.record_id,
        tag: ChangeTag::Service(record.change_tag),
        fields,
        fields_json,
        deleted,
        service: Some(ServiceMeta {
            version: unsigned(record.version)?,
            revision: unsigned(record.revision)?,
            epoch: epoch(&record.epoch)?,
            updated_at_us: record.updated_at.timestamp_micros(),
            taken_at_us: record.taken_at,
            held_until_us: record.held_until,
            expires_at_us: record.expires_at,
            updated_by: record.updated_by,
            updated_device: record.updated_device.map(DeviceRowId),
            updated_by_name: record.updated_by_name,
        }),
    })
}

#[derive(Serialize)]
struct Push<'a> {
    epoch: String,
    changes: Vec<PushChange<'a>>,
}

#[derive(Serialize)]
struct PushChange<'a> {
    kind: &'a str,
    record_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_tag: Option<&'a str>,
    op: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch: Option<&'a Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    convert: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    keep_replaced: bool,
}

// A base from CloudKit has no meaning on the service, so a change that carries one is not sent.
pub(super) fn push_body(epoch: EpochId, changes: &[Change]) -> Result<Vec<u8>, Malformed> {
    let changes = changes
        .iter()
        .map(|change| {
            let base_tag = match &change.base {
                None => None,
                Some(ChangeTag::Service(tag)) => Some(tag.as_str()),
                Some(ChangeTag::CloudKit(_)) => return Err(Malformed),
            };
            let (op, patch) = match &change.op {
                ChangeOp::Write { patch, .. } | ChangeOp::Convert { fields: patch } => ("patch", Some(patch)),
                ChangeOp::Delete => ("delete", None),
            };
            Ok(PushChange {
                kind: change.kind.as_str(),
                record_id: &change.record_id,
                base_tag,
                op,
                patch,
                convert: matches!(change.op, ChangeOp::Convert { .. }),
                keep_replaced: change.keep_replaced,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    serde_json::to_vec(&Push {
        epoch: epoch_text(epoch),
        changes,
    })
    .map_err(|_| Malformed)
}

// One outcome per change, in the order sent; any other count is no answer the engine can pair.
pub(super) fn outcomes(body: &[u8], sent: &[Change]) -> Result<Vec<ChangeOutcome>, Malformed> {
    let answer: types::SyncPushResult = serde_json::from_slice(body).map_err(|_| Malformed)?;
    if answer.outcomes.len() != sent.len() {
        return Err(Malformed);
    }
    answer
        .outcomes
        .into_iter()
        .zip(sent)
        .map(|(outcome, change)| {
            if outcome.kind != change.kind.as_str() || outcome.record_id != change.record_id {
                return Err(Malformed);
            }
            self::outcome(outcome)
        })
        .collect()
}

fn outcome(outcome: types::SyncOutcome) -> Result<ChangeOutcome, Malformed> {
    match outcome.status.as_str() {
        "applied" => Ok(ChangeOutcome::Applied {
            tag: outcome.change_tag.map(ChangeTag::Service),
            service: match (outcome.version, outcome.revision) {
                (Some(version), Some(revision)) => Some(AppliedStamp {
                    version: unsigned(version)?,
                    revision: unsigned(revision)?,
                }),
                _ => None,
            },
        }),
        "conflict" => Ok(ChangeOutcome::Conflict {
            stored: outcome.stored.map(stored).transpose()?,
        }),
        "rejected" => Ok(ChangeOutcome::Rejected {
            code: RejectedCode::parse(outcome.code.as_deref().ok_or(Malformed)?),
        }),
        // A status a newer server sends that this build does not know applies nothing it can tell.
        other => Ok(ChangeOutcome::Rejected {
            code: RejectedCode::Other(other.to_owned()),
        }),
    }
}

fn stored(stored: types::SyncStored) -> Result<StoredCopy, Malformed> {
    Ok(StoredCopy {
        tag: ChangeTag::Service(stored.change_tag),
        tombstone: stored.deleted,
        service: Some(StoredStamp {
            version: unsigned(stored.version)?,
            revision: unsigned(stored.revision)?,
            epoch: epoch(&stored.epoch)?,
        }),
        fields: None,
    })
}

// A role this build does not know grants no more than a member's.
fn role(text: &str) -> Role {
    Role::parse(text).unwrap_or(Role::Member)
}

// A team's `library` member, which the document this client is generated from does not name yet (0152). A state a newer
// server adds reads as `sealing`: no unsealed item goes up, and no marker, on a word this build does not know.
#[derive(Deserialize)]
struct LibraryMember {
    state: String,
    #[serde(default)]
    required_after: Option<String>,
}

#[derive(Deserialize)]
struct LibraryScope {
    id: String,
    #[serde(default)]
    library: Option<LibraryMember>,
    #[serde(default)]
    live_editing: bool,
}

// What a scope says that the generated client does not name yet, or would fail a whole body over.
#[derive(Debug, Default, Clone)]
pub(super) struct ScopeExtras {
    library: Option<LibraryInfo>,
    live_editing: bool,
    team: Option<TeamId>,
    name: Option<String>,
}

const NAME_CHARS: usize = 200;

// None for a scope that names itself, as every team scope of today's server does: it is its own team.
fn owning_team(id: &str, value: &serde_json::Value) -> Option<TeamId> {
    match ScopeName::parse(value.as_str().filter(|team| *team != id)?) {
        Ok(ScopeName::Team(team)) => Some(team),
        _ => None,
    }
}

fn scope_title(value: &serde_json::Value) -> Option<String> {
    let name = value.as_str()?.trim();
    let shows = !name.is_empty() && name.chars().count() <= NAME_CHARS && !name.chars().any(char::is_control);
    shows.then(|| name.to_owned())
}

// Takes `team` and `name` out of the body, so an odd one reads as missing and never as a body this build cannot take.
pub(super) fn extras(body: &mut serde_json::Value) -> Result<HashMap<String, ScopeExtras>, Malformed> {
    let scopes = body.get_mut("scopes").and_then(|scopes| scopes.as_array_mut());
    scopes
        .ok_or(Malformed)?
        .iter_mut()
        .map(|scope| {
            let mut take = |member: &str| scope.get_mut(member).map(serde_json::Value::take).unwrap_or_default();
            let (team, name) = (take("team"), take("name"));
            let scope = LibraryScope::deserialize(&*scope).map_err(|_| Malformed)?;
            let extras = ScopeExtras {
                library: scope.library.map(|library| LibraryInfo {
                    state: LibraryState::parse(&library.state).unwrap_or(LibraryState::Sealing),
                    required_after: library.required_after,
                }),
                live_editing: scope.live_editing,
                team: owning_team(&scope.id, &team),
                name: scope_title(&name),
            };
            Ok((scope.id, extras))
        })
        .collect()
}

#[derive(Deserialize)]
struct Vaults {
    vaults: Vec<Value>,
}

// A creator this build can't read leaves that vault unread, and is never nobody: that would let the Owner's version in
// alone (0163). An entry that names no vault says nothing of any, and neither one keeps the others from being read.
pub(super) fn vault_makers(body: &[u8]) -> Result<Vec<(TeamId, VaultMaker)>, Malformed> {
    let answer: Vaults = serde_json::from_slice(body).map_err(|_| Malformed)?;
    Ok(answer
        .vaults
        .into_iter()
        .filter_map(|vault| {
            let id = vault.get("id").and_then(Value::as_str)?;
            let Ok(ScopeName::Team(id)) = ScopeName::parse(id) else {
                return None;
            };
            let maker = match vault.get("creator") {
                None | Some(Value::Null) => VaultMaker::Gone,
                Some(creator) => creator
                    .as_str()
                    .and_then(account)
                    .map_or(VaultMaker::Unread, VaultMaker::Account),
            };
            Some((id, maker))
        })
        .collect())
}

#[derive(Deserialize)]
struct VaultList {
    vaults: Vec<VaultView>,
    #[serde(default)]
    limits: VaultLimits,
    #[serde(default)]
    creation_open: Option<bool>,
}

#[derive(Default, Deserialize)]
struct VaultLimits {
    #[serde(default)]
    vaults: Option<u32>,
}

#[derive(Deserialize)]
struct VaultView {
    id: String,
    name: String,
    #[serde(default)]
    role: Option<String>,
    people: Vec<VaultPersonView>,
    #[serde(default)]
    creator: Option<String>,
    #[serde(default)]
    has_key: bool,
    #[serde(default)]
    unused: bool,
}

#[derive(Deserialize)]
struct VaultPersonView {
    account: String,
    role: String,
    #[serde(default)]
    has_seat: bool,
    #[serde(default)]
    has_keys: bool,
}

fn vault(view: VaultView) -> Result<Vault, Malformed> {
    let Ok(ScopeName::Team(id)) = ScopeName::parse(&view.id) else {
        return Err(Malformed);
    };
    let person = |person: VaultPersonView| {
        Ok(VaultPerson {
            account: account(&person.account).ok_or(Malformed)?,
            role: role(&person.role),
            has_seat: person.has_seat,
            has_keys: person.has_keys,
        })
    };
    Ok(Vault {
        id,
        name: view.name,
        role: view.role.as_deref().map(role),
        people: view.people.into_iter().map(person).collect::<Result<_, _>>()?,
        maker: view.creator.map_or(VaultMaker::Gone, |creator| {
            account(&creator).map_or(VaultMaker::Unread, VaultMaker::Account)
        }),
        has_key: view.has_key,
        unused: view.unused,
    })
}

pub(super) fn team_vaults(body: &[u8]) -> Result<TeamVaults, Malformed> {
    let answer: VaultList = serde_json::from_slice(body).map_err(|_| Malformed)?;
    Ok(TeamVaults {
        vaults: answer.vaults.into_iter().map(vault).collect::<Result<_, _>>()?,
        limit: answer.limits.vaults,
        creation_open: answer.creation_open,
    })
}

pub(super) fn one_vault(body: &[u8]) -> Result<Vault, Malformed> {
    vault(serde_json::from_slice(body).map_err(|_| Malformed)?)
}

pub(super) fn vault_name(name: &str) -> Result<Vec<u8>, Malformed> {
    #[derive(Serialize)]
    struct Named<'a> {
        name: &'a str,
    }
    serde_json::to_vec(&Named { name }).map_err(|_| Malformed)
}

pub(super) fn account_text(account: AccountId) -> String {
    typeid(ACCOUNT, account.0)
}

#[derive(Deserialize)]
struct Readiness {
    state: String,
    #[serde(default)]
    sealed_from: Option<i64>,
    #[serde(default)]
    unsealed: i64,
    #[serde(default)]
    blockers: Vec<String>,
    #[serde(default)]
    people: Vec<ReadinessPerson>,
}

#[derive(Deserialize)]
struct ReadinessPerson {
    account: String,
    #[serde(default)]
    reasons: Vec<String>,
    #[serde(default)]
    devices: Vec<ReadinessDevice>,
}

#[derive(Deserialize)]
struct ReadinessDevice {
    device: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    app_version: Option<String>,
    #[serde(default)]
    last_seen_at: Option<chrono::DateTime<chrono::Utc>>,
}

fn library_seal(state: &str, sealed_from: Option<i64>) -> Result<LibrarySeal, Malformed> {
    let state = LibraryState::parse(state).ok_or(Malformed)?;
    Ok(LibrarySeal {
        state,
        sealed_from: sealed_from
            .filter(|_| state == LibraryState::Sealing)
            .map(unsigned)
            .transpose()?,
    })
}

pub(super) fn readiness(body: &[u8]) -> Result<LibraryReadiness, Malformed> {
    let answer: Readiness = serde_json::from_slice(body).map_err(|_| Malformed)?;
    Ok(LibraryReadiness {
        seal: library_seal(&answer.state, answer.sealed_from)?,
        unsealed: unsigned(answer.unsealed)?,
        blockers: answer.blockers,
        people: answer
            .people
            .into_iter()
            .map(|person| {
                Ok(LibraryPerson {
                    account: account(&person.account).ok_or(Malformed)?,
                    reasons: person.reasons,
                    devices: person
                        .devices
                        .into_iter()
                        .map(|device| TeamRiskDevice {
                            device: device.device,
                            name: device.name,
                            platform: device.platform,
                            app_version: device.app_version,
                            last_seen_ms: device.last_seen_at.map(|at| at.timestamp_millis()),
                        })
                        .collect(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
    })
}

#[derive(Serialize)]
struct SealStart<'a> {
    marker: &'a Value,
    acknowledged: Vec<String>,
}

pub(super) fn seal_body(marker: &Value, acknowledged: &[AccountId]) -> Result<Vec<u8>, Malformed> {
    serde_json::to_vec(&SealStart {
        marker,
        acknowledged: acknowledged.iter().map(|account| typeid(ACCOUNT, account.0)).collect(),
    })
    .map_err(|_| Malformed)
}

#[derive(Deserialize)]
struct SealAnswer {
    state: String,
    #[serde(default)]
    sealed_from: Option<i64>,
}

pub(super) fn sealing(body: &[u8]) -> Result<LibrarySeal, Malformed> {
    let answer: SealAnswer = serde_json::from_slice(body).map_err(|_| Malformed)?;
    library_seal(&answer.state, answer.sealed_from)
}

pub(super) fn scopes(body: types::SyncScopes, extras: &HashMap<String, ScopeExtras>) -> Result<ScopesBody, Malformed> {
    let limits = &body.limits;
    let narrow = |value: i64| u32::try_from(value).map_err(|_| Malformed);
    Ok(ScopesBody {
        epoch: epoch(&body.epoch)?,
        limits: ServerLimits {
            record_bytes: unsigned(limits.record_bytes)?,
            body_bytes: unsigned(limits.body_bytes)?,
            changes_per_push: narrow(limits.push_changes)?,
            changes_per_change_set: narrow(limits.change_set_changes)?,
            page_records: narrow(limits.page_records)?,
            page_bytes: unsigned(limits.page_bytes)?,
            json_depth: narrow(limits.json_depth)?,
            team_key_holders: narrow(limits.team_key_holders)?,
        },
        scopes: body
            .scopes
            .into_iter()
            .filter_map(|scope| scope_info(scope, extras).transpose())
            .collect::<Result<Vec<_>, _>>()?,
        server_version: body.server_version,
        capabilities: body.capabilities,
        idempotency_retention_secs: unsigned(body.idempotency_retention)?,
        poll_interval_secs: unsigned(body.poll_interval)?,
    })
}

// A scope whose id this build cannot name, as a type a newer server adds, is left out.
fn scope_info(scope: types::SyncScope, extras: &HashMap<String, ScopeExtras>) -> Result<Option<ScopeInfo>, Malformed> {
    let Ok(name) = ScopeName::parse(&scope.id) else {
        return Ok(None);
    };
    let team = matches!(name, ScopeName::Team(_));
    let extras = extras.get(&scope.id).filter(|_| team).cloned().unwrap_or_default();
    let members = scope
        .members
        .unwrap_or_default()
        .into_iter()
        .map(|member| {
            Ok(TeamMember {
                account: account(&member.account).ok_or(Malformed)?,
                role: role(&member.role),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let stopped = scope
        .stopped
        .unwrap_or_default()
        .into_iter()
        .map(|report| {
            Ok(StopReport {
                account: account(&report.account).ok_or(Malformed)?,
                device: DeviceRowId(report.device),
                version: Version::from_i64(i64::from(report.version)).map_err(|_| Malformed)?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(ScopeInfo {
        scope: name,
        role: team.then(|| role(&scope.role)),
        horizon: unsigned(scope.horizon)?,
        epochs: scope
            .epochs
            .into_iter()
            .map(|lineage| {
                Ok(LineageEpoch {
                    id: epoch(&lineage.id)?,
                    kept_revision: unsigned(lineage.kept_revision)?,
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        writable: scope.writable,
        policies: ScopePolicies {
            personal_sync: scope.policies.personal_sync,
            password_sync: scope.policies.password_sync,
            history_sync: scope.policies.history_sync,
        },
        quota: None,
        rotation_due: scope.rotation_due.unwrap_or(false),
        members,
        stopped,
        approved: scope.approved,
        library: extras.library,
        live_editing: extras.live_editing,
        team: extras.team,
        name: extras.name,
    }))
}

// A device row is named by its TypeID on the wire, which the engine keeps as text.
pub(super) fn device_row_ok(device: &DeviceRowId) -> bool {
    parse_typeid("dev_", &device.0).is_some()
}

// `If-Key-Device` and `Key-Device`: a key device as key objects name it, or `none` for a row that holds none.
const NO_KEY_DEVICE: &str = "none";

pub(super) fn key_device_header(key_device: Option<KeyDeviceId>) -> String {
    key_device.map_or_else(|| NO_KEY_DEVICE.to_owned(), |key_device| key_device.to_wire())
}

pub(super) fn cleared_key_device(text: &str) -> Option<Option<KeyDeviceId>> {
    if text == NO_KEY_DEVICE {
        return Some(None);
    }
    KeyDeviceId::from_wire(text).ok().map(Some)
}

// A page of `GET /v2/devices`: the rows that hold a key device, and the next page's cursor.
pub(super) fn device_page(body: &[u8]) -> Result<(Vec<RowKeyDevice>, Option<String>), Malformed> {
    let page: types::DeviceList = serde_json::from_slice(body).map_err(|_| Malformed)?;
    let mut rows = Vec::new();
    for row in page.data {
        let device = DeviceRowId(row.id);
        if !device_row_ok(&device) {
            return Err(Malformed);
        }
        if let Some(text) = row.key_device {
            let key_device = KeyDeviceId::from_wire(&text).map_err(|_| Malformed)?;
            rows.push(RowKeyDevice { device, key_device });
        }
    }
    Ok((rows, page.next_cursor))
}

#[cfg(test)]
pub(super) fn epoch_of(uuid: uuid::Uuid) -> String {
    epoch_text(EpochId(uuid))
}
