// The `history_entry` kind (0051, Kinds; 0054, Providers, History) over the core's query history in `history.db`: one
// entry per run under its random id, its plaintext the `entry` the engine seals at push time. An entry is created once,
// so a prune by the retention drops it here and pushes nothing; only a deletion the person made goes up, from the
// tombstone the store keeps until it is pushed. The history of a Local only connection stays on the device (0051,
// What syncs), and so does every run the core's rules would have kept out of history, whichever app recorded it: an
// Apple app records through the store with no driver to read its statements, and an older build's history may hold
// one that carries a password.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tablepro_core::sql_syntax::{HistoryRecording, SqlGrammar};
use tablepro_records::Kind;
use tablepro_records::record_id::{self, uuid_id};
use tablepro_storage::query_history::{
    Entry, HistoryTombstone, MAX_QUERY_BYTES, NewEntry, Outcome, RunDetails, RunSource, StatementType,
};
use tablepro_storage::{QueryHistory, StorageError};
use uuid::Uuid;

use super::blocking;
use super::saved_queries::{from_millis, integer, millis, optional, record_uuid, reference, text, unreadable};
use super::settings::ConnectionStanding;
use crate::api::adapter::{LocalChange, LocalRecord, LocalRecords, RecordAdapter, StoreStamp};
use crate::api::error::{AdapterError, StateError};
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::state::{Row, RowKey, RowRange, Standing, StateStore, Table};

// A store of its own, so a restore of it refills the history alone (0060 as amended).
pub const HISTORY_STORE: &str = "history.db";

fn store_error(error: StorageError) -> AdapterError {
    AdapterError::Store {
        store: HISTORY_STORE.to_owned(),
        detail: error.to_string(),
    }
}

fn state_error(error: StateError) -> AdapterError {
    AdapterError::Store {
        store: HISTORY_STORE.to_owned(),
        detail: error.to_string(),
    }
}

pub struct HistoryAdapter {
    history: QueryHistory,
    connections: Arc<dyn ConnectionStanding>,
    // The state file whose standing rows name the connections this device kept off sync (0054, Rules for both
    // providers).
    state: Option<Arc<dyn StateStore>>,
    // Each entry's verdict with the digest of the engine and statement it was given for: reading every statement on
    // every pass would lex the whole history each time, and a host can put another run back under a removed id.
    may_leave: Mutex<HashMap<Uuid, ([u8; 32], bool)>>,
}

fn digest(entry: &Entry) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(entry.driver_id.as_bytes());
    hasher.update([0]);
    hasher.update(entry.query.as_bytes());
    hasher.finalize().into()
}

impl HistoryAdapter {
    pub fn new(history: QueryHistory, connections: Arc<dyn ConnectionStanding>) -> Self {
        Self {
            history,
            connections,
            state: None,
            may_leave: Mutex::default(),
        }
    }

    #[must_use]
    pub fn recording(mut self, state: Arc<dyn StateStore>) -> Self {
        self.state = Some(state);
        self
    }

    // The verdicts of these entries, read for the ones not judged before as they are now. A read of the whole history
    // keeps only its entries' verdicts; a read of a few adds theirs.
    async fn judged(&self, entries: &[Entry], whole: bool) -> Result<HashMap<Uuid, bool>, AdapterError> {
        let held = self.may_leave.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mut known: HashMap<Uuid, ([u8; 32], bool)> = HashMap::with_capacity(entries.len());
        let mut unjudged = Vec::new();
        for entry in entries {
            let print = digest(entry);
            match held.get(&entry.record_id) {
                Some((seen, verdict)) if *seen == print => {
                    known.insert(entry.record_id, (print, *verdict));
                }
                _ => unjudged.push((entry.record_id, print, entry.driver_id.clone(), entry.query.clone())),
            }
        }
        if !unjudged.is_empty() {
            let judged = blocking(move || {
                unjudged
                    .into_iter()
                    .map(|(id, print, engine, query)| (id, (print, may_leave(&engine, &query))))
                    .collect::<Vec<_>>()
            })
            .await?;
            known.extend(judged);
        }
        let verdicts = known.iter().map(|(id, (_, verdict))| (*id, *verdict)).collect();
        let mut held = self.may_leave.lock().unwrap_or_else(PoisonError::into_inner);
        if whole {
            *held = known;
        } else {
            held.extend(known);
        }
        Ok(verdicts)
    }

    fn local(&self, entries: &[Entry], may_leave: &HashMap<Uuid, bool>) -> Vec<LocalRecord> {
        entries
            .iter()
            .map(|entry| LocalRecord {
                record_id: uuid_id(entry.record_id),
                fields: entry_fields(entry),
                standing: match may_leave.get(&entry.record_id) {
                    Some(true) => self.connections.standing(entry.connection_id),
                    _ => Standing::LocalOnly,
                },
            })
            .collect()
    }

    // The person's deletions that go up, and those that wait while their connection's standing is not known: listed as
    // held, so the engine neither sends them nor lets their base go. A deletion of a connection that does not sync
    // stays on the device, as the Mac's sync boundary holds one, so its tombstone goes now. A deleted connection's
    // runs are judged by the state file (`deleted_connections_runs`).
    async fn deletions_going_up(&self) -> Result<(Vec<String>, Vec<String>), AdapterError> {
        let mut going = Vec::new();
        let mut waiting = Vec::new();
        let mut staying = Vec::new();
        let mut of_deleted = Vec::new();
        for tombstone in self.history.tombstones().await.map_err(store_error)? {
            let connection = tombstone.connection_id;
            match self.connections.standing(connection) {
                Standing::Syncs => going.push(uuid_id(tombstone.record_id)),
                Standing::LocalOnly => staying.push(tombstone.record_id),
                Standing::Unknown if self.connections.gone(connection) => of_deleted.push(tombstone),
                Standing::Unknown => waiting.push(uuid_id(tombstone.record_id)),
            }
        }
        for (record_id, goes) in self.deleted_connections_runs(of_deleted).await? {
            if goes {
                going.push(uuid_id(record_id));
            } else {
                staying.push(record_id);
            }
        }
        if !staying.is_empty() {
            self.history.drop_tombstones(&staying).await.map_err(store_error)?;
        }
        Ok((going, waiting))
    }

    // A run of a deleted connection: its deletion goes up only when the state file holds the run as on the server and
    // never recorded the connection as kept off sync. Any other never left this device, or was not its to sync, so its
    // deletion stays here (0054, Rules for both providers); with no state file, nothing says it left.
    async fn deleted_connections_runs(
        &self,
        tombstones: Vec<HistoryTombstone>,
    ) -> Result<Vec<(Uuid, bool)>, AdapterError> {
        let Some(state) = self.state.as_ref().filter(|_| !tombstones.is_empty()) else {
            return Ok(tombstones
                .into_iter()
                .map(|tombstone| (tombstone.record_id, false))
                .collect());
        };
        let mut txn = state.begin().await.map_err(state_error)?;
        let kept_off: HashSet<Uuid> = txn
            .scan(&RowRange::ScopeKind(
                Table::Standing,
                ScopeName::Personal,
                KindName::of(Kind::Connection),
            ))
            .await
            .map_err(state_error)?
            .into_iter()
            .filter_map(|row| match row {
                Row::Standing(row) if row.standing != Standing::Syncs => Uuid::parse_str(&row.key.record_id).ok(),
                _ => None,
            })
            .collect();
        let mut judged = Vec::with_capacity(tombstones.len());
        for tombstone in tombstones {
            let key = RecordKey::new(ScopeName::History, Kind::HistoryEntry, uuid_id(tombstone.record_id));
            let on_server = matches!(
                txn.get(&RowKey::Base(key)).await.map_err(state_error)?,
                Some(Row::Base(base)) if base.deleted.is_none()
            );
            judged.push((
                tombstone.record_id,
                on_server && !kept_off.contains(&tombstone.connection_id),
            ));
        }
        Ok(judged)
    }
}

// Whether a run may leave the device: its engine's rules keep it in the history, and the core holds rules for that
// engine. One whose engine the core does not know stays, since nothing has read it for a secret.
pub fn may_leave(engine: &str, query: &str) -> bool {
    SqlGrammar::of_engine(engine).is_some_and(|grammar| grammar.history_recording(query) == HistoryRecording::Record)
}

pub fn entry_fields(entry: &Entry) -> Value {
    let mut fields = json!({
        "query": entry.query,
        "connection_id": uuid_id(entry.connection_id),
        "connection_name": entry.connection_name,
        "database_type": entry.driver_id,
        "executed_at": millis(entry.executed_at),
        "succeeded": entry.success,
        "cancelled": entry.cancelled,
    });
    if let Some(duration) = entry.duration_us {
        fields["duration_us"] = json!(duration);
    }
    if let Some(rows) = entry.rows_affected {
        fields["row_count"] = json!(rows);
    }
    if let Some(error) = &entry.error {
        fields["error"] = json!(error);
    }
    // The fingerprint is the app's reading with its own grammar, so it stays on the device.
    let details = &entry.details;
    for (member, value) in [
        ("database", details.database.as_deref().map(|text| json!(text))),
        ("schema", details.schema.as_deref().map(|text| json!(text))),
        ("source", details.source.map(|source| json!(source.as_str()))),
        (
            "statement_type",
            details.statement_type.map(|kind| json!(kind.as_str())),
        ),
        ("first_row_us", details.first_row_us.map(|micros| json!(micros))),
        ("server_us", details.server_us.map(|micros| json!(micros))),
    ] {
        if let Some(value) = value {
            fields[member] = value;
        }
    }
    fields
}

fn flag(fields: &Value, member: &str) -> Result<bool, AdapterError> {
    optional(fields, member, Value::as_bool).map(Option::unwrap_or_default)
}

// None for an entry this store cannot hold: one with no connection, no time or a query past the store's cap.
pub fn entry_from(record_id: &str, fields: &Value) -> Result<Option<NewEntry>, AdapterError> {
    record_id::check(Kind::HistoryEntry, record_id).map_err(|_| unreadable("a history id that is not a UUIDv4"))?;
    let (Some(query), Some(connection_id), Some(executed_at)) = (
        text(fields, "query")?,
        reference(fields, "connection_id")?,
        integer(fields, "executed_at")?,
    ) else {
        return Ok(None);
    };
    if query.len() > MAX_QUERY_BYTES {
        return Ok(None);
    }
    let outcome = if flag(fields, "succeeded")? {
        Outcome::Success
    } else if flag(fields, "cancelled")? {
        Outcome::Cancelled
    } else {
        Outcome::Error(text(fields, "error")?.unwrap_or_default())
    };
    Ok(Some(NewEntry {
        record_id: record_uuid(record_id)?,
        query,
        driver_id: text(fields, "database_type")?.unwrap_or_default(),
        connection_id,
        connection_name: text(fields, "connection_name")?.unwrap_or_default(),
        executed_at: from_millis(executed_at),
        duration_us: integer(fields, "duration_us")?,
        rows_affected: integer(fields, "row_count")?,
        outcome,
        // A source or statement type a newer build named reads as none.
        details: RunDetails {
            database: text(fields, "database")?,
            schema: text(fields, "schema")?,
            source: text(fields, "source")?.as_deref().and_then(RunSource::parse),
            statement_type: text(fields, "statement_type")?
                .as_deref()
                .and_then(StatementType::parse),
            first_row_us: integer(fields, "first_row_us")?,
            server_us: integer(fields, "server_us")?,
            fingerprint: None,
        },
    }))
}

#[async_trait]
impl RecordAdapter for HistoryAdapter {
    fn kind(&self) -> Kind {
        Kind::HistoryEntry
    }

    fn store(&self) -> &str {
        HISTORY_STORE
    }

    async fn identity(&self) -> Result<StoreStamp, AdapterError> {
        let identity = self.history.identity().await.map_err(store_error)?;
        Ok(StoreStamp {
            generation: identity.generation,
            sequence: identity.sequence,
        })
    }

    async fn records(&self, scope: ScopeName) -> Result<LocalRecords, AdapterError> {
        if scope != ScopeName::History {
            return Ok(LocalRecords::default());
        }
        let entries = self.history.entries().await.map_err(store_error)?;
        let may_leave = self.judged(&entries, true).await?;
        let (tombstones, waiting) = self.deletions_going_up().await?;
        Ok(LocalRecords {
            records: self.local(&entries, &may_leave),
            unreadable: waiting,
            tombstones,
        })
    }

    // A pass that names a few entries, or a page of them, reads those by id, not the whole history.
    async fn records_named(&self, scope: ScopeName, ids: &HashSet<String>) -> Result<LocalRecords, AdapterError> {
        if scope != ScopeName::History {
            return Ok(LocalRecords::default());
        }
        let wanted: Vec<Uuid> = ids.iter().filter_map(|id| record_uuid(id).ok()).collect();
        let entries = self.history.entries_of(&wanted).await.map_err(store_error)?;
        let may_leave = self.judged(&entries, false).await?;
        let (mut tombstones, mut waiting) = self.deletions_going_up().await?;
        tombstones.retain(|id| ids.contains(id));
        waiting.retain(|id| ids.contains(id));
        Ok(LocalRecords {
            records: self.local(&entries, &may_leave),
            unreadable: waiting,
            tombstones,
        })
    }

    // A pulled entry the store cannot hold, or that the rules keep out of history, is left out: an entry absent from
    // the store pushes nothing, so the engine lets its base go as it does after a prune. A deletion a pull brings
    // leaves no tombstone.
    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError> {
        if scope != ScopeName::History || changes.is_empty() {
            return self.identity().await;
        }
        let mut entries = Vec::new();
        let mut gone: Vec<Uuid> = Vec::new();
        for change in changes {
            match change {
                LocalChange::Put { record_id, fields } => match entry_from(&record_id, &fields) {
                    Ok(Some(entry)) => entries.push(entry),
                    Ok(None) | Err(_) => tracing::debug!("a pulled history entry this store cannot hold is left out"),
                },
                LocalChange::Delete { record_id } => match record_uuid(&record_id) {
                    Ok(id) => gone.push(id),
                    Err(_) => tracing::debug!("a pulled history deletion of an id this store never holds"),
                },
            }
        }
        if !gone.is_empty() {
            self.history.remove(&gone).await.map_err(store_error)?;
        }
        let entries = blocking(move || {
            entries
                .into_iter()
                .filter(|entry| may_leave(&entry.driver_id, &entry.query))
                .collect::<Vec<_>>()
        })
        .await?;
        if !entries.is_empty() {
            self.history.put(&entries).await.map_err(store_error)?;
        }
        self.identity().await
    }

    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError> {
        if scope != ScopeName::History {
            return Ok(());
        }
        let ids: Vec<Uuid> = record_ids.iter().filter_map(|id| record_uuid(id).ok()).collect();
        self.history.drop_tombstones(&ids).await.map_err(store_error)
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
