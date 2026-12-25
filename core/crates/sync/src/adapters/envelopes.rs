// The personal `secret_envelope` kind (0044, Secrets; 0051, Kinds; 0056, Envelopes and history) over the device's own
// secret store. Each secret of a connection, SSH profile or credential profile that syncs goes up sealed for the
// destination its record names, and a pulled one lands in the device's store only while this device holds its record
// as the secret was sealed for; until then the engine holds it and offers it again on each pull. The copy the server
// and this device last agreed on is the record's base, so a secret that did not change reads as that copy and is not
// sealed again, unless the account's key moved on, which seals it again under the new version.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tablepro_keys::encoding::Version;
use tablepro_keys::envelope::{EnvelopeId, ParentKind, SecretKind as SealedKind};
use tablepro_records::Kind;
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_records::record_id::{parse_envelope_id, parse_uuid};
use tablepro_records::schema::opens_a_file;
use tablepro_storage::ConnectionStore;
use uuid::Uuid;

use super::library::{DriverNames, LibraryAdapter, Provider};
use crate::api::adapter::{LocalChange, LocalRecord, LocalRecords, RecordAdapter, StoreStamp};
use crate::api::error::{AdapterError, SyncError};
use crate::api::ids::{ChangeTag, KindName, RecordKey, ScopeName};
use crate::api::key_flows::KeyFlows;
use crate::api::secrets::{DeviceSecrets, SecretRef};
use crate::api::state::{HeldReason, HeldRow, Row, RowKey, RowRange, Standing, StateStore, Table};
use crate::api::transport::PulledRecord;

pub const SECRETS_STORE: &str = "secrets";

// The parents of 0056's personal envelope rows that a store on this device holds. A settings record's AI keys come
// with the host's settings, which no store here reads yet.
const PARENTS: [Kind; 3] = [Kind::Connection, Kind::SshProfile, Kind::CredentialProfile];

// The secrets each parent's envelopes can hold, besides a driver's own fields, which no store here keeps.
const SECRETS: [SecretKind; 5] = [
    SecretKind::Password,
    SecretKind::SslKeyPassphrase,
    SecretKind::SshPassword,
    SecretKind::SshKeyPassphrase,
    SecretKind::SshTotpSecret,
];

// The envelopes a journal pass reads: those it named, and each of the records it named, since a library write that
// saved a secret names the record the secret belongs to.
pub fn named(named: &HashMap<Kind, HashSet<String>>) -> HashSet<String> {
    let mut out = named.get(&Kind::SecretEnvelope).cloned().unwrap_or_default();
    for parent in PARENTS {
        for id in named.get(&parent).into_iter().flatten() {
            out.extend(
                SECRETS
                    .iter()
                    .filter(|secret| secret.belongs_to(parent))
                    .filter_map(|secret| envelope_of(parent, id, secret))
                    .map(|envelope| envelope.to_wire()),
            );
        }
    }
    // A team connection's secrets, which a publish writes beside it.
    for id in named.get(&Kind::LibraryConnection).into_iter().flatten() {
        out.extend(
            SECRETS
                .iter()
                .filter_map(|secret| team_envelope_of(id, secret))
                .map(|envelope| envelope.to_wire()),
        );
    }
    out
}

// The envelope id of a team connection's secret, its parent the id the team stores (0052, Team scope).
pub fn team_envelope_of(connection: &str, secret: &SecretKind) -> Option<EnvelopeId> {
    let secret = SealedKind::parse(&secret.to_string()).ok()?;
    EnvelopeId::new(ParentKind::LibraryConnection, connection, secret).ok()
}

// The device's secret store has no identity a restore would change, so nothing here puts the kind into refill.
const STAMP: StoreStamp = StoreStamp {
    generation: Uuid::nil(),
    sequence: 0,
};

// What a sealed copy holds, kept in memory only, so a copy is opened or sealed once per change and not on every pass.
#[derive(Debug, Clone)]
struct Known {
    sealed: Value,
    secret: [u8; 32],
    dest: Value,
    kv: Version,
}

impl Known {
    fn holds(&self, secret: &[u8; 32], dest: &Value, version: Option<Version>) -> bool {
        self.secret == *secret && self.dest == *dest && version.is_none_or(|version| self.kv >= version)
    }
}

pub struct EnvelopeAdapter {
    // Readers of the parents' records of their own, so a read here never moves what a parent's store last read.
    parents: Vec<Arc<dyn RecordAdapter>>,
    secrets: Arc<dyn DeviceSecrets>,
    keys: Arc<dyn KeyFlows>,
    state: Arc<dyn StateStore>,
    // Copies this device opened, as bases are, and copies it sealed that have not gone up yet.
    opened: Mutex<HashMap<String, Known>>,
    sealed: Mutex<HashMap<String, Known>>,
    // Secrets a pulled destination change took out, each with where its record pointed, so a move the store refuses
    // gets back the device's own value rather than the synced one.
    taken: Mutex<HashMap<SecretRef, Vec<Taken>>>,
    // Passwords no envelope holds that left for a move between a server and a file, until that move landed.
    dropped: Mutex<HashMap<SecretRef, Taken>>,
    // The envelopes this run marked as landing and has not settled, with their marks.
    marking: Mutex<Marks>,
}

// A secret whose record is about to point elsewhere: where it points now, None for a new record, and where it will.
struct Moving {
    reference: SecretRef,
    envelope: EnvelopeId,
    held: Option<Value>,
    landing: Value,
}

struct Taken {
    dest: Value,
    value: SecretString,
}

// Whether a record that turns from `from` into `to` makes a password a key or a key a password. A connection of a type
// this build does not know counts as a server's.
fn turns_password_to_key(from: &Value, to: &Value) -> bool {
    let opens = |fields: &Value| fields.get("type").and_then(Value::as_str).is_some_and(opens_a_file);
    opens(from) != opens(to)
}

// A landing, kept in the state file before any secret leaves the store: a held row beside the envelope's own id, which
// no pull offers again, which leaves an envelope held for its record as it is, and which is no held record to the
// status. It keeps where the record pointed, so a crash before the record's write puts the synced value back there, and
// it stays while the secret it took out stays out, so a record that points there again by an edit here or a restore
// gets it back (0117). Until it is settled, `records` holds the envelope back, so a missing secret is no deletion. It
// never outlives the envelope's copy it was taken under, so there is at most one per held-back copy (0121).
const LANDING: &str = "#landing";

#[derive(Debug, Clone)]
struct Mark {
    // Where the record pointed when the landing took its secret out; none when it took nothing out.
    held: Option<Value>,
    // The envelope's copy the landing found, the only one its secret goes back from. None in a mark an earlier build
    // wrote.
    under: Option<Value>,
    // The store's count of writes of the secret once the landing was done with it. A later count is a write since, the
    // person's save or clear, so the missing secret is theirs (0121). None when the store does not count, or in a mark
    // an earlier build wrote.
    writes: Option<u64>,
}

type Marks = HashMap<String, Mark>;

// A landing's mark, which the status neither counts nor lists as held.
pub(crate) fn is_landing_mark(key: &RecordKey) -> bool {
    key.kind == KindName::of(Kind::SecretEnvelope) && key.record_id.ends_with(LANDING)
}

fn landing_key(envelope_id: &str) -> RecordKey {
    RecordKey::new(
        ScopeName::Personal,
        Kind::SecretEnvelope,
        format!("{envelope_id}{LANDING}"),
    )
}

fn landing_row(envelope_id: &str, mark: &Mark) -> HeldRow {
    let key = landing_key(envelope_id);
    let mut fields = serde_json::Map::new();
    if let Some(held) = &mark.held {
        fields.insert("held".to_owned(), held.clone());
    }
    if let Some(under) = &mark.under {
        fields.insert("under".to_owned(), under.clone());
    }
    if let Some(writes) = mark.writes {
        fields.insert("writes".to_owned(), Value::from(writes));
    }
    HeldRow {
        reason: HeldReason::Unreadable,
        record: PulledRecord {
            kind: KindName::of(Kind::SecretEnvelope),
            record_id: key.record_id.clone(),
            tag: ChangeTag::Service(String::new()),
            fields: (!fields.is_empty()).then_some(Value::Object(fields)),
            fields_json: None,
            deleted: None,
            service: None,
        },
        key,
    }
}

// The envelope a landing row stands for, and its mark.
fn landing_of(row: &HeldRow) -> Option<(String, Mark)> {
    if row.key.kind != KindName::of(Kind::SecretEnvelope) || row.record.fields_json.is_some() {
        return None;
    }
    let envelope_id = row.key.record_id.strip_suffix(LANDING)?;
    let member = |name: &str| row.record.fields.as_ref().and_then(|fields| fields.get(name)).cloned();
    let mark = Mark {
        held: member("held"),
        under: member("under"),
        writes: member("writes").as_ref().and_then(Value::as_u64),
    };
    Some((envelope_id.to_owned(), mark))
}

// Whether the envelope's live base is still the copy the mark was taken under. A mark keeps that copy only, so once it
// is gone or another nothing goes back (0117). A mark an earlier build wrote names no copy and stays with any.
fn keeps_copy(mark: &Mark, base: Option<&Value>) -> bool {
    base.is_some_and(|base| mark.under.as_ref().is_none_or(|under| under == base))
}

// What became of a secret a landing took out.
enum Settled {
    // Back in the store, or nothing is left to put back: the mark ends.
    Done,
    // Still out while its record points elsewhere: the mark stays, so the missing secret never reads as a removal.
    Out,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn digest(secret: &SecretString) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"tablepro/v1/envelope-secret");
    hasher.update(secret.expose_secret().as_bytes());
    hasher.finalize().into()
}

fn unreadable(detail: &str) -> AdapterError {
    AdapterError::Unreadable {
        detail: detail.to_owned(),
    }
}

fn state_error(error: impl std::fmt::Display) -> AdapterError {
    AdapterError::Store {
        store: SECRETS_STORE.to_owned(),
        detail: error.to_string(),
    }
}

// The secret an envelope id names, for a parent kind a store here can hold.
fn reference_of(envelope_id: &str) -> Option<SecretRef> {
    let (parent, parent_id, secret) = parse_envelope_id(envelope_id)?;
    Some(SecretRef {
        parent,
        parent_id: parse_uuid(parent_id)?,
        secret,
    })
}

// The envelope id of a parent's secret, as 0052 names it.
fn envelope_of(parent: Kind, parent_id: &str, secret: &SecretKind) -> Option<EnvelopeId> {
    let parent_kind = match parent {
        Kind::Connection => ParentKind::Connection,
        Kind::SshProfile => ParentKind::SshProfile,
        Kind::CredentialProfile => ParentKind::CredentialProfile,
        _ => return None,
    };
    let secret = SealedKind::parse(&secret.to_string()).ok()?;
    EnvelopeId::new(parent_kind, parent_id, secret).ok()
}

impl EnvelopeAdapter {
    pub fn new(
        store: &ConnectionStore,
        names: DriverNames,
        publisher: Option<Uuid>,
        secrets: Arc<dyn DeviceSecrets>,
        keys: Arc<dyn KeyFlows>,
        state: Arc<dyn StateStore>,
    ) -> Self {
        let parents = LibraryAdapter::all(store, names, Provider::TableproSync, publisher)
            .into_iter()
            .filter(|adapter| PARENTS.contains(&adapter.kind()))
            .collect();
        Self::over(parents, secrets, keys, state)
    }

    pub fn over(
        parents: Vec<Arc<dyn RecordAdapter>>,
        secrets: Arc<dyn DeviceSecrets>,
        keys: Arc<dyn KeyFlows>,
        state: Arc<dyn StateStore>,
    ) -> Self {
        Self {
            parents,
            secrets,
            keys,
            state,
            opened: Mutex::default(),
            sealed: Mutex::default(),
            taken: Mutex::default(),
            dropped: Mutex::default(),
            marking: Mutex::default(),
        }
    }

    fn parent(&self, kind: Kind) -> Option<&Arc<dyn RecordAdapter>> {
        self.parents.iter().find(|adapter| adapter.kind() == kind)
    }

    fn keeps(&self, parent: Kind, secret: &SecretKind) -> bool {
        self.parent(parent).is_some() && self.secrets.kinds(parent).contains(secret)
    }

    fn landing_parent(&self, scope: ScopeName, kind: Kind, record_id: &str) -> Option<(Uuid, &Arc<dyn RecordAdapter>)> {
        if scope != ScopeName::Personal || !PARENTS.contains(&kind) {
            return None;
        }
        Some((parse_uuid(record_id)?, self.parent(kind)?))
    }

    // The secrets of a record that `fields` would point elsewhere.
    fn moving(
        &self,
        (kind, parent_id, record_id): (Kind, Uuid, &str),
        current: Option<&LocalRecord>,
        fields: &Value,
    ) -> Vec<Moving> {
        let mut moving = Vec::new();
        for secret in self.secrets.kinds(kind) {
            let Some(envelope) = envelope_of(kind, record_id, &secret) else {
                continue;
            };
            let held = current.map(|current| destination(kind, &secret, &current.fields));
            let landing = destination(kind, &secret, fields);
            if held.as_ref() == Some(&landing) {
                continue;
            }
            let reference = SecretRef {
                parent: kind,
                parent_id,
                secret,
            };
            moving.push(Moving {
                reference,
                envelope,
                held,
                landing,
            });
        }
        moving
    }

    // Nothing marks it, so a crash before the record lands loses it, and the connection asks for it again.
    async fn drop_unsynced(&self, reference: SecretRef, dest: Value) -> Result<(), AdapterError> {
        let Some(value) = self.secrets.load(&reference).await? else {
            return Ok(());
        };
        self.secrets.delete(&reference).await?;
        lock(&self.dropped).insert(reference, Taken { dest, value });
        Ok(())
    }

    // The record's store refused the move a password was dropped for, so the record still is what it belongs to.
    async fn return_unsynced(
        &self,
        reference: SecretRef,
        adapter: &Arc<dyn RecordAdapter>,
        scope: ScopeName,
        record_id: &str,
    ) -> Result<(), AdapterError> {
        let Some(dropped) = lock(&self.dropped).remove(&reference) else {
            return Ok(());
        };
        let stays = stored(adapter, scope, record_id)
            .await?
            .is_some_and(|record| destination(reference.parent, &reference.secret, &record.fields) == dropped.dest);
        if stays && self.secrets.load(&reference).await?.is_none() {
            self.secrets.store(&reference, &dropped.value).await?;
        }
        Ok(())
    }

    // The envelopes whose landing is not settled.
    async fn landings(&self) -> Result<Marks, AdapterError> {
        let mut txn = self.state.begin().await.map_err(state_error)?;
        let rows = txn
            .scan(&RowRange::Scope(Table::Held, ScopeName::Personal))
            .await
            .map_err(state_error)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) => landing_of(&row),
                _ => None,
            })
            .collect())
    }

    // The parents whose store holds a copy a restore left and the refill could not replace, which the engine holds
    // under its local id and never sends (0114, A store in refill). A kind that only owes its refill is no sign of a
    // restore, as a store the state never saw owes one too, and its refill runs in the pull before anything goes up.
    async fn restored(&self) -> Result<HashSet<(Kind, Uuid)>, AdapterError> {
        let mut txn = self.state.begin().await.map_err(state_error)?;
        let rows = txn
            .scan(&RowRange::Scope(Table::Held, ScopeName::Personal))
            .await
            .map_err(state_error)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) if row.reason == HeldReason::RefusedInRefill => {
                    let kind = row.key.kind.known().filter(|kind| PARENTS.contains(kind))?;
                    Some((kind, parse_uuid(&row.key.record_id)?))
                }
                _ => None,
            })
            .collect())
    }

    // One secret of a record that syncs, as `records` lists it.
    async fn listing(
        &self,
        reference: &SecretRef,
        (envelope, record_id): (&EnvelopeId, &str),
        fields: &Value,
        base: Option<&Value>,
        reading: &Reading,
    ) -> Listed {
        let held = match self.secrets.load(reference).await {
            Ok(held) => held,
            // A secret the store cannot read now is no deletion.
            Err(error) => {
                tracing::warn!(code = error.code(), "a secret could not be read to sync");
                return if base.is_some() {
                    Listed::Unreadable
                } else {
                    Listed::Unlisted
                };
            }
        };
        let dest = destination(reference.parent, &reference.secret, fields);
        let restored = reading.restored.contains(&(reference.parent, reference.parent_id));
        let Some(held) = held else {
            // Held back while its record points elsewhere than it was sealed for, while its landing is not settled, or
            // while its record is a copy a restore left, none of which is the person's removal (0114, A pulled
            // destination does not take a stored secret; A store in refill). Removed here otherwise: its envelope goes,
            // as the diff reads a base with no record.
            let held_back = restored
                || reading.landings.contains_key(record_id)
                || match base {
                    Some(base) => self
                        .known(envelope, record_id, base)
                        .await
                        .is_some_and(|known| known.dest != dest),
                    None => false,
                };
            return match base.filter(|_| held_back) {
                // Read as the copy the server holds, so nothing goes up and a newer copy still lands.
                Some(base) => Listed::Copy(base.clone()),
                None => Listed::Unlisted,
            };
        };
        // A secret is sealed for the destination it was read for. A pulled move takes the secret out first
        // (`parent_landing`), so one held beside another destination than its envelope's was set there by the person,
        // or they moved the record here. A copy a restore left is no move of theirs: until the refill replaces it, only
        // a secret the person changed here goes up, and the rest stays as the server holds it, not sealed again.
        if restored && !self.changed_here((envelope, record_id), &held, base).await {
            return base.map_or(Listed::Unlisted, |base| Listed::Copy(base.clone()));
        }
        match self
            .current(envelope, record_id, &held, &dest, base, reading.version)
            .await
        {
            Some(fields) => Listed::Copy(fields),
            None => Listed::Unreadable,
        }
    }

    // The secret differs from the one its envelope synced. Not when the envelope is gone or does not open now, since
    // nothing then tells.
    async fn changed_here(
        &self,
        (envelope, record_id): (&EnvelopeId, &str),
        secret: &SecretString,
        base: Option<&Value>,
    ) -> bool {
        let Some(base) = base else {
            return false;
        };
        self.known(envelope, record_id, base)
            .await
            .is_some_and(|known| known.secret != digest(secret))
    }

    // A mark that already says where its record pointed keeps it until it is settled: a later landing that takes
    // nothing out has nothing newer to say. Not one kept beside another copy of the envelope, which ended with it.
    async fn mark_landing(&self, marks: &Marks) -> Result<Marks, AdapterError> {
        if marks.is_empty() {
            return Ok(Marks::new());
        }
        let mut txn = self.state.begin().await.map_err(state_error)?;
        let mut kept = Marks::new();
        for (envelope_id, mark) in marks {
            let open = match txn
                .get(&RowKey::Held(landing_key(envelope_id)))
                .await
                .map_err(state_error)?
            {
                Some(Row::Held(row)) => landing_of(&row)
                    .map(|(_, open)| open)
                    .filter(|open| open.under.is_none() || open.under == mark.under)
                    .and_then(|open| open.held),
                _ => None,
            };
            let mark = Mark {
                held: mark.held.clone().or(open),
                under: mark.under.clone(),
                writes: mark.writes,
            };
            txn.put(Row::Held(landing_row(envelope_id, &mark)))
                .await
                .map_err(state_error)?;
            kept.insert(envelope_id.clone(), mark);
        }
        txn.commit().await.map_err(state_error)?;
        lock(&self.marking).extend(kept.clone());
        Ok(kept)
    }

    // Each mark keeps the store's count of its secret's writes once the landing is done with it. A mark with no count
    // reads only what the store holds, so a count that cannot be read or kept never stops the landing.
    async fn count_writes(&self, marked: &Marks, references: &[(String, SecretRef)]) {
        let mut counted = Marks::new();
        for (envelope_id, reference) in references {
            let Some(mark) = marked.get(envelope_id) else {
                continue;
            };
            match self.secrets.writes(reference).await {
                Ok(Some(writes)) => {
                    let mark = Mark {
                        writes: Some(writes),
                        ..mark.clone()
                    };
                    counted.insert(envelope_id.clone(), mark);
                }
                Ok(None) => {}
                Err(error) => tracing::debug!(code = error.code(), "a secret's writes could not be counted"),
            }
        }
        if let Err(error) = self.mark_landing(&counted).await {
            tracing::debug!(code = error.code(), "a landing's mark keeps no count of writes");
        }
    }

    async fn unmark_landing(&self, envelope_ids: &[String]) -> Result<(), AdapterError> {
        if envelope_ids.is_empty() {
            return Ok(());
        }
        let mut txn = self.state.begin().await.map_err(state_error)?;
        for envelope_id in envelope_ids {
            txn.delete(&RowKey::Held(landing_key(envelope_id)))
                .await
                .map_err(state_error)?;
        }
        txn.commit().await.map_err(state_error)?;
        let mut marking = lock(&self.marking);
        let mut taken = lock(&self.taken);
        for envelope_id in envelope_ids {
            marking.remove(envelope_id);
            // A value kept for a mark that ended never goes back under a later one.
            if let Some(reference) = reference_of(envelope_id) {
                taken.remove(&reference);
            }
        }
        Ok(())
    }

    // Each marked secret of a record goes back when the record points where it was taken from or where its envelope
    // was sealed for, and is then unmarked; one whose record points elsewhere stays out and marked, its envelope held
    // back by `records`, until the record points there again however it gets there. A mark whose envelope does not open
    // now stays, so the missing secret is never read as a deletion.
    async fn settle_landing(
        &self,
        kind: Kind,
        parent_id: Uuid,
        record_id: &str,
        marked: &Marks,
        bases: &HashMap<String, Value>,
    ) -> Result<(), AdapterError> {
        let Some(adapter) = self.parent(kind) else {
            return Ok(());
        };
        let current = stored(adapter, ScopeName::Personal, record_id).await?;
        self.settle_record((kind, parent_id, record_id), current.as_ref(), marked, bases)
            .await
    }

    // `settle_landing` for the record as its store holds it now, None when it is gone.
    async fn settle_record(
        &self,
        (kind, parent_id, record_id): (Kind, Uuid, &str),
        current: Option<&LocalRecord>,
        marked: &Marks,
        bases: &HashMap<String, Value>,
    ) -> Result<(), AdapterError> {
        let mut settled = Vec::new();
        let mut outcome = Ok(());
        for secret in self.secrets.kinds(kind) {
            let Some(envelope) = envelope_of(kind, record_id, &secret) else {
                continue;
            };
            let envelope_id = envelope.to_wire();
            let Some(mark) = marked.get(&envelope_id) else {
                continue;
            };
            let reference = SecretRef {
                parent: kind,
                parent_id,
                secret,
            };
            let taken = lock(&self.taken).remove(&reference).unwrap_or_default();
            let back = self
                .put_back(
                    (&envelope, &envelope_id),
                    &reference,
                    current,
                    (&taken, mark),
                    bases.get(&envelope_id),
                )
                .await;
            match back {
                Ok(Settled::Done) => settled.push(envelope_id),
                Ok(Settled::Out) => {}
                Err(error) => {
                    lock(&self.taken).entry(reference).or_default().extend(taken);
                    outcome = Err(error);
                    break;
                }
            }
        }
        self.unmark_landing(&settled).await?;
        outcome
    }

    // Each open mark settled now, what stays marked returned. A mark stays while its record points elsewhere, so each
    // read settles all of them from one read of each parent's store, and one whose copy is gone or another ends first,
    // whatever its kind and whether a store here keeps it: a mark never outlives the copy it was taken under (0121).
    async fn settle_landings(&self, bases: &HashMap<String, Value>) -> Result<Marks, AdapterError> {
        let mut marked = self.landings().await?;
        let stale: Vec<String> = marked
            .iter()
            .filter(|(envelope_id, mark)| !keeps_copy(mark, bases.get(*envelope_id)))
            .map(|(envelope_id, _)| envelope_id.clone())
            .collect();
        self.unmark_landing(&stale).await?;
        for envelope_id in &stale {
            marked.remove(envelope_id);
        }
        let mut records: HashMap<Kind, HashSet<String>> = HashMap::new();
        for (parent, parent_id, _) in marked.keys().filter_map(|envelope_id| parse_envelope_id(envelope_id)) {
            records.entry(parent).or_default().insert(parent_id.to_owned());
        }
        if records.is_empty() {
            return Ok(marked);
        }
        for (parent, record_ids) in records {
            let Some(adapter) = self.parent(parent) else {
                continue;
            };
            // A store that cannot be read now keeps every mark of its records.
            let local = match adapter.records_named(ScopeName::Personal, &record_ids).await {
                Ok(local) => local,
                Err(error) => {
                    tracing::debug!(code = error.code(), "a secret a landing took out is not back yet");
                    continue;
                }
            };
            let held: HashMap<&str, &LocalRecord> = local
                .records
                .iter()
                .map(|record| (record.record_id.as_str(), record))
                .collect();
            for record_id in &record_ids {
                let Some(parent_id) = parse_uuid(record_id).filter(|_| !local.unreadable.contains(record_id)) else {
                    continue;
                };
                let current = held.get(record_id.as_str()).copied();
                if let Err(error) = self
                    .settle_record((parent, parent_id, record_id), current, &marked, bases)
                    .await
                {
                    tracing::debug!(code = error.code(), "a secret a landing took out is not back yet");
                }
            }
        }
        self.landings().await
    }

    // The value taken out when the record still points where it did, else the envelope's: it was taken out only while
    // it equalled the envelope's, and goes back where the record pointed or where the envelope was sealed for, from the
    // copy the landing found and no other. Nothing is left to put back once the record is gone, the store holds the
    // secret again, or the envelope is gone or another copy since, as when a newer one landed (0117).
    async fn put_back(
        &self,
        (envelope, envelope_id): (&EnvelopeId, &str),
        reference: &SecretRef,
        current: Option<&LocalRecord>,
        (taken, mark): (&[Taken], &Mark),
        base: Option<&Value>,
    ) -> Result<Settled, AdapterError> {
        let Some(current) = current else {
            return Ok(Settled::Done);
        };
        if self.secrets.load(reference).await?.is_some() {
            return Ok(Settled::Done);
        }
        // Written since the landing was done with it, though missing again: the person saved and cleared it, which a
        // read in between would have seen as theirs (0121). A count that went back was lost, which tells nothing.
        if let Some(seen) = mark.writes
            && self.secrets.writes(reference).await?.is_some_and(|now| now > seen)
        {
            return Ok(Settled::Done);
        }
        let dest = destination(reference.parent, &reference.secret, &current.fields);
        if let Some(taken) = taken.iter().rev().find(|taken| taken.dest == dest) {
            self.secrets.store(reference, &taken.value).await?;
            return Ok(Settled::Done);
        }
        let Some(base) = base.filter(|base| keeps_copy(mark, Some(base))) else {
            return Ok(Settled::Done);
        };
        let Some(known) = self.known(envelope, envelope_id, base).await else {
            return Err(unreadable("an envelope that does not open now"));
        };
        if known.dest != dest && mark.held.as_ref() != Some(&dest) {
            // A move back that took nothing out has nothing to keep.
            return Ok(if mark.held.is_some() {
                Settled::Out
            } else {
                Settled::Done
            });
        }
        let opened = self
            .keys
            .open_personal_envelope(envelope.clone(), base.clone(), None)
            .await
            .map_err(|error: SyncError| unreadable(error.code()))?;
        self.secrets.store(reference, &opened.secret).await?;
        Ok(Settled::Done)
    }

    // The live bases of these envelopes only, read one by one, as a pull lands each record.
    async fn bases_of(&self, envelope_ids: &[String]) -> Result<HashMap<String, Value>, AdapterError> {
        let mut out = HashMap::new();
        if envelope_ids.is_empty() {
            return Ok(out);
        }
        let mut txn = self.state.begin().await.map_err(state_error)?;
        for envelope_id in envelope_ids {
            let key = RecordKey::new(ScopeName::Personal, Kind::SecretEnvelope, envelope_id.clone());
            if let Some(Row::Base(base)) = txn.get(&RowKey::Base(key)).await.map_err(state_error)?
                && base.deleted.is_none()
                && let Some(fields) = base.fields
            {
                out.insert(envelope_id.clone(), fields);
            }
        }
        Ok(out)
    }

    // The live envelopes the server and this device last agreed on.
    async fn bases(&self) -> Result<HashMap<String, Value>, AdapterError> {
        let mut txn = self.state.begin().await.map_err(state_error)?;
        let rows = txn
            .scan(&RowRange::ScopeKind(
                Table::Bases,
                ScopeName::Personal,
                KindName::of(Kind::SecretEnvelope),
            ))
            .await
            .map_err(state_error)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Base(base) if base.deleted.is_none() => base.fields.map(|fields| (base.key.record_id, fields)),
                _ => None,
            })
            .collect())
    }

    // What `fields` holds, from memory or by opening it. A copy the keys will not open holds nothing this device can
    // compare, so the secret is sealed again.
    async fn known(&self, envelope: &EnvelopeId, record_id: &str, fields: &Value) -> Option<Known> {
        for cache in [&self.opened, &self.sealed] {
            if let Some(known) = lock(cache).get(record_id).filter(|known| known.sealed == *fields) {
                return Some(known.clone());
            }
        }
        match self
            .keys
            .open_personal_envelope(envelope.clone(), fields.clone(), None)
            .await
        {
            Ok(opened) => {
                let known = Known {
                    sealed: fields.clone(),
                    secret: digest(&opened.secret),
                    dest: opened.dest,
                    kv: opened.kv,
                };
                lock(&self.opened).insert(record_id.to_owned(), known.clone());
                Some(known)
            }
            Err(error) => {
                tracing::debug!(code = error.code(), "a held envelope did not open to compare");
                None
            }
        }
    }

    // The sealed copy that stands for `secret` sealed for `dest`: the base when it holds both under the version
    // written now, else a copy sealed here. None while this device cannot seal.
    async fn current(
        &self,
        envelope: &EnvelopeId,
        record_id: &str,
        secret: &SecretString,
        dest: &Value,
        base: Option<&Value>,
        version: Option<Version>,
    ) -> Option<Value> {
        let print = digest(secret);
        if let Some(base) = base
            && self
                .known(envelope, record_id, base)
                .await
                .is_some_and(|known| known.holds(&print, dest, version))
        {
            return Some(base.clone());
        }
        // Sealed once and kept until it goes up, so a pass that sends it again sends the same request.
        if let Some(known) = lock(&self.sealed)
            .get(record_id)
            .filter(|known| known.holds(&print, dest, version))
        {
            return Some(known.sealed.clone());
        }
        let version = version?;
        match self
            .keys
            .seal_personal_envelope(envelope.clone(), secret.clone(), dest.clone())
            .await
        {
            Ok(sealed) => {
                let kv = sealed
                    .get("kv")
                    .and_then(Value::as_u64)
                    .and_then(|kv| u32::try_from(kv).ok())
                    .and_then(|kv| Version::new(kv).ok())
                    .unwrap_or(version);
                lock(&self.sealed).insert(
                    record_id.to_owned(),
                    Known {
                        sealed: sealed.clone(),
                        secret: print,
                        dest: dest.clone(),
                        kv,
                    },
                );
                Some(sealed)
            }
            Err(error) => {
                tracing::debug!(code = error.code(), "a secret waits for keys that seal it");
                None
            }
        }
    }

    fn forget(&self, record_id: &str) {
        lock(&self.opened).remove(record_id);
        lock(&self.sealed).remove(record_id);
    }

    // The parent kind's records as this device's store holds them now, read once per write.
    async fn parents_read<'r>(
        &self,
        parent: Kind,
        read: &'r mut HashMap<Kind, LocalRecords>,
    ) -> Result<Option<&'r LocalRecords>, AdapterError> {
        let Some(adapter) = self.parent(parent) else {
            return Ok(None);
        };
        if let Entry::Vacant(slot) = read.entry(parent) {
            slot.insert(adapter.records(ScopeName::Personal).await?);
        }
        Ok(read.get(&parent))
    }

    // The parent's fields and standing as this device's store holds them now.
    async fn parent_record(
        &self,
        parent: Kind,
        parent_id: &str,
        read: &mut HashMap<Kind, LocalRecords>,
    ) -> Result<Option<LocalRecord>, AdapterError> {
        Ok(self.parents_read(parent, read).await?.and_then(|records| {
            records
                .records
                .iter()
                .find(|record| record.record_id == parent_id)
                .cloned()
        }))
    }

    // A pulled envelope lands only on the record it was sealed for, as this device holds it: a destination changed
    // since, by the person here or by a pull that waits for them, is the approval case 0044 requires (0056, At use).
    // True once the store holds the secret.
    async fn take(
        &self,
        record_id: &str,
        fields: &Value,
        read: &mut HashMap<Kind, LocalRecords>,
    ) -> Result<bool, AdapterError> {
        let Some((parent, parent_id, secret)) = parse_envelope_id(record_id) else {
            return Err(unreadable("an envelope id this build does not read"));
        };
        let (Some(id), Some(envelope)) = (parse_uuid(parent_id), envelope_of(parent, parent_id, &secret)) else {
            return Err(unreadable("an envelope of a record no store here holds"));
        };
        if !self.keeps(parent, &secret) {
            return Err(unreadable("a secret this device does not keep"));
        }
        let Some(record) = self.parent_record(parent, parent_id, read).await? else {
            return Err(unreadable("the envelope's record is not on this device"));
        };
        // A record this device keeps to itself takes nothing a pull brings (0054, Rules for both providers).
        if record.standing == Standing::LocalOnly {
            return Ok(false);
        }
        if record.standing != Standing::Syncs {
            return Err(unreadable("the envelope's record has no standing yet"));
        }
        let opened = self
            .keys
            .open_personal_envelope(envelope, fields.clone(), None)
            .await
            .map_err(|error: SyncError| unreadable(error.code()))?;
        if destination(parent, &secret, &record.fields) != opened.dest {
            return Err(unreadable("the record points elsewhere than the secret was sealed for"));
        }
        let reference = SecretRef {
            parent,
            parent_id: id,
            secret,
        };
        self.secrets
            .store(&reference, &opened.secret)
            .await
            .map_err(|error| unreadable(error.code()))?;
        lock(&self.sealed).remove(record_id);
        lock(&self.opened).insert(
            record_id.to_owned(),
            Known {
                sealed: fields.clone(),
                secret: digest(&opened.secret),
                dest: opened.dest,
                kv: opened.kv,
            },
        );
        Ok(true)
    }

    // The person removed the secret on another device, or its record. A profile's record goes first in the same pull,
    // and its secrets stay for the app, which hands them to each connection here still using the profile before it
    // deletes them, as the device that deleted the profile did for its own (0107).
    async fn remove(&self, record_id: &str, read: &mut HashMap<Kind, LocalRecords>) -> Result<(), AdapterError> {
        self.forget(record_id);
        let Some((parent, parent_id, secret)) = parse_envelope_id(record_id) else {
            return Ok(());
        };
        let Some(id) = parse_uuid(parent_id).filter(|_| self.keeps(parent, &secret)) else {
            return Ok(());
        };
        if matches!(parent, Kind::SshProfile | Kind::CredentialProfile) {
            let held = self.parents_read(parent, read).await?.is_some_and(|records| {
                records.records.iter().any(|record| record.record_id == parent_id)
                    || records.unreadable.iter().any(|unreadable| unreadable == parent_id)
            });
            if !held {
                return Ok(());
            }
        }
        let reference = SecretRef {
            parent,
            parent_id: id,
            secret,
        };
        self.secrets
            .delete(&reference)
            .await
            .map_err(|error| unreadable(error.code()))
    }
}

// The records each parent store holds, by id, and the ids it cannot read.
#[derive(Default)]
struct Parents {
    held: HashSet<(Kind, String)>,
    unreadable: HashSet<(Kind, String)>,
}

// What `records` reads once beside the parents.
struct Reading {
    landings: Marks,
    restored: HashSet<(Kind, Uuid)>,
    version: Option<Version>,
}

enum Listed {
    // Its sealed copy, or the base it is held back as.
    Copy(Value),
    // A secret the store or the keys cannot read now, which is no deletion.
    Unreadable,
    // Not listed: the person removed the secret, none ever synced, or a restored copy's secret has no envelope to stand
    // for it.
    Unlisted,
}

#[async_trait]
impl RecordAdapter for EnvelopeAdapter {
    fn kind(&self) -> Kind {
        Kind::SecretEnvelope
    }

    fn store(&self) -> &str {
        SECRETS_STORE
    }

    // A refill would let the server's copy win over a secret this device holds, as no move of personal data does
    // (0054, Moving between providers), and would hold a refused envelope as a refill's, never as one waiting for its
    // record (0076).
    fn refills(&self) -> bool {
        false
    }

    // A team's envelopes are its library's secrets, which this store does not keep.
    fn serves(&self, scope: ScopeName) -> bool {
        scope == ScopeName::Personal
    }

    async fn identity(&self) -> Result<StoreStamp, AdapterError> {
        Ok(STAMP)
    }

    async fn records(&self, scope: ScopeName) -> Result<LocalRecords, AdapterError> {
        let mut out = LocalRecords::default();
        if scope != ScopeName::Personal {
            return Ok(out);
        }
        // Each record and its secrets as one save left them, never a destination from before it and a secret after.
        let _held = self.secrets.hold().await;
        let bases = self.bases().await?;
        let reading = Reading {
            landings: self.settle_landings(&bases).await?,
            restored: self.restored().await?,
            version: self.keys.personal_envelope_version().await.unwrap_or_else(|error| {
                tracing::debug!(code = error.code(), "no version to seal personal secrets under");
                None
            }),
        };
        let mut parents = Parents::default();
        let mut listed: HashSet<String> = HashSet::new();
        for adapter in &self.parents {
            let parent = adapter.kind();
            let kinds = self.secrets.kinds(parent);
            let local = adapter.records(scope).await?;
            parents
                .unreadable
                .extend(local.unreadable.iter().map(|id| (parent, id.clone())));
            for record in local.records {
                parents.held.insert((parent, record.record_id.clone()));
                let Some(parent_id) = parse_uuid(&record.record_id) else {
                    continue;
                };
                for secret in &kinds {
                    let Some(envelope) = envelope_of(parent, &record.record_id, secret) else {
                        continue;
                    };
                    let record_id = envelope.to_wire();
                    let base = bases.get(&record_id);
                    listed.insert(record_id.clone());
                    // A record that stays on the device keeps its envelope where it is: neither sent nor deleted.
                    if record.standing != Standing::Syncs {
                        if let Some(base) = base {
                            out.records.push(LocalRecord {
                                record_id,
                                fields: base.clone(),
                                standing: record.standing,
                            });
                        }
                        continue;
                    }
                    let reference = SecretRef {
                        parent,
                        parent_id,
                        secret: secret.clone(),
                    };
                    match self
                        .listing(&reference, (&envelope, &record_id), &record.fields, base, &reading)
                        .await
                    {
                        Listed::Copy(fields) => out.records.push(LocalRecord {
                            record_id,
                            fields,
                            standing: Standing::Syncs,
                        }),
                        Listed::Unreadable => out.unreadable.push(record_id),
                        Listed::Unlisted => {
                            listed.remove(&record_id);
                        }
                    }
                }
            }
        }
        for record_id in bases.keys().filter(|record_id| !listed.contains(*record_id)) {
            if !gone(self, &parents, &reading.restored, record_id) {
                out.unreadable.push(record_id.clone());
            }
        }
        out.unreadable.sort();
        out.records.sort_by(|a, b| a.record_id.cmp(&b.record_id));
        Ok(out)
    }

    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        if scope != ScopeName::Personal {
            return Err(unreadable("an envelope outside the personal scope"));
        }
        // A record a save changes between the check and the write would take a secret sealed for where it pointed.
        let _held = self.secrets.hold().await;
        // A landing a crash left open settles before an envelope lands on its record.
        let bases = self.bases().await?;
        let open = self.settle_landings(&bases).await?;
        let mut read = HashMap::new();
        let mut ended = Vec::new();
        for change in changes {
            match change {
                LocalChange::Put { record_id, fields } => {
                    if self.take(&record_id, &fields, &mut read).await? {
                        ended.push(record_id);
                    }
                }
                LocalChange::Delete { record_id } => {
                    self.remove(&record_id, &mut read).await?;
                    ended.push(record_id);
                }
            }
        }
        // The store holds the secret again, or the copy the mark was taken under goes with this pull, so its mark ends
        // here rather than at a read of the store that a pass with no push never makes (0117, 0121).
        ended.retain(|envelope_id| open.contains_key(envelope_id));
        self.unmark_landing(&ended).await?;
        Ok(STAMP)
    }

    async fn tombstones_pushed(&self, _scope: ScopeName, _record_ids: Vec<String>) -> Result<(), AdapterError> {
        Ok(())
    }

    // The app saves no record or secret from the first secret a landing takes out to the last one back.
    async fn landing_hold(&self) -> Option<Box<dyn Send>> {
        Some(self.secrets.hold().await)
    }

    // A pull that moves a record's destination takes its synced secrets out of the store before the record lands, so
    // no moment shows the new destination with the old secret. Each one is marked in the state file first, so a crash
    // or a stop before `parent_landed` holds its envelope back. A store that cannot let go of a secret gets back what
    // it gave up, and the record is held (0114, A pulled destination does not take a stored secret).
    async fn parent_landing(
        &self,
        scope: ScopeName,
        kind: Kind,
        record_id: &str,
        fields: &Value,
    ) -> Result<(), AdapterError> {
        let Some((parent_id, adapter)) = self.landing_parent(scope, kind, record_id) else {
            return Ok(());
        };
        let current = stored(adapter, scope, record_id).await?;
        let moving = self.moving((kind, parent_id, record_id), current.as_ref(), fields);
        let ids: Vec<String> = moving.iter().map(|moving| moving.envelope.to_wire()).collect();
        let bases = self.bases_of(&ids).await?;
        let retyped = current
            .as_ref()
            .is_some_and(|current| turns_password_to_key(&current.fields, fields));
        // Marked only where something goes back: a secret the store holds now, which a refused write or a crash
        // returns, or a move back to where its envelope was sealed for. A secret never synced stays with its record,
        // as on 0.88, but for a password that would become a file's key or the reverse (0150), and one the person
        // removed stays removed.
        let mut plan = Vec::new();
        let mut unsynced = Vec::new();
        for Moving {
            reference,
            envelope,
            held,
            landing,
        } in moving
        {
            let envelope_id = envelope.to_wire();
            let Some(base) = bases.get(&envelope_id) else {
                if let Some(held) = held.filter(|_| retyped && reference.secret == SecretKind::Password) {
                    unsynced.push((reference, held));
                }
                continue;
            };
            let value = self
                .secrets
                .load(&reference)
                .await
                .map_err(|error| unreadable(error.code()))?;
            let known = self.known(&envelope, &envelope_id, base).await;
            // Only the value that synced leaves, which its envelope gives back after a crash. One changed here waits to
            // go up first, so the record is held until a later pull.
            if let Some(value) = &value
                && known.as_ref().is_none_or(|known| known.secret != digest(value))
            {
                return Err(unreadable("a secret changed here waits to go up"));
            }
            let back = known.is_some_and(|known| known.dest == landing);
            if value.is_some() || back {
                plan.push((reference, envelope_id, held, value));
            }
        }
        for (reference, held) in unsynced {
            self.drop_unsynced(reference, held)
                .await
                .map_err(|error| unreadable(error.code()))?;
        }
        if plan.is_empty() {
            return Ok(());
        }
        // Where the record pointed goes in the mark only with a secret taken out: a move back takes nothing, and its
        // envelope's secret goes back only where it was sealed for.
        let marked: Marks = plan
            .iter()
            .map(|(_, envelope_id, held, value)| {
                let mark = Mark {
                    held: held.clone().filter(|_| value.is_some()),
                    under: bases.get(envelope_id).cloned(),
                    writes: None,
                };
                (envelope_id.clone(), mark)
            })
            .collect();
        let marked = self.mark_landing(&marked).await?;
        let references: Vec<(String, SecretRef)> = plan
            .iter()
            .map(|(reference, envelope_id, _, _)| (envelope_id.clone(), reference.clone()))
            .collect();
        for (reference, envelope_id, held, value) in plan {
            let Some(value) = value else {
                continue;
            };
            if let Err(error) = self.secrets.delete(&reference).await {
                // The record still points where it did, so each secret taken out goes back.
                if let Err(error) = self.settle_landing(kind, parent_id, record_id, &marked, &bases).await {
                    tracing::warn!(
                        code = error.code(),
                        "a secret taken out for a move could not go back yet"
                    );
                }
                return Err(unreadable(error.code()));
            }
            lock(&self.sealed).remove(&envelope_id);
            if let Some(dest) = held {
                lock(&self.taken)
                    .entry(reference)
                    .or_default()
                    .push(Taken { dest, value });
            }
        }
        self.count_writes(&marked, &references).await;
        Ok(())
    }

    async fn parent_retyping(
        &self,
        scope: ScopeName,
        kind: Kind,
        record_id: &str,
        fields: &Value,
    ) -> Result<(), AdapterError> {
        let Some((parent_id, adapter)) = self.landing_parent(scope, kind, record_id) else {
            return Ok(());
        };
        let secret = SecretKind::Password;
        if kind != Kind::Connection || !self.keeps(kind, &secret) {
            return Ok(());
        }
        let Some(current) = stored(adapter, scope, record_id)
            .await?
            .filter(|current| turns_password_to_key(&current.fields, fields))
        else {
            return Ok(());
        };
        let held = destination(kind, &secret, &current.fields);
        let reference = SecretRef {
            parent: kind,
            parent_id,
            secret: secret.clone(),
        };
        if self
            .secrets
            .load(&reference)
            .await
            .map_err(|error| unreadable(error.code()))?
            .is_none()
        {
            return Ok(());
        }
        // An envelope from before passwords were off is marked, so once they are on again the password that left here
        // is no removal the person made.
        if let Some(envelope) = envelope_of(kind, record_id, &secret) {
            let envelope_id = envelope.to_wire();
            let bases = self.bases_of(std::slice::from_ref(&envelope_id)).await?;
            if let Some(base) = bases.get(&envelope_id) {
                let mark = Mark {
                    held: Some(held.clone()),
                    under: Some(base.clone()),
                    writes: None,
                };
                self.mark_landing(&Marks::from([(envelope_id, mark)])).await?;
            }
        }
        self.drop_unsynced(reference, held)
            .await
            .map_err(|error| unreadable(error.code()))
    }

    // After the store took a pulled copy of a record, or refused it: each secret its landing marked goes back where the
    // record points now, or stays out (`settle_landing`). An error keeps the mark, and the next pass settles it.
    async fn parent_landed(&self, scope: ScopeName, kind: Kind, record_id: &str) -> Result<(), AdapterError> {
        let Some((parent_id, adapter)) = self.landing_parent(scope, kind, record_id) else {
            return Ok(());
        };
        let password = SecretRef {
            parent: kind,
            parent_id,
            secret: SecretKind::Password,
        };
        self.return_unsynced(password, adapter, scope, record_id).await?;
        // Only a landing this run marked; one a crash left is settled by `records` and `apply`.
        let marked: Marks = {
            let marking = lock(&self.marking);
            self.secrets
                .kinds(kind)
                .iter()
                .filter_map(|secret| envelope_of(kind, record_id, secret))
                .filter_map(|envelope| {
                    let envelope_id = envelope.to_wire();
                    marking.get(&envelope_id).map(|mark| (envelope_id, mark.clone()))
                })
                .collect()
        };
        if marked.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = marked.keys().cloned().collect();
        let bases = self.bases_of(&ids).await?;
        self.settle_landing(kind, parent_id, record_id, &marked, &bases).await
    }
}

// The record as its store holds it now; None when it is gone. One its store cannot read is neither.
async fn stored(
    adapter: &Arc<dyn RecordAdapter>,
    scope: ScopeName,
    record_id: &str,
) -> Result<Option<LocalRecord>, AdapterError> {
    let named = HashSet::from([record_id.to_owned()]);
    let local = adapter.records_named(scope, &named).await?;
    if local.unreadable.iter().any(|id| id == record_id) {
        return Err(unreadable("a record its store cannot read now"));
    }
    Ok(local.records.into_iter().find(|record| record.record_id == record_id))
}

// Whether a base the parents' secrets did not list stands for a secret removed here: its record is gone, or the
// record is here and the device keeps that secret kind but no longer holds it. A kind this device does not keep, a
// record it cannot read, a record a restore left or lost and an id it does not read are sent back unchanged, never
// deleted.
fn gone(adapter: &EnvelopeAdapter, parents: &Parents, restored: &HashSet<(Kind, Uuid)>, record_id: &str) -> bool {
    let Some((parent, parent_id, secret)) = parse_envelope_id(record_id) else {
        return false;
    };
    let key = (parent, parent_id.to_owned());
    if adapter.parent(parent).is_none()
        || parents.unreadable.contains(&key)
        || parse_uuid(parent_id).is_some_and(|id| restored.contains(&(parent, id)))
    {
        return false;
    }
    !parents.held.contains(&key) || adapter.keeps(parent, &secret)
}
