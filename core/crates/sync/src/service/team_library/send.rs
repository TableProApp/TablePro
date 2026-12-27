// What a conversion, Send Again and a clean-up after a restart send beside the ordinary push (0152, Turning it on): the
// server's rows read whole without moving the store or the cursor, and sealed writes whose answers the next pull settles.

use std::collections::{BTreeMap, VecDeque};

use tablepro_keys::body::parse_sealed;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::Kind;
use tablepro_records::record_id::{library_ids_match, parse_envelope_id};
use uuid::Uuid;

use super::super::library_seal::{is_sealed_body, is_team_data};
use super::super::push::sent_floor;
use super::super::sealed::{self, SentPlain};
use super::super::{ServiceSync, begin};
use super::secrets::EnvelopeWrites;
use crate::api::error::SyncError;
use crate::api::ids::{ChangeTag, EpochId, IdempotencyKey, KindName, RecordKey, ScopeName};
use crate::api::key_flows::{OpenedRecord, RecordBody, RecordToOpen, RecordToSeal};
use crate::api::scopes::ServerLimits;
use crate::api::state::Row;
use crate::api::transport::{
    Change, ChangeOp, ChangeOutcome, Proof, PullRequest, PulledRecord, PushBatch, RejectedCode, TransportError,
};
use crate::engine::{change_bytes, split};

// 0152, Conversion: at most 100 records or 3 MiB a push.
pub(super) const SEND_ITEMS: usize = 100;
const SEND_BYTES: u64 = 3 << 20;
// A server that never lets the read end, or one larger than a device keeps, ends it instead.
const MAX_PAGES: usize = 100_000;
const MAX_BYTES: usize = 256 << 20;

pub(super) type Rows = BTreeMap<(String, String), PulledRecord>;

// One sealed write. `convert` leaves the row its author and time, which only the owner may ask for while the team is being
// encrypted.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Outgoing {
    pub(super) key: RecordKey,
    pub(super) tag: Option<ChangeTag>,
    pub(super) rv: Version,
    pub(super) body: RecordBody,
    pub(super) convert: bool,
    // The envelopes a removed connection takes with it, deleted once the server took its deletion.
    pub(super) envelopes: Vec<(String, ChangeTag)>,
}

pub(super) enum Sent {
    // One outcome per write, in order.
    Answered(Vec<ChangeOutcome>),
    NewEpoch,
}

// How a sealed row the server serves opens here.
pub(super) enum Opened {
    Record(OpenedRecord),
    // Under a key this account was not given, as below a restart.
    NoKey,
    Broken,
}

pub(super) fn sealed_version(record: &PulledRecord) -> Option<Version> {
    let fields = record.fields.as_ref().filter(|fields| is_sealed_body(fields))?;
    parse_sealed(&serde_json::to_vec(fields).ok()?)
        .ok()
        .map(|sealed| sealed.kv)
}

pub(super) fn row_key(scope: ScopeName, record: &PulledRecord) -> RecordKey {
    RecordKey::new(scope, record.kind.clone(), record.record_id.clone())
}

// The live envelopes of a connection's secrets, by the ids the server holds them under. Those name the connection without
// case, so with another row of the same id in other case they are that one's too, and stay.
pub(super) fn envelopes_of(rows: &Rows, key: &RecordKey) -> Vec<(String, ChangeTag)> {
    if key.kind.known() != Some(Kind::LibraryConnection) {
        return Vec::new();
    }
    let shared = rows.values().any(|record| {
        record.kind == key.kind
            && record.deleted.is_none()
            && record.record_id != key.record_id
            && library_ids_match(&record.record_id, &key.record_id)
    });
    if shared {
        return Vec::new();
    }
    let kind = KindName::of(Kind::SecretEnvelope);
    rows.values()
        .filter(|record| record.kind == kind && record.deleted.is_none())
        .filter(|record| {
            parse_envelope_id(&record.record_id).is_some_and(|(parent, connection, _)| {
                parent == Kind::LibraryConnection && library_ids_match(connection, &key.record_id)
            })
        })
        .map(|record| (record.record_id.clone(), record.tag.clone()))
        .collect()
}

fn too_large(error: &TransportError) -> bool {
    matches!(error, TransportError::Server { status: 413, .. })
}

impl ServiceSync {
    // A snapshot of the team, tombstones included.
    pub(super) async fn served_rows(&self, scope: ScopeName, limits: &ServerLimits) -> Result<Rows, SyncError> {
        let mut rows = Rows::new();
        let mut cursor = None;
        let mut bytes = 0_usize;
        for _ in 0..MAX_PAGES {
            self.check_stop()?;
            let request = PullRequest {
                scope,
                cursor: cursor.clone(),
                limit: self
                    .transfers
                    .page_limit()
                    .map(|limit| limit.min(limits.page_records.max(1))),
                proof: Proof::None,
            };
            let page = self.transport.pull(request).await?;
            let last = page.caught_up || page.records.is_empty();
            for record in page.records {
                bytes += record.fields_json.as_ref().map_or(0, String::len) + record.record_id.len() + 128;
                if bytes > MAX_BYTES {
                    return Err(SyncError::Malformed {
                        what: "snapshot larger than a device keeps",
                    });
                }
                rows.insert((record.kind.as_str().to_owned(), record.record_id.clone()), record);
            }
            if last {
                return Ok(rows);
            }
            if page.cursor.is_none() || page.cursor == cursor {
                return Err(SyncError::Malformed {
                    what: "pull page that does not move its cursor",
                });
            }
            cursor = page.cursor;
        }
        Err(SyncError::Malformed {
            what: "pull that never catches up",
        })
    }

    pub(super) async fn open_rows(&self, team: TeamId, rows: &[&PulledRecord]) -> Result<Vec<Opened>, SyncError> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let asked = rows
            .iter()
            .map(|record| RecordToOpen {
                kind: record.kind.clone(),
                wire_id: record.record_id.clone(),
                fields: record.fields.clone().unwrap_or_default(),
            })
            .collect();
        let opened = match self.keys.open_team_records(team, asked).await {
            Ok(opened) => opened.records,
            Err(SyncError::NotAllowed { .. } | SyncError::Locked { .. }) => {
                return Ok(rows.iter().map(|_| Opened::NoKey).collect());
            }
            Err(error) => return Err(error),
        };
        if opened.len() != rows.len() {
            return Err(SyncError::Malformed { what: "opened records" });
        }
        opened
            .into_iter()
            .map(|result| match result {
                Ok(record) => Ok(Opened::Record(record)),
                Err(SyncError::NotAllowed { .. } | SyncError::Locked { .. }) => Ok(Opened::NoKey),
                Err(SyncError::Keys(_)) => Ok(Opened::Broken),
                Err(error) => Err(error),
            })
            .collect()
    }

    // At most `SEND_ITEMS` writes. Each floor says what was sent before any of it leaves, so a pull after a lost answer
    // or a crash takes the row for this device's own; the outbox is the ordinary push's and stays as it is.
    pub(super) async fn send_sealed(
        &self,
        team: TeamId,
        epoch: EpochId,
        kv: Version,
        limits: &ServerLimits,
        items: &[Outgoing],
    ) -> Result<Sent, SyncError> {
        let scope = ScopeName::Team(team);
        if items.is_empty() {
            return Ok(Sent::Answered(Vec::new()));
        }
        let changes = self.sealed_changes(team, kv, items).await?;
        let mut outcomes: Vec<Option<ChangeOutcome>> = vec![None; items.len()];
        let size = |change: &(usize, Change)| change_bytes(&change.1);
        let now = || {
            let limits = self.transfers.push_limits(limits);
            ServerLimits {
                body_bytes: limits.body_bytes.min(SEND_BYTES),
                ..limits
            }
        };
        let mut batches: VecDeque<Vec<(usize, Change)>> = split(changes, &now(), size).into();
        while let Some(batch) = batches.pop_front() {
            self.check_stop()?;
            if let Some(refused) = self.team_send_refused() {
                return Err(refused);
            }
            let sent = batch.iter().map(|change| size(change) as u64).sum();
            let request = PushBatch {
                scope,
                epoch: Some(epoch),
                idempotency_key: Some(IdempotencyKey(Uuid::new_v4().to_string())),
                changes: batch.iter().map(|(_, change)| change.clone()).collect(),
                proof: self.keys.dpop_key().await?.map_or(Proof::None, Proof::Dpop),
            };
            let answers = match self.transport.push(request).await {
                Ok(answer) => answer.outcomes,
                Err(TransportError::EpochChanged) => return Ok(Sent::NewEpoch),
                Err(error) if too_large(&error) && batch.len() > 1 => {
                    self.transfers.push_refused(sent);
                    for half in split(batch, &now(), size).into_iter().rev() {
                        batches.push_front(half);
                    }
                    continue;
                }
                Err(error) if too_large(&error) => vec![ChangeOutcome::Rejected {
                    code: RejectedCode::TooLarge,
                }],
                Err(error) => {
                    if matches!(error, TransportError::Network { .. }) {
                        self.transfers.push_cut(sent);
                    }
                    return Err(error.into());
                }
            };
            if answers.len() != batch.len() {
                return Err(SyncError::Malformed { what: "push answer" });
            }
            for ((index, _), answer) in batch.into_iter().zip(answers) {
                outcomes[index] = Some(answer);
            }
        }
        let outcomes: Vec<ChangeOutcome> = outcomes
            .into_iter()
            .collect::<Option<_>>()
            .ok_or(SyncError::Malformed { what: "push answer" })?;
        let gone: Vec<(String, ChangeTag)> = items
            .iter()
            .zip(&outcomes)
            .filter(|(_, outcome)| matches!(outcome, ChangeOutcome::Applied { .. }))
            .flat_map(|(item, _)| item.envelopes.clone())
            .collect();
        if !gone.is_empty()
            && let Err(error) = self.delete_envelopes(scope, epoch, gone).await
        {
            tracing::debug!(
                code = error.code(),
                "a removed connection's secrets go with a later pass"
            );
        }
        Ok(Sent::Answered(outcomes))
    }

    // Out of the store first, so the ordinary push deletes what this one could not.
    async fn delete_envelopes(
        &self,
        scope: ScopeName,
        epoch: EpochId,
        gone: Vec<(String, ChangeTag)>,
    ) -> Result<(), SyncError> {
        let writes = EnvelopeWrites {
            removes: gone.iter().map(|(id, _)| id.clone()).collect(),
            ..EnvelopeWrites::default()
        };
        self.write_envelopes(scope, &writes, None).await?;
        for batch in gone.chunks(SEND_ITEMS) {
            self.check_stop()?;
            let request = PushBatch {
                scope,
                epoch: Some(epoch),
                idempotency_key: Some(IdempotencyKey(Uuid::new_v4().to_string())),
                changes: batch
                    .iter()
                    .map(|(id, tag)| Change {
                        kind: KindName::of(Kind::SecretEnvelope),
                        record_id: id.clone(),
                        base: Some(tag.clone()),
                        op: ChangeOp::Delete,
                    })
                    .collect(),
                proof: self.keys.dpop_key().await?.map_or(Proof::None, Proof::Dpop),
            };
            self.transport.push(request).await?;
        }
        Ok(())
    }

    async fn sealed_changes(
        &self,
        team: TeamId,
        kv: Version,
        items: &[Outgoing],
    ) -> Result<Vec<(usize, Change)>, SyncError> {
        let scope = ScopeName::Team(team);
        let asked = items
            .iter()
            .map(|item| RecordToSeal {
                kind: item.key.kind.clone(),
                wire_id: item.key.record_id.clone(),
                local_id: item.key.record_id.clone(),
                rv: item.rv,
                body: item.body.clone(),
            })
            .collect();
        let sealed = self.keys.seal_team_records(team, kv, asked).await?;
        if sealed.len() != items.len() {
            return Err(SyncError::Malformed { what: "sealed records" });
        }
        let mut txn = begin(&self.state).await?;
        let mut changes = Vec::with_capacity(items.len());
        for (index, (item, out)) in items.iter().zip(sealed).enumerate() {
            let held = sealed::floor(txn.as_mut(), &item.key).await?;
            let plain = SentPlain {
                kv,
                rv: item.rv,
                wire_id: item.key.record_id.clone(),
                body: item.body.clone(),
                digest: out.digest,
            };
            txn.put(Row::SealedFloor(sent_floor(&item.key, held, &plain))).await?;
            let op = if item.convert {
                ChangeOp::Convert { fields: out.fields }
            } else {
                ChangeOp::Write {
                    fields: out.fields.clone(),
                    patch: out.fields,
                }
            };
            changes.push((
                index,
                Change {
                    kind: item.key.kind.clone(),
                    record_id: item.key.record_id.clone(),
                    base: item.tag.clone(),
                    op,
                },
            ));
        }
        debug_assert!(items.iter().all(|item| is_team_data(scope, &item.key.kind)));
        self.check_stop()?;
        txn.commit().await?;
        Ok(changes)
    }
}
