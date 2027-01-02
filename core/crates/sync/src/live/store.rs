// The drafts of one account's live sessions (0164, The draft on the device): one file, a row for each query, sealed
// under a key in the device's store. What can't be opened any more is no draft, never a reason to keep the person out of
// the query: the server has the log, and only typing that had no number is lost.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqliteLockingMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::{ConnectOptions, Row as _};
use tablepro_keys::encoding::{AccountId, Origin, TeamId};
use tablepro_keys::live::draft::{DraftKey, DraftPlace, SealedDraft, open_draft, seal_draft};
use tablepro_records::Kind;
use tablepro_storage::StoragePaths;
use tokio::sync::Mutex;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::draft::{Draft, FORMAT};
use crate::api::device_store::{DeviceItem, HostDeviceStore};
use crate::api::error::{StateError, SyncError};
use crate::state::take_lock;

const FILE_LABEL: &str = "tablepro/v1/state-file/live";

// Its shape stays: a later build adds to what is inside a row.
const TABLE: &str = "CREATE TABLE IF NOT EXISTS drafts (vault BLOB NOT NULL, query TEXT NOT NULL, \
    format INTEGER NOT NULL, nonce BLOB NOT NULL, ct BLOB NOT NULL, PRIMARY KEY (vault, query))";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct QueryPlace {
    pub vault: TeamId,
    pub record_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
    Nothing,
    Draft(Box<Draft>),
    // A later build wrote it. It stays, since typing that never went out may be in it.
    Newer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldDraft {
    pub place: QueryPlace,
    // True for one of a later build, which this one can't look into.
    pub unsent: bool,
}

pub struct LiveDrafts {
    path: PathBuf,
    origin: Origin,
    account: AccountId,
    device_store: Arc<dyn HostDeviceStore>,
    held: Mutex<Held>,
}

// Taken before the key is read or made and before the file is opened, and kept while either is held. Without it two
// processes that find no key each store one, and what the first wrote never opens again.
#[derive(Default)]
struct Held {
    lock: Option<File>,
    pool: Option<SqlitePool>,
    key: Option<DraftKey>,
    // Since `close`. After Sign Out a late draft would make a new key and a new file.
    closed: bool,
}

impl Held {
    fn let_go(&mut self) {
        (self.lock, self.pool, self.key) = (None, None, None);
    }
}

struct SealedRow {
    place: QueryPlace,
    format: i64,
    nonce: Vec<u8>,
    ct: Vec<u8>,
}

impl std::fmt::Debug for LiveDrafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveDrafts")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl LiveDrafts {
    pub fn new(
        paths: &StoragePaths,
        origin: Origin,
        account: AccountId,
        device_store: Arc<dyn HostDeviceStore>,
    ) -> Self {
        Self::at(&paths.state.join("sync"), origin, account, device_store)
    }

    pub fn at(root: &Path, origin: Origin, account: AccountId, device_store: Arc<dyn HostDeviceStore>) -> Self {
        Self {
            path: root.join("live").join(file_name(&origin, account)),
            origin,
            account,
            device_store,
            held: Mutex::default(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    // Before a session starts, joins or goes on, until `close`. Two apps would otherwise go on from one draft.
    pub async fn hold(&self) -> Result<(), SyncError> {
        let mut held = self.held.lock().await;
        if held.closed {
            return Err(SyncError::Cancelled);
        }
        Ok(self.lock(&mut held)?)
    }

    pub async fn open_again(&self) {
        self.held.lock().await.closed = false;
    }

    // A locked device store is an error, not an empty answer: the draft is still there. So is a file another process has.
    pub async fn load(&self, place: &QueryPlace) -> Result<Stored, SyncError> {
        let mut held = self.held.lock().await;
        let row = match self.read_row(&mut held, place).await {
            Err(error) if damaged(&error) => {
                self.start_over(&mut held).await?;
                None
            }
            read => read?,
        };
        let Some(row) = row else {
            return Ok(Stored::Nothing);
        };
        Ok(match self.key(&mut held).await? {
            Some(key) => self.opened(&key, &row),
            None => Stored::Nothing,
        })
    }

    // The batch in it goes out only once this returned.
    pub async fn save(&self, place: &QueryPlace, draft: &Draft) -> Result<(), SyncError> {
        let plaintext = Zeroizing::new(draft.write()?);
        let mut held = self.held.lock().await;
        if held.closed {
            return Err(SyncError::Cancelled);
        }
        for again in [false, true] {
            let key = self.key_to_seal(&mut held).await?;
            let sealed = seal_draft(&key, &self.place(place), FORMAT, &plaintext)?;
            match self.write_row(&mut held, place, &sealed).await {
                Ok(true) => return Ok(()),
                Ok(false) => return Err(StateError::NewerFormat.into()),
                Err(error) if damaged(&error) && !again => self.start_over(&mut held).await?,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    pub async fn discard(&self, place: &QueryPlace) -> Result<(), SyncError> {
        self.delete(place.vault, Some(&place.record_id)).await
    }

    // Once the vault is lost, and the person was offered what never went out.
    pub async fn discard_vault(&self, vault: TeamId) -> Result<(), SyncError> {
        self.delete(vault, None).await
    }

    // What the person is asked about before the drafts go.
    pub async fn held(&self) -> Result<Vec<HeldDraft>, SyncError> {
        let mut held = self.held.lock().await;
        let rows = match self.read_rows(&mut held).await {
            Err(error) if damaged(&error) => {
                self.start_over(&mut held).await?;
                Vec::new()
            }
            read => read?,
        };
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let Some(key) = self.key(&mut held).await? else {
            return Ok(Vec::new());
        };
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let unsent = match self.opened(&key, &row) {
                    Stored::Nothing => return None,
                    Stored::Draft(draft) => draft.unsent,
                    Stored::Newer => true,
                };
                Some(HeldDraft {
                    place: row.place,
                    unsent,
                })
            })
            .collect())
    }

    // At Sign Out and when the account is removed. The key goes first, so a run that is cut off leaves nothing that opens.
    pub async fn erase(&self) -> Result<(), SyncError> {
        let mut held = self.held.lock().await;
        // The lock is a file, and an app that never edited together gets none.
        if !std::fs::exists(&self.path).map_err(io)? && self.device_store.load(self.item()).await?.is_none() {
            held.let_go();
            return Ok(());
        }
        self.lock(&mut held)?;
        let key = self.device_store.delete(self.item()).await;
        let file = self.start_over(&mut held).await;
        // Also after a failure: a draft written under a key the store no longer has never opens again.
        held.let_go();
        file?;
        Ok(key?)
    }

    pub async fn close(&self) {
        let mut held = self.held.lock().await;
        if let Some(pool) = held.pool.take() {
            pool.close().await;
        }
        held.let_go();
        held.closed = true;
    }

    fn lock(&self, held: &mut Held) -> Result<(), StateError> {
        if held.lock.is_none() {
            held.lock = Some(take_lock(&self.path)?);
        }
        Ok(())
    }

    fn item(&self) -> DeviceItem {
        DeviceItem::LiveDraftKey {
            origin: self.origin.clone(),
            account: self.account,
        }
    }

    fn place<'a>(&'a self, place: &'a QueryPlace) -> DraftPlace<'a> {
        DraftPlace {
            origin: &self.origin,
            account: self.account,
            vault: place.vault,
            kind: Kind::LibraryQuery.as_str(),
            record_id: &place.record_id,
        }
    }

    fn opened(&self, key: &DraftKey, row: &SealedRow) -> Stored {
        if row.format > i64::from(FORMAT) {
            return Stored::Newer;
        }
        match self.draft_in(key, row) {
            Ok(draft) => Stored::Draft(Box::new(draft)),
            Err(error) => {
                tracing::warn!(code = error.code(), "a live draft does not open");
                Stored::Nothing
            }
        }
    }

    fn draft_in(&self, key: &DraftKey, row: &SealedRow) -> Result<Draft, SyncError> {
        let malformed = || SyncError::Malformed { what: "live draft" };
        let format = u32::try_from(row.format).map_err(|_| malformed())?;
        let sealed = SealedDraft {
            nonce: row.nonce.as_slice().try_into().map_err(|_| malformed())?,
            ct: row.ct.clone(),
        };
        Draft::read(format, &open_draft(key, &self.place(&row.place), format, &sealed)?)
    }

    async fn connected<'a>(&self, held: &'a mut Held) -> Result<Option<&'a SqlitePool>, FileError> {
        if held.pool.is_none() {
            if !std::fs::exists(&self.path).map_err(sqlx::Error::Io)? {
                return Ok(None);
            }
            self.lock(held)?;
            held.pool = Some(connect(&self.path).await?);
        }
        Ok(held.pool.as_ref())
    }

    // None once it is lost.
    async fn key(&self, held: &mut Held) -> Result<Option<DraftKey>, SyncError> {
        if held.key.is_none() {
            held.key = self
                .device_store
                .load(self.item())
                .await?
                .and_then(|bytes| DraftKey::from_bytes(&bytes).ok());
        }
        Ok(held.key.clone())
    }

    // The first draft makes the key and then the file: a draft under a key the store doesn't have yet would be lost with
    // the next crash.
    async fn key_to_seal(&self, held: &mut Held) -> Result<DraftKey, SyncError> {
        self.lock(held)?;
        match self.connected(held).await.map(|_| ()) {
            Err(error) if damaged(&error) => self.start_over(held).await?,
            connected => connected?,
        }
        let key = match self.key(held).await? {
            Some(key) => key,
            None => {
                // Nothing opens the rows under a key that is gone.
                self.start_over(held).await?;
                let key = DraftKey::random()?;
                let bytes = Zeroizing::new(key.expose().to_vec());
                self.device_store.store(self.item(), bytes).await?;
                held.key = Some(key.clone());
                key
            }
        };
        if held.pool.is_none() {
            tablepro_storage::fs::create_private_file_if_missing(&self.path).map_err(io)?;
            held.pool = Some(connect(&self.path).await.map_err(sql)?);
        }
        Ok(key)
    }

    async fn read_row(&self, held: &mut Held, place: &QueryPlace) -> Result<Option<SealedRow>, FileError> {
        let Some(pool) = self.connected(held).await? else {
            return Ok(None);
        };
        let row = sqlx::query("SELECT vault, query, format, nonce, ct FROM drafts WHERE vault = ? AND query = ?")
            .bind(place.vault.0.as_bytes().as_slice())
            .bind(&place.record_id)
            .fetch_optional(pool)
            .await?;
        Ok(row.as_ref().and_then(sealed_row))
    }

    async fn read_rows(&self, held: &mut Held) -> Result<Vec<SealedRow>, FileError> {
        let Some(pool) = self.connected(held).await? else {
            return Ok(Vec::new());
        };
        let rows = sqlx::query("SELECT vault, query, format, nonce, ct FROM drafts ORDER BY vault, query")
            .fetch_all(pool)
            .await?;
        Ok(rows.iter().filter_map(sealed_row).collect())
    }

    // False when a later build's row is there.
    async fn write_row(&self, held: &mut Held, place: &QueryPlace, sealed: &SealedDraft) -> Result<bool, FileError> {
        let Some(pool) = self.connected(held).await? else {
            return Err(sqlx::Error::PoolClosed.into());
        };
        let written = sqlx::query(
            "INSERT INTO drafts (vault, query, format, nonce, ct) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT (vault, query) DO UPDATE SET format = excluded.format, nonce = excluded.nonce, \
             ct = excluded.ct WHERE drafts.format <= excluded.format",
        )
        .bind(place.vault.0.as_bytes().as_slice())
        .bind(&place.record_id)
        .bind(i64::from(FORMAT))
        .bind(sealed.nonce.as_slice())
        .bind(sealed.ct.as_slice())
        .execute(pool)
        .await?;
        Ok(written.rows_affected() == 1)
    }

    async fn delete(&self, vault: TeamId, query: Option<&str>) -> Result<(), SyncError> {
        let mut held = self.held.lock().await;
        let deleted: Result<(), FileError> = async {
            let Some(pool) = self.connected(&mut held).await? else {
                return Ok(());
            };
            sqlx::query("DELETE FROM drafts WHERE vault = ?1 AND (?2 IS NULL OR query = ?2)")
                .bind(vault.0.as_bytes().as_slice())
                .bind(query)
                .execute(pool)
                .await?;
            // The row's older copies leave the WAL with it.
            sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(pool).await?;
            Ok(())
        }
        .await;
        match deleted {
            Err(error) if damaged(&error) => self.start_over(&mut held).await,
            deleted => Ok(deleted?),
        }
    }

    async fn start_over(&self, held: &mut Held) -> Result<(), SyncError> {
        if let Some(pool) = held.pool.take() {
            pool.close().await;
        }
        // The WAL first: one left beside a new file of the same name would be replayed into it.
        for suffix in ["-wal", "-shm", ""] {
            let mut name = self.path.clone().into_os_string();
            name.push(suffix);
            match std::fs::remove_file(PathBuf::from(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io(error)),
            }
        }
        Ok(())
    }
}

// Only hex digits reach the path, so a name a server chose can't name another file.
fn file_name(origin: &Origin, account: AccountId) -> String {
    let mut hasher = Sha256::new();
    for part in [FILE_LABEL, origin.as_str(), &account.to_wire()] {
        hasher.update(u32::try_from(part.len()).unwrap_or(u32::MAX).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    format!("{}.db", hex::encode(hasher.finalize()))
}

async fn connect(path: &Path) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .locking_mode(SqliteLockingMode::Exclusive)
        .journal_mode(SqliteJournalMode::Wal)
        // A batch goes out right after its row is written, and a power cut must not take the row back.
        .synchronous(SqliteSynchronous::Full)
        .pragma("trusted_schema", "OFF")
        .pragma("secure_delete", "ON")
        .disable_statement_logging();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await?;
    // Closed here, so a file refused leaves no connection holding its lock in the background.
    if let Err(error) = sqlx::query(TABLE).execute(&pool).await {
        pool.close().await;
        return Err(error);
    }
    Ok(pool)
}

// None for a row no build writes. Only that one is lost, not the file.
fn sealed_row(row: &sqlx::sqlite::SqliteRow) -> Option<SealedRow> {
    let vault: Vec<u8> = row.try_get("vault").ok()?;
    Some(SealedRow {
        place: QueryPlace {
            vault: TeamId(Uuid::from_slice(&vault).ok()?),
            record_id: row.try_get("query").ok()?,
        },
        format: row.try_get("format").ok()?,
        nonce: row.try_get("nonce").ok()?,
        ct: row.try_get("ct").ok()?,
    })
}

#[derive(Debug)]
enum FileError {
    Sql(sqlx::Error),
    Held(StateError),
}

impl From<sqlx::Error> for FileError {
    fn from(error: sqlx::Error) -> Self {
        Self::Sql(error)
    }
}

impl From<StateError> for FileError {
    fn from(error: StateError) -> Self {
        Self::Held(error)
    }
}

impl From<FileError> for SyncError {
    fn from(error: FileError) -> Self {
        match error {
            FileError::Sql(error) => sql(error),
            FileError::Held(error) => error.into(),
        }
    }
}

// SQLITE_CORRUPT and SQLITE_NOTADB, with their extended codes in the bits above the first byte.
fn damaged(error: &FileError) -> bool {
    match error {
        FileError::Sql(sqlx::Error::Database(database)) => database
            .code()
            .and_then(|code| code.parse::<i64>().ok())
            .is_some_and(|code| matches!(code & 0xff, 11 | 26)),
        _ => false,
    }
}

fn sql(error: sqlx::Error) -> SyncError {
    crate::state::sql(error).into()
}

fn io(error: impl std::fmt::Display) -> SyncError {
    StateError::Io {
        detail: error.to_string(),
    }
    .into()
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
