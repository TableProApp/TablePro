// The verified delete of an owner's Team Library data: the store file, then every library record of the team scopes
// in this state file, each read back to show it went. This state database marks the owner first and clears its own
// mark last, so a delete a crash or a failure cut off keeps Team Library off here, after a restart too, until it
// finishes; another database's mark stays for its own rows (K8t leftover: one marker per state database).
//
// A stop holds back passes, not this: Sign Out deletes through the service of the sign-in that ended, which the app
// closes as the sign-out lands.

use std::sync::atomic::Ordering;

use tablepro_records::Kind;

use super::super::library_seal::bare_floor;
use super::super::{ServiceSync, begin};
use super::{library_kind, team_of};
use crate::api::error::{StateError, SyncError};
use crate::api::ids::ScopeName;
use crate::api::state::{Row, RowKey, RowRange, SealedFloorRow, StateFiles, StateIdentity, Table};
use crate::api::team_library::TeamLibraryError;

// The tables that hold a record's data or what waits on it. Scope rows keep their cursor and key version, which hold
// nothing of the library: a store that starts over refills from a snapshot.
const LIBRARY_TABLES: [Table; 8] = [
    Table::Bases,
    Table::PendingBases,
    Table::Standing,
    Table::Held,
    Table::Deferred,
    Table::Refused,
    Table::Approvals,
    Table::Conflicts,
];

const STORE: &str = "team_library.json";

fn failed(error: &SyncError) -> SyncError {
    tracing::warn!(code = error.code(), "the team library delete stopped short");
    TeamLibraryError::DeleteFailed {
        detail: error.to_string(),
    }
    .into()
}

// A team's envelopes are its library's secrets, kept in the same store: a base left behind with no copy in the store
// would read as this device's deletion of every team password once the team is back (0101).
fn library_row(row: &Row, only: &[ScopeName]) -> bool {
    let key = match row {
        Row::Base(row) | Row::PendingBase(row) => &row.key,
        Row::Standing(row) => &row.key,
        Row::Held(row) => &row.key,
        Row::Deferred(row) => &row.key,
        Row::Refused(row) => &row.key,
        Row::Approval(row) => &row.key,
        Row::Conflict(row) => &row.key,
        _ => return false,
    };
    team_of(key.scope).is_some()
        && (only.is_empty() || only.contains(&key.scope))
        && key.kind.known().is_some_and(|kind| {
            kind == Kind::SecretEnvelope || kind == Kind::LibraryState || library_kind(kind).is_some()
        })
}

// What stays of a floor once the team's rows go: which copy is too old, and nothing an item said. Without it a server
// could leave the team out of one scopes body and list it again unencrypted, or with older items (0152, On the device).
// A row with no copy stays too: it can be all that says the team is sealed. None for one that is left as it is.
fn bared(row: &Row, only: &[ScopeName]) -> Option<SealedFloorRow> {
    let Row::SealedFloor(floor) = row else {
        return None;
    };
    if team_of(floor.key.scope).is_none() || !(only.is_empty() || only.contains(&floor.key.scope)) {
        return None;
    }
    let bare = bare_floor(floor);
    (bare != *floor).then_some(bare)
}

// The state file of an account this device left for another: everything goes but what pins its teams, so a sign-in back
// to it sends a sealed team no plaintext (0152, On the device). A file that pins nothing, or that does not
// verify, goes whole.
pub async fn keep_team_pins(files: &dyn StateFiles, identity: StateIdentity) -> Result<(), StateError> {
    let state = match files.open(identity.clone()).await {
        Ok(state) => state,
        Err(StateError::Integrity | StateError::WrongIdentity) => return files.delete(identity).await,
        Err(error) => return Err(error),
    };
    let mut txn = state.begin().await?;
    let mut pins = Vec::new();
    for row in txn.scan(&RowRange::Table(Table::SealedFloors)).await? {
        match row {
            Row::SealedFloor(floor) if team_of(floor.key.scope).is_some() => pins.push(bare_floor(&floor)),
            _ => {}
        }
    }
    if pins.is_empty() {
        drop(txn);
        drop(state);
        return files.delete(identity).await;
    }
    for table in Table::SYNC.into_iter().filter(|table| *table != Table::Binding) {
        for row in txn.scan(&RowRange::Table(table)).await? {
            txn.delete(&row.key()).await?;
        }
    }
    txn.clear_key_tables().await?;
    for pin in pins {
        txn.put(Row::SealedFloor(pin)).await?;
    }
    txn.commit().await?;
    state.purge().await
}

impl ServiceSync {
    // A mark that cannot be written keeps nothing back: the delete goes ahead, and fails only if data stays behind.
    pub(super) async fn delete_all(&self) -> Result<(), SyncError> {
        if let Err(error) = self.keep_departures().await {
            tracing::warn!(
                code = error.code(),
                "a query a move deleted could not be kept in My Queries"
            );
        }
        self.team_library.off.store(true, Ordering::SeqCst);
        let database = self.database();
        let marked = self
            .store_write(move |store| store.mark_deleting_blocking(&database))
            .await;
        // With no mark to say the file is owed, this run owes it until it went. A mark that landed says so itself, and
        // once another database saw the file go it owes only this database's rows, whatever this run thought.
        self.team_library.file_owed.store(marked.is_err(), Ordering::SeqCst);
        if let Err(error) = marked {
            tracing::warn!(
                code = error.code(),
                "the team library delete goes ahead without its mark"
            );
        }
        self.finish_delete().await
    }

    // What this database's mark still owes: the store file unless a delete already saw it go, the state file's library
    // rows and the store's stamp, then the mark itself.
    pub(super) async fn finish_delete(&self) -> Result<(), SyncError> {
        let database = self.database();
        let finished = async {
            self.delete_store_file().await?;
            self.drop_library_rows(&[]).await?;
            self.store_write(move |store| store.clear_deleting_blocking(&database))
                .await
        }
        .await;
        finished.map_err(|error| failed(&error))?;
        self.team_library.off.store(false, Ordering::SeqCst);
        self.refresh_counts().await;
        Ok(())
    }

    // The owner's file, once per delete: a mark that already saw it go owes only its database's rows, so a database
    // finishing late never takes a file another sign-in has refilled since. A delete whose mark did not land owes the
    // file all the same.
    async fn delete_store_file(&self) -> Result<(), SyncError> {
        let (owed, database) = (self.team_library.file_owed.load(Ordering::SeqCst), self.database());
        self.store_write(move |store| store.delete_owed_blocking(&database, owed))
            .await?;
        self.team_library.file_owed.store(false, Ordering::SeqCst);
        Ok(())
    }

    // The name this state database's mark carries.
    pub(super) fn database(&self) -> String {
        crate::state::state_name(self.state.identity()).0
    }

    // Every library record of `only`, or of every team scope, and with all of them the store's stamp, so the store's
    // next copy refills from the team. Read back before it answers.
    pub(super) async fn drop_library_rows(&self, only: &[ScopeName]) -> Result<(), SyncError> {
        let mut txn = begin(&self.state).await?;
        for table in LIBRARY_TABLES {
            for row in txn.scan(&RowRange::Table(table)).await? {
                if library_row(&row, only) {
                    txn.delete(&row.key()).await?;
                }
            }
        }
        for row in txn.scan(&RowRange::Table(Table::SealedFloors)).await? {
            if let Some(bare) = bared(&row, only) {
                txn.put(Row::SealedFloor(bare)).await?;
            }
        }
        if only.is_empty() {
            txn.delete(&RowKey::Store(STORE.to_owned())).await?;
        }
        txn.commit().await?;
        self.state.purge().await?;
        let mut check = begin(&self.state).await?;
        for table in LIBRARY_TABLES {
            if check
                .scan(&RowRange::Table(table))
                .await?
                .iter()
                .any(|row| library_row(row, only))
            {
                return Err(TeamLibraryError::DeleteFailed {
                    detail: format!("the {} table still holds library records", table.name()),
                }
                .into());
            }
        }
        if check
            .scan(&RowRange::Table(Table::SealedFloors))
            .await?
            .iter()
            .any(|row| bared(row, only).is_some())
        {
            return Err(TeamLibraryError::DeleteFailed {
                detail: "the sealed_floors table still holds library items".to_owned(),
            }
            .into());
        }
        if only.is_empty() && check.get(&RowKey::Store(STORE.to_owned())).await?.is_some() {
            return Err(TeamLibraryError::DeleteFailed {
                detail: "the stores table still holds the library's stamp".to_owned(),
            }
            .into());
        }
        Ok(())
    }
}
