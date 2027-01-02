use std::collections::HashSet;

use async_trait::async_trait;
use serde_json::Value;
use tablepro_records::Kind;
use uuid::Uuid;

use super::error::AdapterError;
use super::ids::ScopeName;
use super::state::Standing;

// One kind's bridge to its core store (0054, Adapters). Dirty state is the diff of `records` against the bases, so a
// write the journal missed is found on the next pass.
#[async_trait]
pub trait RecordAdapter: Send + Sync {
    fn kind(&self) -> Kind;

    // The store whose identity puts this kind into refill when it changes (0054, Store identity).
    fn store(&self) -> &str;

    // A store with no identity of its own, as the device's secret store, never puts its kind into refill, the first
    // time a state file meets it included: a pull merges against what it holds.
    fn refills(&self) -> bool {
        true
    }

    // A kind several scopes share can have a store for some of them only, as the personal envelopes; the engine leaves
    // a scope this answers false for to the store that serves it, or to none.
    fn serves(&self, scope: ScopeName) -> bool {
        let _ = scope;
        true
    }

    // Whether this device's list was read and has no such connection. A saved query linked to one shows in no window.
    fn connection_gone(&self, connection: Uuid) -> bool {
        let _ = connection;
        false
    }

    async fn identity(&self) -> Result<StoreStamp, AdapterError>;

    // Every record the store holds of this kind in `scope` as wire fields, the ids it holds but cannot read, and for a
    // create-once kind the tombstones it keeps until they are pushed. A team library kind has one set per team.
    async fn records(&self, scope: ScopeName) -> Result<LocalRecords, AdapterError>;

    // What `records` holds of these ids. A store too large to read whole for a pass that names a few records, as the
    // history, reads them by id (0105).
    async fn records_named(&self, scope: ScopeName, ids: &HashSet<String>) -> Result<LocalRecords, AdapterError> {
        let mut local = self.records(scope).await?;
        local.records.retain(|record| ids.contains(&record.record_id));
        local.unreadable.retain(|id| ids.contains(id));
        local.tombstones.retain(|id| ids.contains(id));
        Ok(local)
    }

    // Which of the deletions the next `apply` writes the provider named as made on another device, until `records` is
    // read again. Any other, as a record a full fetch no longer listed or one that leaves with the account, proves no
    // deletion, so a store keeps what the device alone holds for it.
    fn deleted_elsewhere(&self, record_ids: &[String]) {
        let _ = record_ids;
    }

    // Writes what a pull of `scope` settled, in one store write, and answers the identity after it.
    async fn apply(&self, scope: ScopeName, changes: Vec<LocalChange>) -> Result<StoreStamp, AdapterError>;

    // As `apply`, keeping `held` until the write lands, even past a caller that was dropped: the policy read a Team
    // Library write is checked under (0055).
    async fn apply_holding(
        &self,
        scope: ScopeName,
        changes: Vec<LocalChange>,
        held: Box<dyn Send>,
    ) -> Result<StoreStamp, AdapterError> {
        let applied = self.apply(scope, changes).await;
        drop(held);
        applied
    }

    // A create-once kind's tombstones the provider took, which the store drops.
    async fn tombstones_pushed(&self, scope: ScopeName, record_ids: Vec<String>) -> Result<(), AdapterError>;

    // Who last wrote each live record a pull brought and when, after the store took the page: on the service the
    // writer the server names for the caller's role (0051, Pull). Only a store that shows it keeps it.
    async fn pulled_writers(&self, scope: ScopeName, writers: Vec<PulledWriter>) -> Result<(), AdapterError> {
        let _ = (scope, writers);
        Ok(())
    }

    // Held by the pull from `parent_landing` through the record's store write to `parent_landed`, so the app saves no
    // record or secret in between. The two calls take no hold of their own.
    async fn landing_hold(&self) -> Option<Box<dyn Send>> {
        None
    }

    // A pulled copy of a record whose secrets this store keeps is about to land with `fields`: each synced secret sealed
    // for where the copy no longer points leaves the store first. An error holds the record, as a store refusal does
    // (0114, A pulled destination does not take a stored secret).
    async fn parent_landing(
        &self,
        scope: ScopeName,
        kind: Kind,
        record_id: &str,
        fields: &Value,
    ) -> Result<(), AdapterError> {
        let _ = (scope, kind, record_id, fields);
        Ok(())
    }

    // As `parent_landing` where passwords stay off sync, so each secret is the device's own and follows its record
    // (0114). Only a password whose record takes one of another kind leaves: a server's password would become a file's
    // key or an access token, or the reverse (0150).
    async fn parent_retyping(
        &self,
        scope: ScopeName,
        kind: Kind,
        record_id: &str,
        fields: &Value,
    ) -> Result<(), AdapterError> {
        let _ = (scope, kind, record_id, fields);
        Ok(())
    }

    // The record's store took the copy `parent_landing` was asked about, or refused it: a secret for where the record
    // points now comes back, the one taken out or the one its envelope was sealed for. One for where it no longer points
    // stays out, its envelope held back, until the record points there again (0117). An error keeps the secret out and
    // its envelope held back until a later pass puts it back.
    async fn parent_landed(&self, scope: ScopeName, kind: Kind, record_id: &str) -> Result<(), AdapterError> {
        let _ = (scope, kind, record_id);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PulledWriter {
    pub record_id: String,
    // None when the server names no one to this caller.
    pub name: Option<String>,
    // Milliseconds since the Unix epoch.
    pub at_ms: i64,
}

// A store's generation id and write sequence. A new generation is a restored, replaced or copied file; a lower
// sequence went back in time. Either puts the store's kinds into refill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StoreStamp {
    pub generation: Uuid,
    pub sequence: u64,
}

impl StoreStamp {
    pub fn needs_refill(self, seen: Self) -> bool {
        self.generation != seen.generation || self.sequence < seen.sequence
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalRecords {
    pub records: Vec<LocalRecord>,
    pub unreadable: Vec<String>,
    pub tombstones: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRecord {
    pub record_id: String,
    pub fields: Value,
    // Local only and sample connections never leave the device.
    pub standing: Standing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalChange {
    Put { record_id: String, fields: Value },
    Delete { record_id: String },
}

// Each app's settings, which it keeps its own way (0054, Adapters): the categories of its platform's registry in
// `tablepro_records::settings`, each as one JSON document. The `<platform>_settings` adapter sits over it.
#[async_trait]
pub trait HostSettings: Send + Sync {
    fn kind(&self) -> Kind;

    // Every category the host holds a value for. One its platform's registry does not name, such as a newer build's,
    // comes back as it was applied, unchanged, so the diff never reads its absence as a deletion (0066, Rules). One the
    // host holds and cannot read comes back with no document, and the others still sync (0105).
    async fn categories(&self) -> Result<Vec<SettingsDocument>, AdapterError>;

    // None removes the category's synced document, as a deleted theme.
    async fn apply(&self, category: String, document: Option<Value>) -> Result<(), AdapterError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsDocument {
    pub category: String,
    pub document: Option<Value>,
}
