use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedRwLockReadGuard, RwLock};
use uuid::Uuid;

use crate::document::VersionedDocument;
use crate::error::StorageError;
use crate::journal::{ChangeJournal, JournalEntry, JournalSlot, RecordKind, RecordRef};
use crate::paths::StoragePaths;
use crate::store_identity::StoreIdentity;

#[cfg(test)]
mod tests;

// The account a Team Library store belongs to: the server's API origin and the account id on it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TeamLibraryOwner {
    pub origin: String,
    pub account_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamLibraryKind {
    Connection,
    Folder,
    Query,
}

impl TeamLibraryKind {
    pub fn record_kind(self) -> RecordKind {
        match self {
            Self::Connection => RecordKind::LibraryConnection,
            Self::Folder => RecordKind::LibraryFolder,
            Self::Query => RecordKind::LibraryQuery,
        }
    }
}

// One shared item as this device holds it. `id` is the client id the team stores, byte for byte and in its case (core
// ADR 0052, Team scope), and `fields` the item's JSON object in the bundle's schema, which this store does not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryItem {
    pub kind: TeamLibraryKind,
    pub id: String,
    pub fields: Value,
}

// A team envelope as sealed under the team key (core ADR 0056, Envelopes and history): its record id names the library
// connection and the secret, and `fields` are the ciphertext the server holds. Nothing here is plaintext.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryEnvelope {
    pub id: String,
    pub fields: Value,
}

// The envelope both sides last had, None when they had no password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryAgreed {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Value>,
}

// The place an envelope is sealed for that a later save left it at, None when it did not open then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryLeft {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryTeam {
    pub team_id: String,
    #[serde(default)]
    pub items: Vec<TeamLibraryItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub envelopes: Vec<TeamLibraryEnvelope>,
}

// An item by its kind and the id the team stores. Shipped Macs match ids without case, so a ref does too.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TeamLibraryRef {
    pub kind: TeamLibraryKind,
    pub id: String,
}

impl TeamLibraryRef {
    pub fn names(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.kind == kind && self.id.to_lowercase() == id.to_lowercase()
    }
}

// An item's fields as this device wrote or turned them down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryCopy {
    pub kind: TeamLibraryKind,
    pub id: String,
    pub fields: Value,
}

// An edit the library 0.88 kept, or one a team the account lost never took, against the version it was made on, until
// the team's next first pull.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryImported {
    pub kind: TeamLibraryKind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_fields: Option<Value>,
    // Of a team the account lost, whose version isn't this device's to keep: what the edit was made on, as a digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_digest: Option<String>,
    // None deletes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Value>,
    #[serde(default)]
    pub moved: bool,
    // Why the team cannot take it, listed until it is discarded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

// A password never sent to a team the account lost, still sealed under its key. The connection goes, so its name stays
// here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryLeftPassword {
    pub connection: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub envelopes: Vec<TeamLibraryLeftEnvelope>,
    // Why the team cannot take it, listed until it is discarded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryLeftEnvelope {
    pub id: String,
    pub fields: Value,
    // The digest of the team's envelope it replaces, None when the team had none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_digest: Option<String>,
}

// A conflict row a save leaves, both sides as the state file takes them, until it is there. With neither side, the save
// settled the one that was open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryQuestion {
    pub kind: TeamLibraryKind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mine: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theirs: Option<Value>,
}

// What a restore says of a value that waits for approval or was refused (core ADR 0161), until the state file has it.
// `kept` is this device's own value. With `answers` the restored one goes up over the team's; without, the restore
// changes nothing there and the value waits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryRestored {
    pub kind: TeamLibraryKind,
    pub id: String,
    pub field: String,
    pub kept: Value,
    pub answers: bool,
}

// A query or folder on its way between two places (core ADR 0157), or a move that is over and that the person has not
// read about yet. The digests say what each side held, so nothing is removed that the move did not see or did not write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryMove {
    pub kind: TeamLibraryKind,
    pub id: String,
    // Each a team, or None for My Queries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    // What the source said as the move read it, or as the person last picked over it.
    pub source: String,
    // The whole copy the move wrote to the target. None when the target already had one, which no undo takes away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrote: Option<String>,
    // What the target may say other than the source: the person edited it here, or picked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<String>,
    // What a folder held as its move began. An undo brings back these and leaves what was put in since.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brought: Vec<TeamLibraryRef>,
    // Why the move is over, until the person has read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    // The person took the move back while nobody knew whether the target has the copy. It goes from there once a pull
    // says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
}

impl TeamLibraryMove {
    pub fn names(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.kind == kind && self.id.to_lowercase() == id.to_lowercase()
    }
}

// A copy that the end of a move or an undo deleted here, with its text, until this device has seen that another copy of
// the item outlived the deletion (core ADR 0157).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryDeparted {
    pub kind: TeamLibraryKind,
    pub id: String,
    // The place it was deleted from: a team, or None for My Queries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    // The place whose copy the deletion counted on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relies_on: Option<String>,
    // As the place it was deleted from writes it.
    pub fields: Value,
}

impl TeamLibraryDeparted {
    pub fn names(&self, kind: TeamLibraryKind, id: &str) -> bool {
        self.kind == kind && self.id.to_lowercase() == id.to_lowercase()
    }
}

// What a save changes beside a team's items: what this device knows of each team, the moves between them, and the
// copies those deleted.
pub struct TeamLibraryLedger<'a> {
    pub locals: &'a mut Vec<TeamLibraryLocal>,
    pub moves: &'a mut Vec<TeamLibraryMove>,
    pub departed: &'a mut Vec<TeamLibraryDeparted>,
}

impl TeamLibraryLedger<'_> {
    pub fn local(&mut self, team_id: &str) -> &mut TeamLibraryLocal {
        local_in(self.locals, team_id)
    }
}

// What one save writes of a team's items and envelopes.
#[derive(Debug, Clone, Default)]
pub struct TeamLibrarySave {
    pub items: Vec<TeamLibraryItem>,
    pub removed_items: Vec<(TeamLibraryKind, String)>,
    pub envelopes: Vec<TeamLibraryEnvelope>,
    pub removed_envelopes: Vec<String>,
}

// What this device keeps of a team the account lost: the edits and passwords the team never took.
#[derive(Debug, Clone, Default)]
pub struct TeamLibraryLeavings {
    pub edits: Vec<TeamLibraryImported>,
    pub passwords: Vec<TeamLibraryLeftPassword>,
}

// Who last wrote an item the team holds and when, as the server named them to this account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryWriter {
    pub kind: TeamLibraryKind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub at_ms: i64,
}

// What only this device knows of a team, never synced: the team's name for an offline launch, its last pull, the items
// this device put there (so a later publish removes only those), the copies a publish wrote that the team has not taken
// yet, the copies Keep Theirs turned down, 0.88's edits still to apply, who last wrote each item, and the team's
// envelopes of a connection kept against a teammate's deletion, sealed as the team held them, for Keep Mine (core ADR
// 0085), the value both sides last had of each password that waits here while the team has a newer one (core ADR 0152),
// the passwords a save that moved their connection left for the old place, those the person set here that the team does
// not have yet, the questions a save raised and the reviews a restore answered that the state file does not have yet, whether sync already asked about the
// tunnel commands a build before core ADR 0126 kept out of the store, and the items a move put there, which a publish of
// everything leaves alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLibraryLocal {
    pub team_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_at_ms: Option<i64>,
    // The server took no change of the team when it last answered. False from a file that doesn't say.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pull_only: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub published: Vec<TeamLibraryRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claims: Vec<TeamLibraryCopy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declined: Vec<TeamLibraryCopy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<TeamLibraryImported>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writers: Vec<TeamLibraryWriter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_envelopes: Vec<TeamLibraryEnvelope>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agreed_envelopes: Vec<TeamLibraryAgreed>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_envelopes: Vec<TeamLibraryLeft>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set_envelopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<TeamLibraryQuestion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restored: Vec<TeamLibraryRestored>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tunnels_asked: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved_in: Vec<TeamLibraryRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_passwords: Vec<TeamLibraryLeftPassword>,
    // The items of a team the account lost are gone, and its rows in the state file still have to go.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leaving: bool,
}

impl TeamLibraryLocal {
    fn holds_nothing(&self) -> bool {
        *self
            == Self {
                team_id: self.team_id.clone(),
                ..Self::default()
            }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TeamLibraryDocument {
    owner: TeamLibraryOwner,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    store: Option<StoreIdentity>,
    #[serde(default)]
    teams: Vec<TeamLibraryTeam>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    local: Vec<TeamLibraryLocal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    moves: Vec<TeamLibraryMove>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    departed: Vec<TeamLibraryDeparted>,
}

impl VersionedDocument for TeamLibraryDocument {
    const KIND: &'static str = "team_library";
    const VERSION: u32 = 1;
}

// The Team Library items one account holds on this device, one file per (origin, account), so no item of one account
// is ever read for another (core ADR 0054, The state file, for the same rule). The file's name is a digest of the
// owner, so an id a server chose never names a path, and the owner is kept inside it: a file bound to another owner is
// refused. A write holds a lock file from its re-read to its rename, as the connection list does. A delete marks the
// owner first, and nothing reads the owner's file while the mark stands, so a delete cut off fails closed.
#[derive(Clone)]
pub struct TeamLibraryStore {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    owner: TeamLibraryOwner,
    lock: Mutex<()>,
    journal: JournalSlot,
    // Each write a caller hands to a blocking thread holds it for reading until the write returns.
    in_flight: Arc<RwLock<()>>,
}

// Taken before a write goes to a blocking thread and moved into it, so `settled` waits for a write its caller stopped
// waiting for, as a pass an engine's close drops.
pub type InFlight = OwnedRwLockReadGuard<()>;

impl TeamLibraryStore {
    pub fn new(paths: &StoragePaths, owner: TeamLibraryOwner) -> Self {
        Self {
            inner: Arc::new(Inner {
                path: Self::path_for(paths, &owner),
                owner,
                lock: Mutex::new(()),
                journal: JournalSlot::default(),
                in_flight: Arc::default(),
            }),
        }
    }

    pub fn path_for(paths: &StoragePaths, owner: &TeamLibraryOwner) -> PathBuf {
        let mut digest = Sha256::new();
        for part in [
            "tablepro/v1/team-library",
            owner.origin.as_str(),
            owner.account_id.as_str(),
        ] {
            digest.update(u32::try_from(part.len()).unwrap_or(u32::MAX).to_be_bytes());
            digest.update(part.as_bytes());
        }
        paths
            .state
            .join("team-library")
            .join(format!("{}.json", hex::encode(digest.finalize())))
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    pub fn owner(&self) -> &TeamLibraryOwner {
        &self.inner.owner
    }

    pub fn set_journal(&self, journal: Option<Arc<dyn ChangeJournal>>) {
        self.inner.journal.set(journal);
    }

    pub async fn in_flight(&self) -> InFlight {
        Arc::clone(&self.inner.in_flight).read_owned().await
    }

    // Returns once no write taken with `in_flight` is still running.
    pub async fn settled(&self) {
        drop(self.inner.in_flight.write().await);
    }

    // Beside the file and named after it, so it outlives the file it marks. The owner's marker is a cleanup's, which any
    // of the owner's state databases finishes; each database's own marker says what its delete still owes.
    fn marker(&self) -> PathBuf {
        marker_for(&self.inner.path)
    }

    fn database_marker(&self, database: &str) -> Result<PathBuf, StorageError> {
        if database.is_empty() || !database.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(StorageError::Schema(
                "a state database is named by letters and digits".to_owned(),
            ));
        }
        Ok(self.inner.path.with_extension(format!("{database}.{DELETING}")))
    }

    // Every database's marker of this owner, with what it still owes. One that cannot be read owes the store too, and
    // a folder that cannot be listed answers an error, which a caller takes as a delete still standing.
    fn database_markers(&self) -> Result<Vec<(PathBuf, bool)>, StorageError> {
        let (Some(folder), Some(stem)) = (self.inner.path.parent(), self.inner.path.file_stem()) else {
            return Ok(Vec::new());
        };
        let io = |source| StorageError::Io {
            path: folder.to_owned(),
            source,
        };
        let prefix = format!("{}.", stem.to_string_lossy());
        let suffix = format!(".{DELETING}");
        let entries = match std::fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(io(source)),
        };
        let mut markers = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(&prefix) && name.ends_with(&suffix) && name.len() > prefix.len() + suffix.len() {
                let owes_store = std::fs::read(entry.path()).map_or(true, |stage| stage != ROWS_OWED);
                markers.push((entry.path(), owes_store));
            }
        }
        Ok(markers)
    }

    // Nothing of the owner is read or written while a delete still owes the store file: the owner's marker stands, or
    // a database's marker has yet to see the file go. A marker that cannot be checked counts as standing.
    pub fn delete_pending_blocking(&self) -> bool {
        standing(&self.marker())
            || self
                .database_markers()
                .map_or(true, |markers| markers.iter().any(|(_, owes_store)| *owes_store))
    }

    // What `database`'s own delete still owes: its marker, or the owner's, stands.
    pub fn deleting_blocking(&self, database: &str) -> bool {
        standing(&self.marker()) || self.database_marker(database).map_or(true, |marker| standing(&marker))
    }

    pub fn mark_deleting_blocking(&self, database: &str) -> Result<(), StorageError> {
        let _held = self.lock();
        crate::fs::write_private_blocking(&self.database_marker(database)?, STORE_OWED)
    }

    // The owner's file and any write a crash left beside it while a delete still owes it, then each database's marker
    // moves on to owing only that database's rows. `database`'s own marker, once there, says what it owes; `owed`
    // stands for it only while none is there. Checked, deleted and moved on under the locks a write holds, so a
    // database finishing late never takes a file another has refilled since.
    pub fn delete_owed_blocking(&self, database: &str, owed: bool) -> Result<(), StorageError> {
        let _held = self.lock();
        let _file = lock_for_delete(&self.inner.path)?;
        let own = self.database_marker(database)?;
        let owed = owed && !standing(&own);
        if !owed && !self.delete_pending_blocking() {
            return Ok(());
        }
        delete_file_blocking(&self.inner.path)?;
        for (marker, owes_store) in self.database_markers()? {
            if owes_store {
                crate::fs::write_private_blocking(&marker, ROWS_OWED)?;
            }
        }
        Ok(())
    }

    // Only once `database`'s own rows of the owner are gone too; another database's marker stays for its own delete.
    pub fn clear_deleting_blocking(&self, database: &str) -> Result<(), StorageError> {
        let _held = self.lock();
        remove_verified(&self.database_marker(database)?)?;
        remove_verified(&self.marker())
    }

    pub fn locals_blocking(&self) -> Result<Vec<TeamLibraryLocal>, StorageError> {
        let _held = self.lock();
        Ok(self.read()?.local)
    }

    pub fn local_blocking(&self, team_id: &str) -> Result<TeamLibraryLocal, StorageError> {
        let _held = self.lock();
        Ok(local_of(self.read()?.local, team_id))
    }

    pub fn moves_blocking(&self) -> Result<Vec<TeamLibraryMove>, StorageError> {
        let _held = self.lock();
        Ok(self.read()?.moves)
    }

    pub fn departed_blocking(&self) -> Result<Vec<TeamLibraryDeparted>, StorageError> {
        let _held = self.lock();
        Ok(self.read()?.departed)
    }

    pub fn update_ledger_blocking(&self, change: impl FnOnce(&mut TeamLibraryLedger<'_>)) -> Result<(), StorageError> {
        self.write(|document| {
            change(&mut TeamLibraryLedger {
                locals: &mut document.local,
                moves: &mut document.moves,
                departed: &mut document.departed,
            });
            Vec::new()
        })
    }

    // Device-local state changes no item, so the journal hears nothing of it.
    pub fn update_local_blocking<T>(
        &self,
        team_id: &str,
        change: impl FnOnce(&mut TeamLibraryLocal) -> T,
    ) -> Result<T, StorageError> {
        let mut out = None;
        self.write(|document| {
            out = Some(change(local_mut(document, team_id)));
            Vec::new()
        })?;
        out.ok_or(StorageError::NotFound)
    }

    // What a pull said of each item's last writer, which replaces what this device held of it.
    pub fn record_writers_blocking(&self, team_id: &str, writers: Vec<TeamLibraryWriter>) -> Result<(), StorageError> {
        self.update_local_blocking(team_id, |local| {
            for writer in writers {
                local
                    .writers
                    .retain(|held| !(held.kind == writer.kind && held.id == writer.id));
                local.writers.push(writer);
            }
        })
    }

    pub fn teams_blocking(&self) -> Result<Vec<TeamLibraryTeam>, StorageError> {
        let _held = self.lock();
        Ok(self.read()?.teams)
    }

    pub fn team_blocking(&self, team_id: &str) -> Result<Option<TeamLibraryTeam>, StorageError> {
        let _held = self.lock();
        Ok(self.read()?.teams.into_iter().find(|team| team.team_id == team_id))
    }

    // None until the first write.
    pub fn identity_blocking(&self) -> Result<Option<StoreIdentity>, StorageError> {
        let _held = self.lock();
        Ok(self.read()?.store)
    }

    pub fn put_items_blocking(&self, team_id: &str, items: Vec<TeamLibraryItem>) -> Result<(), StorageError> {
        self.save_blocking(
            team_id,
            TeamLibrarySave {
                items,
                ..TeamLibrarySave::default()
            },
            |_| (),
        )
    }

    // Ids match exactly.
    pub fn remove_items_blocking(
        &self,
        team_id: &str,
        items: &[(TeamLibraryKind, String)],
    ) -> Result<(), StorageError> {
        self.save_blocking(
            team_id,
            TeamLibrarySave {
                removed_items: items.to_vec(),
                ..TeamLibrarySave::default()
            },
            |_| (),
        )
    }

    pub fn put_envelopes_blocking(
        &self,
        team_id: &str,
        envelopes: Vec<TeamLibraryEnvelope>,
    ) -> Result<(), StorageError> {
        self.save_blocking(
            team_id,
            TeamLibrarySave {
                envelopes,
                ..TeamLibrarySave::default()
            },
            |_| (),
        )
    }

    // Ids match exactly.
    pub fn remove_envelopes_blocking(&self, team_id: &str, ids: &[String]) -> Result<(), StorageError> {
        self.save_blocking(
            team_id,
            TeamLibrarySave {
                removed_envelopes: ids.to_vec(),
                ..TeamLibrarySave::default()
            },
            |_| (),
        )
    }

    // One write, so an app that dies leaves all of it or none. The journal hears of the items alone: an envelope goes
    // up with the pass its connection's write asks for.
    pub fn save_blocking(
        &self,
        team_id: &str,
        save: TeamLibrarySave,
        change: impl FnOnce(&mut TeamLibraryLocal),
    ) -> Result<(), StorageError> {
        self.save_with_ledger_blocking(team_id, save, |ledger| change(ledger.local(team_id)))
    }

    pub fn save_with_ledger_blocking(
        &self,
        team_id: &str,
        save: TeamLibrarySave,
        change: impl FnOnce(&mut TeamLibraryLedger<'_>),
    ) -> Result<(), StorageError> {
        if let Some(item) = save.items.iter().find(|item| !matches!(item.fields, Value::Object(_))) {
            return Err(StorageError::Schema(format!(
                "the fields of the team library {:?} item are not an object",
                item.kind
            )));
        }
        if save
            .envelopes
            .iter()
            .any(|envelope| !matches!(envelope.fields, Value::Object(_)))
        {
            return Err(StorageError::Schema(
                "the fields of a team envelope are not an object".to_owned(),
            ));
        }
        self.write(|document| {
            let local = local_mut(document, team_id);
            local.writers.retain(|writer| {
                !save
                    .removed_items
                    .iter()
                    .any(|(kind, id)| *kind == writer.kind && *id == writer.id)
            });
            change(&mut TeamLibraryLedger {
                locals: &mut document.local,
                moves: &mut document.moves,
                departed: &mut document.departed,
            });
            let team = team_mut(document, team_id);
            let mut deleted = Vec::new();
            team.items.retain(|held| {
                let gone = save
                    .removed_items
                    .iter()
                    .any(|(kind, id)| held.kind == *kind && held.id == *id);
                if gone {
                    deleted.push((held.kind.record_kind(), item_record(team_id, &held.id)));
                }
                !gone
            });
            let mut written = Vec::new();
            for item in save.items {
                let record = (item.kind.record_kind(), item_record(team_id, &item.id));
                match team
                    .items
                    .iter_mut()
                    .find(|held| held.kind == item.kind && held.id == item.id)
                {
                    Some(held) if *held == item => continue,
                    Some(held) => *held = item,
                    None => team.items.push(item),
                }
                written.push(record);
            }
            for envelope in save.envelopes {
                match team.envelopes.iter_mut().find(|held| held.id == envelope.id) {
                    Some(held) => *held = envelope,
                    None => team.envelopes.push(envelope),
                }
            }
            team.envelopes.retain(|held| !save.removed_envelopes.contains(&held.id));
            entries(written, deleted)
        })
    }

    // A team the account lost goes with every item and everything this device knew of it, but for what never went up.
    // False, and nothing written, once the team isn't as `seen` any more: `left` would miss an edit made since.
    pub fn leave_team_blocking(
        &self,
        team_id: &str,
        seen: Option<&TeamLibraryTeam>,
        left: TeamLibraryLeavings,
    ) -> Result<bool, StorageError> {
        let mut as_seen = false;
        self.write(|document| {
            as_seen = document.teams.iter().find(|team| team.team_id == team_id) == seen;
            if !as_seen {
                return Vec::new();
            }
            *local_mut(document, team_id) = TeamLibraryLocal {
                team_id: team_id.to_owned(),
                imports: left.edits,
                left_passwords: left.passwords,
                leaving: true,
                ..TeamLibraryLocal::default()
            };
            let mut deleted = Vec::new();
            document.teams.retain(|team| {
                if team.team_id != team_id {
                    return true;
                }
                deleted.extend(
                    team.items
                        .iter()
                        .map(|item| (item.kind.record_kind(), item_record(team_id, &item.id))),
                );
                false
            });
            entries(Vec::new(), deleted)
        })?;
        Ok(as_seen)
    }

    // For a host that restored the file from a backup of its own: a new generation tells sync the file is not the one
    // it last saw.
    pub fn start_new_generation_blocking(&self) -> Result<StoreIdentity, StorageError> {
        self.write(|document| {
            document.store = Some(StoreIdentity::fresh());
            Vec::new()
        })?;
        self.identity_blocking()?.ok_or(StorageError::NotFound)
    }

    // The account's file and any write a crash left beside it, verified gone.
    pub fn delete_blocking(&self) -> Result<(), StorageError> {
        let _held = self.lock();
        let _file = lock_for_delete(&self.inner.path)?;
        delete_file_blocking(&self.inner.path)
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        match self.inner.lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    // A missing file is an empty store of this owner; one bound to another owner, or of an owner whose delete has not
    // finished, is refused.
    fn read(&self) -> Result<TeamLibraryDocument, StorageError> {
        let path = &self.inner.path;
        if self.delete_pending_blocking() {
            return Err(StorageError::DeletePending { path: path.clone() });
        }
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(TeamLibraryDocument {
                    owner: self.inner.owner.clone(),
                    store: None,
                    teams: Vec::new(),
                    local: Vec::new(),
                    moves: Vec::new(),
                    departed: Vec::new(),
                });
            }
            Err(source) => {
                return Err(StorageError::Io {
                    path: path.clone(),
                    source,
                });
            }
        };
        let document = crate::document::decode_document::<TeamLibraryDocument>(path, &bytes)
            .map_err(StorageError::DocumentUnavailable)?;
        if document.owner != self.inner.owner {
            return Err(StorageError::StoreOwnerMismatch { path: path.clone() });
        }
        Ok(document)
    }

    // A change that changes nothing writes nothing. The journal hears of it once both locks are gone.
    fn write(&self, change: impl FnOnce(&mut TeamLibraryDocument) -> Vec<JournalEntry>) -> Result<(), StorageError> {
        let entries = {
            let _held = self.lock();
            if let Some(parent) = self.inner.path.parent() {
                crate::fs::ensure_private_dir(parent)?;
            }
            let _file = crate::fs::lock_beside_blocking(&self.inner.path);
            let before = self.read()?;
            let mut document = before.clone();
            let entries = change(&mut document);
            document
                .teams
                .retain(|team| !team.items.is_empty() || !team.envelopes.is_empty());
            document.local.retain(|local| !local.holds_nothing());
            if document == before {
                return Ok(());
            }
            document.store = Some(StoreIdentity::after_write(document.store));
            crate::document::write_document_blocking(&self.inner.path, &document)?;
            entries
        };
        self.inner.journal.notify(&entries);
        Ok(())
    }
}

fn local_of(locals: Vec<TeamLibraryLocal>, team_id: &str) -> TeamLibraryLocal {
    locals
        .into_iter()
        .find(|local| local.team_id == team_id)
        .unwrap_or_else(|| TeamLibraryLocal {
            team_id: team_id.to_owned(),
            ..TeamLibraryLocal::default()
        })
}

const DELETING: &str = "deleting";
// A database marker's stage: the owner's file still to go, or only the database's own rows.
const STORE_OWED: &[u8] = b"store";
const ROWS_OWED: &[u8] = b"rows";

fn marker_for(path: &Path) -> PathBuf {
    path.with_extension(DELETING)
}

fn standing(path: &Path) -> bool {
    !matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

fn remove_verified(path: &Path) -> Result<(), StorageError> {
    let io = |source| StorageError::Io {
        path: path.to_owned(),
        source,
    };
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => return Err(io(source)),
    }
    if let Some(parent) = path.parent() {
        tablepro_core::sync_directory(parent).map_err(io)?;
    }
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(io(source)),
        Ok(_) => Err(io(std::io::Error::other("the file is still there after its delete"))),
    }
}

// The file and the temporary copies `write_private_blocking` leaves beside it when a write is cut off.
fn delete_file_blocking(path: &Path) -> Result<(), StorageError> {
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        let prefix = format!(".{}.", name.to_string_lossy());
        let entries = match std::fs::read_dir(parent) {
            Ok(entries) => entries
                .collect::<Result<Vec<_>, _>>()
                .map_err(|source| StorageError::Io {
                    path: parent.to_owned(),
                    source,
                })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(source) => {
                return Err(StorageError::Io {
                    path: parent.to_owned(),
                    source,
                });
            }
        };
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(&prefix) && name.ends_with(".tmp") {
                remove_verified(&entry.path())?;
            }
        }
    }
    remove_verified(path)
}

fn other_owners(paths: &StoragePaths, keep: Option<&TeamLibraryOwner>) -> Result<Vec<PathBuf>, StorageError> {
    let folder = paths.state.join("team-library");
    let kept = keep.map(|owner| TeamLibraryStore::path_for(paths, owner));
    let entries = match std::fs::read_dir(&folder) {
        Ok(entries) => entries
            .collect::<Result<Vec<_>, _>>()
            .map_err(|source| StorageError::Io {
                path: folder.clone(),
                source,
            })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(StorageError::Io { path: folder, source }),
    };
    let mut targets: Vec<PathBuf> = entries
        .into_iter()
        .filter_map(|entry| {
            owner_digest(&entry.file_name().to_string_lossy()).map(|digest| folder.join(format!("{digest}.json")))
        })
        .filter(|path| kept.as_deref() != Some(path.as_path()))
        .collect();
    targets.sort();
    targets.dedup();
    Ok(targets)
}

// What the moves of every owner but `keep` deleted, before `delete_other_owners_blocking` takes it along. An owner a
// delete already marked was read before that, and a file that cannot be read names nothing.
pub fn departed_of_other_owners_blocking(
    paths: &StoragePaths,
    keep: Option<&TeamLibraryOwner>,
) -> Result<Vec<TeamLibraryDeparted>, StorageError> {
    let mut out = Vec::new();
    for path in other_owners(paths, keep)? {
        if standing(&marker_for(&path)) || !standing(&path) {
            continue;
        }
        let held = std::fs::read(&path)
            .map_err(|source| StorageError::Io {
                path: path.clone(),
                source,
            })
            .and_then(|bytes| {
                crate::document::decode_document::<TeamLibraryDocument>(&path, &bytes)
                    .map_err(StorageError::DocumentUnavailable)
            });
        match held {
            Ok(document) => out.extend(document.departed),
            Err(error) => tracing::warn!(%error, "an account's Team Library did not say what its moves deleted"),
        }
    }
    Ok(out)
}

// The ids of the connections every owner's teams share with this device. An owner a delete already marked has none. A
// file that cannot be read and a marker that cannot be checked are errors, so nobody takes a connection for gone.
pub(crate) fn connection_ids_blocking(paths: &StoragePaths) -> Result<HashSet<Uuid>, StorageError> {
    let mut ids = HashSet::new();
    for path in other_owners(paths, None)? {
        let marker = marker_for(&path);
        match std::fs::symlink_metadata(&marker) {
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(StorageError::Io { path: marker, source }),
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(source) => return Err(StorageError::Io { path, source }),
        };
        let document = crate::document::decode_document::<TeamLibraryDocument>(&path, &bytes)
            .map_err(StorageError::DocumentUnavailable)?;
        ids.extend(
            document
                .teams
                .iter()
                .flat_map(|team| &team.items)
                .filter(|item| item.kind == TeamLibraryKind::Connection)
                .filter_map(|item| Uuid::parse_str(&item.id).ok()),
        );
    }
    Ok(ids)
}

// Every owner's file but `keep`'s, each marked before it goes: its marker stays until that owner's sync state lets
// go of the same data, so nothing of it is read meanwhile. An owner is found by its file, a temporary copy a crash
// left without one, or its marker. A file that cannot be read is deleted too, since its owner cannot be shown to be
// `keep`.
pub fn delete_other_owners_blocking(paths: &StoragePaths, keep: Option<&TeamLibraryOwner>) -> Result<(), StorageError> {
    let targets = other_owners(paths, keep)?;
    // Every owner is marked before any file goes, so one delete that fails leaves every owner it was meant for unread.
    for path in &targets {
        crate::fs::write_private_blocking(&marker_for(path), b"")?;
    }
    // Marked again under the lock just before its delete: the owner's own engine may have finished a delete of its
    // own and cleared the mark meanwhile, and a pass of it then sees the mark before it sends anything.
    let mut failed = None;
    for path in &targets {
        let deleted = lock_for_delete(path).and_then(|_file| {
            crate::fs::write_private_blocking(&marker_for(path), b"")?;
            delete_file_blocking(path)
        });
        if let Err(error) = deleted {
            failed.get_or_insert(error);
        }
    }
    failed.map_or(Ok(()), Err)
}

// Another process's write in flight would put the file back after a delete returns, so a delete without the lock fails.
fn lock_for_delete(path: &Path) -> Result<std::fs::File, StorageError> {
    crate::fs::lock_beside_blocking(path).ok_or_else(|| StorageError::Io {
        path: path.to_owned(),
        source: std::io::Error::other("the file's lock could not be taken for its delete"),
    })
}

// The owner digest a name in the folder belongs to: `<digest>.json`, `.<digest>.json.<random>.tmp` or
// `<digest>.deleting`.
fn owner_digest(name: &str) -> Option<&str> {
    let digest = name
        .strip_suffix(".json")
        .or_else(|| {
            name.strip_suffix(".deleting")
                .map(|rest| rest.split_once('.').map_or(rest, |(digest, _)| digest))
        })
        .or_else(|| {
            name.strip_prefix('.')
                .filter(|rest| rest.ends_with(".tmp"))
                .and_then(|rest| rest.split_once(".json."))
                .map(|(digest, _)| digest)
        })?;
    (digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(digest)
}

fn item_record(team_id: &str, id: &str) -> RecordRef {
    RecordRef::TeamItem {
        team_id: team_id.to_owned(),
        id: id.to_owned(),
    }
}

// One entry per kind, in the order of the kinds.
fn entries(written: Vec<(RecordKind, RecordRef)>, deleted: Vec<(RecordKind, RecordRef)>) -> Vec<JournalEntry> {
    let mut kinds: Vec<RecordKind> = written.iter().chain(&deleted).map(|(kind, _)| *kind).collect();
    kinds.sort();
    kinds.dedup();
    kinds
        .into_iter()
        .map(|kind| {
            let of = |list: &[(RecordKind, RecordRef)]| -> Vec<RecordRef> {
                list.iter()
                    .filter(|(each, _)| *each == kind)
                    .map(|(_, record)| record.clone())
                    .collect()
            };
            JournalEntry::new(kind).wrote(of(&written)).deleted(of(&deleted))
        })
        .collect()
}

impl std::fmt::Debug for TeamLibraryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamLibraryStore")
            .field("path", &self.inner.path)
            .finish()
    }
}

fn local_mut<'a>(document: &'a mut TeamLibraryDocument, team_id: &str) -> &'a mut TeamLibraryLocal {
    local_in(&mut document.local, team_id)
}

fn local_in<'a>(locals: &'a mut Vec<TeamLibraryLocal>, team_id: &str) -> &'a mut TeamLibraryLocal {
    let index = match locals.iter().position(|local| local.team_id == team_id) {
        Some(index) => index,
        None => {
            locals.push(TeamLibraryLocal {
                team_id: team_id.to_owned(),
                ..TeamLibraryLocal::default()
            });
            locals.len() - 1
        }
    };
    &mut locals[index]
}

fn team_mut<'a>(document: &'a mut TeamLibraryDocument, team_id: &str) -> &'a mut TeamLibraryTeam {
    let index = match document.teams.iter().position(|team| team.team_id == team_id) {
        Some(index) => index,
        None => {
            document.teams.push(TeamLibraryTeam {
                team_id: team_id.to_owned(),
                ..TeamLibraryTeam::default()
            });
            document.teams.len() - 1
        }
    };
    &mut document.teams[index]
}
