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
    // The envelopes this run marked as landing and has not settled, each with where its record pointed.
    marking: Mutex<Marks>,
}

struct Taken {
    dest: Value,
    value: SecretString,
}

// Where a secret a landing took out stands once its record is read again.
enum PutBack {
    // Back in the store, or nothing is left to give back: the mark ends.
    Done,
    // Still out, as its record points elsewhere than the envelope was sealed for: the mark stays.
    Out,
}

// A landing in progress, kept in the state file before any secret leaves the store: a held row beside the envelope's
// own id, which no pull offers again and which leaves an envelope held for its record as it is. It keeps where the
// record pointed, so a crash before the record's write puts the synced value back there. Until it is settled, `records`
// holds the envelope back, so a missing secret is no deletion.
const LANDING: &str = "#landing";

// Each marked envelope, with where its record pointed when the landing took its secret out.
type Marks = HashMap<String, Option<Value>>;

// A landing mark is this adapter's bookkeeping, no record the person can act on, so the status neither counts nor lists
// it.
pub fn is_landing_mark(key: &RecordKey) -> bool {
    key.kind == KindName::of(Kind::SecretEnvelope) && key.record_id.ends_with(LANDING)
}

fn landing_key(envelope_id: &str) -> RecordKey {
    RecordKey::new(
        ScopeName::Personal,
        Kind::SecretEnvelope,
        format!("{envelope_id}{LANDING}"),
    )
}

fn landing_row(envelope_id: &str, held: Option<&Value>) -> HeldRow {
    let key = landing_key(envelope_id);
    HeldRow {
        reason: HeldReason::Unreadable,
        record: PulledRecord {
            kind: KindName::of(Kind::SecretEnvelope),
            record_id: key.record_id.clone(),
            tag: ChangeTag::Service(String::new()),
            fields: held.map(|held| serde_json::json!({ "held": held })),
            fields_json: None,
            deleted: None,
            service: None,
        },
        key,
    }
}

// The envelope a landing row stands for, and where its record pointed.
fn landing_of(row: &HeldRow) -> Option<(String, Option<Value>)> {
    if row.key.kind != KindName::of(Kind::SecretEnvelope) || row.record.fields_json.is_some() {
        return None;
    }
    let envelope_id = row.key.record_id.strip_suffix(LANDING)?;
    let held = row
        .record
        .fields
        .as_ref()
        .and_then(|fields| fields.get("held"))
        .cloned();
    Some((envelope_id.to_owned(), held))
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

    // The parents whose store holds copies a restore left that no refill replaced yet (0114, A store in refill).
    async fn restored(&self) -> Result<Restored, AdapterError> {
        let mut txn = self.state.begin().await.map_err(state_error)?;
        let held = txn
            .scan(&RowRange::Scope(Table::Held, ScopeName::Personal))
            .await
            .map_err(state_error)?
            .into_iter()
            .filter_map(|row| match row {
                Row::Held(row) if row.reason == HeldReason::RefusedInRefill => {
                    let kind = row.key.kind.known().filter(|kind| PARENTS.contains(kind))?;
                    Some((kind, parse_uuid(&row.key.record_id)?))
                }
                _ => None,
            })
            .collect();
        let owed = txn
            .scan(&RowRange::Table(Table::StoresKinds))
            .await
            .map_err(state_error)?
            .into_iter()
            .filter_map(|row| match row {
                Row::StoresKind(row) => self
                    .parents
                    .iter()
                    .find(|adapter| adapter.store() == row.store && KindName::of(adapter.kind()) == row.kind)
                    .map(|adapter| adapter.kind()),
                _ => None,
            })
            .collect();
        Ok(Restored { held, owed })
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
        let restored = reading.restored.contains(reference.parent, reference.parent_id);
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
    // nothing out has nothing newer to say.
    async fn mark_landing(&self, marks: &Marks) -> Result<Marks, AdapterError> {
        if marks.is_empty() {
            return Ok(Marks::new());
        }
        let mut txn = self.state.begin().await.map_err(state_error)?;
        let mut kept = Marks::new();
        for (envelope_id, held) in marks {
            let open = match txn
                .get(&RowKey::Held(landing_key(envelope_id)))
                .await
                .map_err(state_error)?
            {
                Some(Row::Held(row)) => landing_of(&row).and_then(|(_, held)| held),
                _ => None,
            };
            let held = held.clone().or(open);
            txn.put(Row::Held(landing_row(envelope_id, held.as_ref())))
                .await
                .map_err(state_error)?;
            kept.insert(envelope_id.clone(), held);
        }
        txn.commit().await.map_err(state_error)?;
        lock(&self.marking).extend(kept.clone());
        Ok(kept)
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
        for envelope_id in envelope_ids {
            marking.remove(envelope_id);
        }
        Ok(())
    }

    // Each marked secret of a record goes back when the record points where it was taken from or where its envelope
    // was sealed for, and is then unmarked. One whose record points elsewhere stays out and keeps its mark, its envelope
    // held back by `records`, until its record points where the envelope was sealed for again, by a pull, a restore or
    // an edit here. A mark whose envelope does not open now stays, so the missing secret is never read as a deletion.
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
        let mut settled = Vec::new();
        let mut out = Vec::new();
        let mut outcome = Ok(());
        for secret in self.secrets.kinds(kind) {
            let Some(envelope) = envelope_of(kind, record_id, &secret) else {
                continue;
            };
            let envelope_id = envelope.to_wire();
            let Some(held) = marked.get(&envelope_id) else {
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
                    current.as_ref(),
                    (&taken, held.as_ref()),
                    bases.get(&envelope_id),
                )
                .await;
            match back {
                Ok(PutBack::Done) => settled.push(envelope_id),
                Ok(PutBack::Out) => {
                    if held.is_some() {
                        out.push(envelope_id);
                    }
                }
                Err(error) => {
                    lock(&self.taken).entry(reference).or_default().extend(taken);
                    outcome = Err(error);
                    break;
                }
            }
        }
        self.unmark_landing(&settled).await?;
        self.keep_out(&out).await?;
        outcome
    }

    // A secret that stays out once its record landed elsewhere keeps its mark, which no longer names where the record
    // pointed: from then on it goes back only where its envelope was sealed for, as a pulled envelope lands.
    async fn keep_out(&self, envelope_ids: &[String]) -> Result<(), AdapterError> {
        if envelope_ids.is_empty() {
            return Ok(());
        }
        let mut txn = self.state.begin().await.map_err(state_error)?;
        for envelope_id in envelope_ids {
            txn.put(Row::Held(landing_row(envelope_id, None)))
                .await
                .map_err(state_error)?;
        }
        txn.commit().await.map_err(state_error)?;
        let mut marking = lock(&self.marking);
        for envelope_id in envelope_ids {
            if let Some(held) = marking.get_mut(envelope_id) {
                *held = None;
            }
        }
        Ok(())
    }

    // Each landing a crash, a stop or a failed write left unsettled, settled now; what stays marked is returned.
    async fn settle_landings(&self, bases: &HashMap<String, Value>) -> Result<Marks, AdapterError> {
        let marked = self.landings().await?;
        let records: HashSet<(Kind, String)> = marked
            .keys()
            .filter_map(|envelope_id| parse_envelope_id(envelope_id))
            .map(|(parent, parent_id, _)| (parent, parent_id.to_owned()))
            .collect();
        if records.is_empty() {
            return Ok(marked);
        }
        for (parent, record_id) in records {
            let Some(parent_id) = parse_uuid(&record_id) else {
                continue;
            };
            if let Err(error) = self.settle_landing(parent, parent_id, &record_id, &marked, bases).await {
                tracing::debug!(code = error.code(), "a secret a landing took out is not back yet");
            }
        }
        self.landings().await
    }

    // The value taken out when the record still points where it did, else the envelope's: it was taken out only while
    // it equalled the envelope's, and goes back where the record pointed or where the envelope was sealed for. Nothing
    // is left to give back once the record or the envelope is gone or the store holds a secret again.
    async fn put_back(
        &self,
        (envelope, envelope_id): (&EnvelopeId, &str),
        reference: &SecretRef,
        current: Option<&LocalRecord>,
        (taken, held): (&[Taken], Option<&Value>),
        base: Option<&Value>,
    ) -> Result<PutBack, AdapterError> {
        let Some(current) = current else {
            return Ok(PutBack::Done);
        };
        if self.secrets.load(reference).await?.is_some() {
            return Ok(PutBack::Done);
        }
        let dest = destination(reference.parent, &reference.secret, &current.fields);
        if let Some(taken) = taken.iter().rev().find(|taken| taken.dest == dest) {
            self.secrets.store(reference, &taken.value).await?;
            return Ok(PutBack::Done);
        }
        let Some(base) = base else {
            return Ok(PutBack::Done);
        };
        let Some(known) = self.known(envelope, envelope_id, base).await else {
            return Err(unreadable("an envelope that does not open now"));
        };
        if known.dest != dest && held != Some(&dest) {
            return Ok(PutBack::Out);
        }
        let opened = self
            .keys
            .open_personal_envelope(envelope.clone(), base.clone(), None)
            .await
            .map_err(|error: SyncError| unreadable(error.code()))?;
        self.secrets.store(reference, &opened.secret).await?;
        Ok(PutBack::Done)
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
    async fn take(
        &self,
        record_id: &str,
        fields: &Value,
        read: &mut HashMap<Kind, LocalRecords>,
    ) -> Result<(), AdapterError> {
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
            return Ok(());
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
        Ok(())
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
    restored: Restored,
    version: Option<Version>,
}

// The copies a restore left in the parents' stores: each one a store in refill refused, which the engine holds under its
// local id and never sends, and every record of a kind whose store still owes its refill (0066, Per-kind refills).
struct Restored {
    held: HashSet<(Kind, Uuid)>,
    owed: HashSet<Kind>,
}

impl Restored {
    fn contains(&self, parent: Kind, parent_id: Uuid) -> bool {
        self.owed.contains(&parent) || self.held.contains(&(parent, parent_id))
    }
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
        self.settle_landings(&bases).await?;
        let mut read = HashMap::new();
        for change in changes {
            match change {
                LocalChange::Put { record_id, fields } => self.take(&record_id, &fields, &mut read).await?,
                LocalChange::Delete { record_id } => self.remove(&record_id, &mut read).await?,
            }
        }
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
        let mut moving = Vec::new();
        for secret in self.secrets.kinds(kind) {
            let Some(envelope) = envelope_of(kind, record_id, &secret) else {
                continue;
            };
            let held = current
                .as_ref()
                .map(|current| destination(kind, &secret, &current.fields));
            let landing = destination(kind, &secret, fields);
            if held.as_ref() == Some(&landing) {
                continue;
            }
            let reference = SecretRef {
                parent: kind,
                parent_id,
                secret,
            };
            moving.push((reference, envelope, held, landing));
        }
        let ids: Vec<String> = moving.iter().map(|(_, envelope, _, _)| envelope.to_wire()).collect();
        let bases = self.bases_of(&ids).await?;
        // Marked only where something goes back: a secret the store holds now, which a refused write or a crash
        // returns, or a move back to where its envelope was sealed for. A secret never synced stays with its record,
        // as on 0.88, and one the person removed stays removed.
        let mut plan = Vec::new();
        for (reference, envelope, held, landing) in moving {
            let envelope_id = envelope.to_wire();
            let Some(base) = bases.get(&envelope_id) else {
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
        if plan.is_empty() {
            return Ok(());
        }
        // Where the record pointed goes in the mark only with a secret taken out: a move back takes nothing, and its
        // envelope's secret goes back only where it was sealed for.
        let marked: Marks = plan
            .iter()
            .map(|(_, envelope_id, held, value)| (envelope_id.clone(), held.clone().filter(|_| value.is_some())))
            .collect();
        let marked = self.mark_landing(&marked).await?;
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
        Ok(())
    }

    // After the store took a pulled copy of a record, or refused it: each secret its landing marked goes back where the
    // record points now, or stays out (`settle_landing`). An error keeps the mark, and the next pass settles it.
    async fn parent_landed(&self, scope: ScopeName, kind: Kind, record_id: &str) -> Result<(), AdapterError> {
        let Some((parent_id, _)) = self.landing_parent(scope, kind, record_id) else {
            return Ok(());
        };
        // Only a landing this run marked; one a crash left is settled by `records` and `apply`.
        let marked: Marks = {
            let marking = lock(&self.marking);
            self.secrets
                .kinds(kind)
                .iter()
                .filter_map(|secret| envelope_of(kind, record_id, secret))
                .filter_map(|envelope| {
                    let envelope_id = envelope.to_wire();
                    marking.get(&envelope_id).map(|held| (envelope_id, held.clone()))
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
fn gone(adapter: &EnvelopeAdapter, parents: &Parents, restored: &Restored, record_id: &str) -> bool {
    let Some((parent, parent_id, secret)) = parse_envelope_id(record_id) else {
        return false;
    };
    let key = (parent, parent_id.to_owned());
    if adapter.parent(parent).is_none()
        || parents.unreadable.contains(&key)
        || parse_uuid(parent_id).is_some_and(|id| restored.contains(parent, id))
    {
        return false;
    }
    !parents.held.contains(&key) || adapter.keeps(parent, &secret)
}
