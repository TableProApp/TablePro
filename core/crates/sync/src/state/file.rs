use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqliteLockingMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::{AssertSqlSafe, ConnectOptions, Sqlite, Transaction};
use tablepro_keys::encoding::Origin;
use tablepro_storage::StoragePaths;
use tokio::sync::RwLock;
use uuid::Uuid;

use super::codec;
use super::integrity::{self, Bound, Seal, Written};
use super::name::state_path;
use crate::api::device_store::HostDeviceStore;
use crate::api::error::StateError;
use crate::api::ids::{DeviceRowId, FileId, ScopeName};
use crate::api::state::{
    BindingRow, Committed, KeysSettled, Opened, Provider, Row, RowKey, RowRange, StateFiles, StateIdentity, StateStore,
    StateTxn, Table,
};

// 2 since 0066: `stores_kinds`, `refused`, `moves` and `left_behind` (0073), a scope's `push_wait`, a key object's
// `served` and a replace point per replaced IK. 3 since 0086: `zone_deletions`. 4 since 0114: `sealed_floors`,
// `sealed_ids` and `sealed_marks`. 5 since 0152: a team's floors, in the same tables. 6 since 0152 too: `team_scopes`. 7
// since 0108: `team_joins`. 8 since 0163: `vault_requests`. 9 since 0160: `compared_names`. An open reads an older file
// and upgrades it (`integrity::upgrade`).
pub const SCHEMA_VERSION: u32 = 9;

// The oldest format whose build may open a file this build writes. Kept in the file's `user_version`, which a build
// reads before any row (0105). 4: a build before sealing would drop the floors and send personal records in the clear
// (0114, The floor and the mark).
pub const OLDEST_READER: u32 = 4;

// The oldest reader once the file took a team's floor or pin: a build before a team's sealing would drop them and send
// the team's items in the clear. Until then that build opens the file, so the person can go back to it (0152, On the
// device).
pub const SEALED_TEAM_READER: u32 = 5;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations/state");

// The one table outside the MAC, as its migration makes it.
const LAST_SYNCED: &str = "CREATE TABLE last_synced (id INTEGER PRIMARY KEY CHECK (id = 0), at_ms INTEGER NOT NULL)";

fn io(error: impl std::fmt::Display) -> StateError {
    StateError::Io {
        detail: error.to_string(),
    }
}

// SQLITE_BUSY and SQLITE_LOCKED, with their extended codes in the bits above the first byte.
pub(crate) fn sql(error: sqlx::Error) -> StateError {
    let busy = error
        .as_database_error()
        .and_then(|database| database.code())
        .and_then(|code| code.parse::<i64>().ok())
        .is_some_and(|code| matches!(code & 0xff, 5 | 6));
    if busy { StateError::Busy } else { io(error) }
}

// The state files under `<state>/sync`, one per provider and account (0054, The state file), each sealed and anchored
// in the device store.
#[derive(Clone)]
pub struct SqliteStateFiles {
    root: PathBuf,
    // Each file's pool outlives the store that used it, so a delete or a reopen closes its connection first: Windows
    // keeps an open file from being deleted, and a dropped pool closes in the background.
    pools: Arc<Mutex<HashMap<PathBuf, SqlitePool>>>,
    device_store: Arc<dyn HostDeviceStore>,
    // Each change in flight holds it for reading.
    landing: Arc<RwLock<()>>,
}

impl std::fmt::Debug for SqliteStateFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStateFiles")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl SqliteStateFiles {
    pub fn new(paths: &StoragePaths, device_store: Arc<dyn HostDeviceStore>) -> Self {
        Self::at(paths.state.join("sync"), device_store)
    }

    pub fn at(root: PathBuf, device_store: Arc<dyn HostDeviceStore>) -> Self {
        Self {
            root,
            pools: Arc::default(),
            device_store,
            landing: Arc::default(),
        }
    }

    // Closes the file's connection once no store holds it, so the file on disk is whole: a backup can copy it.
    pub async fn release(&self, identity: &StateIdentity) -> Result<(), StateError> {
        let path = self.path(identity);
        let _lock = take_lock(&path)?;
        self.close(&path).await;
        Ok(())
    }

    pub fn path(&self, identity: &StateIdentity) -> PathBuf {
        state_path(&self.root, identity)
    }

    fn pools(&self) -> MutexGuard<'_, HashMap<PathBuf, SqlitePool>> {
        self.pools.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Called with the file's lock held, so no store still uses the pool.
    async fn close(&self, path: &Path) {
        let held = self.pools().remove(path);
        if let Some(pool) = held {
            pool.close().await;
        }
    }
}

fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("lock")
}

// A dropped caller, as a closed service's pass, must not leave the anchor a step ahead of the file (E2E F2). The change
// holds `landing` for reading until it ends, so `settled` waits for it.
async fn whole<T: Send + 'static>(
    landing: &Arc<RwLock<()>>,
    change: impl Future<Output = Result<T, StateError>> + Send + 'static,
) -> Result<T, StateError> {
    let landing = Arc::clone(landing).read_owned().await;
    // Returned beside the outcome, so a store the dropped caller never took goes before `settled` returns.
    match tokio::spawn(async move { (change.await, landing) }).await {
        Ok((done, landing)) => {
            drop(landing);
            done
        }
        Err(failed) if failed.is_panic() => std::panic::resume_unwind(failed.into_panic()),
        Err(_) => Err(io("the runtime ended a change to the state file")),
    }
}

// One process per state file (0054, Scheduling). The lock lives beside the file, so deleting the file never frees it.
pub(crate) fn take_lock(path: &Path) -> Result<File, StateError> {
    if let Some(parent) = path.parent() {
        tablepro_storage::fs::ensure_private_dir(parent).map_err(io)?;
    }
    let file = private_options().open(lock_path(path)).map_err(io)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(StateError::Busy),
        Err(TryLockError::Error(error)) => Err(io(error)),
    }
}

fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn expected_binding(identity: &StateIdentity) -> (Provider, Option<String>, String, String) {
    match identity {
        StateIdentity::Service {
            origin,
            account,
            device_row,
            ..
        } => (
            Provider::Service,
            Some(origin.as_str().to_owned()),
            account.to_wire(),
            device_row.0.clone(),
        ),
        StateIdentity::ICloud { user_record_name } => (Provider::ICloud, None, user_record_name.clone(), String::new()),
    }
}

fn fresh_binding(identity: &StateIdentity) -> BindingRow {
    let (provider, _, account, device) = expected_binding(identity);
    let origin = match identity {
        StateIdentity::Service { origin, .. } => Some(origin.clone()),
        StateIdentity::ICloud { .. } => None,
    };
    BindingRow {
        provider,
        origin,
        account,
        device,
        schema_version: SCHEMA_VERSION,
        file_id: FileId(*Uuid::new_v4().as_bytes()),
        counter: 0,
        state_mac: [0; 32],
    }
}

fn bound_to(binding: &BindingRow, identity: &StateIdentity) -> bool {
    let (provider, origin, account, device) = expected_binding(identity);
    binding.provider == provider
        && binding.origin.as_ref().map(|held| held.as_str()) == origin.as_deref()
        && binding.account == account
        && binding.device == device
}

// The file and whether a newer build wrote it.
async fn connect(path: &Path) -> Result<(SqlitePool, bool), StateError> {
    // Pre-created at 0600 so the WAL and SHM copy its mode.
    tablepro_storage::fs::create_private_file_if_missing(path).map_err(io)?;
    // Held exclusively for as long as the store is open, so no other process writes rows a commit would then seal.
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .locking_mode(SqliteLockingMode::Exclusive)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Full)
        .pragma("trusted_schema", "OFF")
        // What a delete removes is overwritten in its pages, so it never lingers in free pages (`purge`).
        .pragma("secure_delete", "ON")
        .disable_statement_logging();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await
        .map_err(sql)?;
    match prepare(&pool).await {
        Ok(newer) => Ok((pool, newer)),
        // Closed here, so a file refused leaves no connection holding its lock in the background.
        Err(error) => {
            pool.close().await;
            Err(error)
        }
    }
}

// A newer build's file is judged by the oldest reader it names before anything of this build's shape is asked of it:
// a build at or past that reader opens it and leaves the migrations it lacks as they are, and an older one refuses it
// by name (0105). Any other file holds only this build's tables before a migration runs, and after.
async fn prepare(pool: &SqlitePool) -> Result<bool, StateError> {
    let newer = newer_build(pool).await?;
    if newer {
        let oldest: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(pool)
            .await
            .map_err(sql)?;
        if !(1..=i64::from(SCHEMA_VERSION)).contains(&oldest) {
            return Err(StateError::NewerFormat);
        }
    }
    let only_known = |unknown: &[String]| {
        if unknown.is_empty() || newer {
            Ok(())
        } else {
            Err(StateError::Integrity)
        }
    };
    only_known(&check_schema(pool).await?)?;
    if newer {
        let mut tolerant = sqlx::migrate::Migrator::with_migrations(MIGRATOR.iter().cloned().collect());
        tolerant.set_ignore_missing(true);
        tolerant.run(pool).await.map_err(io)?;
    } else {
        MIGRATOR.run(pool).await.map_err(io)?;
    }
    let unknown = check_schema(pool).await?;
    only_known(&unknown)?;
    check_rows(pool, &unknown).await?;
    if !newer {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(sql)?;
        let mut reader = OLDEST_READER;
        for (key, columns) in integrity::read_table(&mut tx, Table::SealedFloors).await? {
            // One that does not decode is judged with its file.
            if let Ok(row) = codec::decode(Table::SealedFloors, &key, &columns) {
                reader = reader.max(reader_of(&row));
            }
        }
        name_reader(&mut tx, reader).await?;
        tx.commit().await.map_err(sql)?;
    }
    Ok(newer)
}

const fn reader_of(row: &Row) -> u32 {
    match row {
        Row::SealedFloor(floor) if matches!(floor.key.scope, ScopeName::Team(_)) => SEALED_TEAM_READER,
        _ => OLDEST_READER,
    }
}

// Only ever raised: once a team's floors were in the file, nothing says that no copy or page still holds one.
async fn name_reader(tx: &mut Transaction<'static, Sqlite>, reader: u32) -> Result<(), StateError> {
    let named: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut **tx)
        .await
        .map_err(sql)?;
    if named < i64::from(reader) {
        let statement = format!("PRAGMA user_version = {reader}");
        sqlx::query(AssertSqlSafe(statement))
            .execute(&mut **tx)
            .await
            .map_err(sql)?;
    }
    Ok(())
}

// The file lists a migration this build does not have. sqlx keeps them in `_sqlx_migrations`, its default table.
async fn newer_build(pool: &SqlitePool) -> Result<bool, StateError> {
    let listed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await
    .map_err(sql)?;
    if !listed {
        return Ok(false);
    }
    let versions: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations")
        .fetch_all(pool)
        .await
        .map_err(sql)?;
    Ok(versions.into_iter().any(|version| !MIGRATOR.version_exists(version)))
}

// The digests read every row in key order, and the store finds rows by their keys: a key stored as text sorts and
// hashes the same yet is never found, and a damaged b-tree can show a scan rows a lookup misses. Either would hide
// rows the MAC still covers.
async fn check_rows(pool: &SqlitePool, unknown: &[String]) -> Result<(), StateError> {
    let known = Table::SYNC
        .into_iter()
        .chain(Table::KEY)
        .map(|table| table.name().to_owned());
    for name in known.chain(unknown.iter().cloned()) {
        let statement =
            format!("SELECT EXISTS (SELECT 1 FROM {name} WHERE typeof(key) != 'blob' OR typeof(columns) != 'blob')");
        let mistyped: bool = sqlx::query_scalar(AssertSqlSafe(statement))
            .fetch_one(pool)
            .await
            .map_err(sql)?;
        if mistyped {
            return Err(StateError::Integrity);
        }
    }
    let checked: Vec<String> = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_all(pool)
        .await
        .map_err(sql)?;
    if checked != ["ok"] {
        return Err(StateError::Integrity);
    }
    Ok(())
}

// The MAC covers rows, not the schema: a trigger or a view a local writer added could change what a commit then seals.
// So the file holds only the tables the migrations make, each as they make it, and tables a newer build made in the
// same shape, which it returns by name (0105).
async fn check_schema(pool: &SqlitePool) -> Result<Vec<String>, StateError> {
    let objects: Vec<(String, String, Option<String>)> = sqlx::query_as("SELECT type, name, sql FROM sqlite_schema")
        .fetch_all(pool)
        .await
        .map_err(sql)?;
    let mut unknown = Vec::new();
    for (kind, name, statement) in objects {
        let shaped = || {
            statement.as_deref()
                == Some(&*format!(
                    "CREATE TABLE {name} (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID"
                ))
        };
        let expected = match kind.as_str() {
            "table" if name == "_sqlx_migrations" => true,
            "table" if name == "last_synced" => statement.as_deref() == Some(LAST_SYNCED),
            "table"
                if Table::SYNC
                    .into_iter()
                    .chain(Table::KEY)
                    .any(|table| table.name() == name) =>
            {
                shaped()
            }
            "table" if plain_name(&name) && shaped() => {
                unknown.push(name);
                true
            }
            // The index SQLite makes for a primary key has no SQL of its own.
            "index" => statement.is_none(),
            _ => false,
        };
        if !expected {
            return Err(StateError::Integrity);
        }
    }
    unknown.sort();
    Ok(unknown)
}

// A name the statements that read a table can hold unquoted.
pub(super) fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with("sqlite_")
        && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_')
}

// A file is bound once, when it is made, in the commit that anchors it. One that holds rows and no binding was not made
// by this code, and is refused.
async fn bind(
    tx: &mut Transaction<'static, Sqlite>,
    identity: &StateIdentity,
    newer: bool,
) -> Result<Bound, StateError> {
    match read(tx, &RowKey::Binding).await? {
        // A newer format opens only as its migrations admitted it, and a file is never started over for one (0105).
        Some(Row::Binding(binding)) if bound_to(&binding, identity) => {
            if binding.schema_version == 0 || (binding.schema_version > SCHEMA_VERSION && !newer) {
                return Err(StateError::Integrity);
            }
            Ok(Bound {
                binding,
                new_file: false,
            })
        }
        Some(_) => Err(StateError::WrongIdentity),
        None => {
            for table in Table::SYNC.into_iter().chain(Table::KEY) {
                let statement = format!("SELECT EXISTS (SELECT 1 FROM {})", table.name());
                let held: bool = sqlx::query_scalar(AssertSqlSafe(statement))
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(sql)?;
                if held {
                    return Err(StateError::Integrity);
                }
            }
            let binding = fresh_binding(identity);
            write(tx, &Row::Binding(binding.clone())).await?;
            Ok(Bound {
                binding,
                new_file: true,
            })
        }
    }
}

async fn open_sealed(
    pool: &SqlitePool,
    identity: &StateIdentity,
    device_store: &Arc<dyn HostDeviceStore>,
    newer: bool,
) -> Result<(Arc<Seal>, Opened), StateError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(sql)?;
    let bound = bind(&mut tx, identity, newer).await?;
    integrity::open(tx, identity, bound, Arc::clone(device_store)).await
}

impl SqliteStateFiles {
    async fn open_whole(self, identity: StateIdentity) -> Result<SqliteState, StateError> {
        let path = self.path(&identity);
        let lock = Arc::new(take_lock(&path)?);
        self.close(&path).await;
        let (pool, newer) = connect(&path).await?;
        let (seal, opened) = match open_sealed(&pool, &identity, &self.device_store, newer).await {
            Ok(sealed) => sealed,
            // Closed while the lock is held, so the next open never waits on this connection's exclusive lock, as one
            // after a file of another row does (0081).
            Err(error) => {
                pool.close().await;
                return Err(error);
            }
        };
        self.pools().insert(path, pool.clone());
        Ok(SqliteState {
            identity,
            opened,
            pool,
            seal,
            lock,
            landing: self.landing,
        })
    }

    async fn delete_whole(self, identity: StateIdentity) -> Result<(), StateError> {
        let path = self.path(&identity);
        let lock = take_lock(&path)?;
        self.close(&path).await;
        // The WAL first: one left beside a new file of the same name would be replayed into it.
        for suffix in ["-wal", "-shm", ""] {
            let mut name = path.clone().into_os_string();
            name.push(suffix);
            match std::fs::remove_file(PathBuf::from(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io(error)),
            }
        }
        integrity::forget(self.device_store.as_ref(), &identity).await?;
        drop(lock);
        Ok(())
    }
}

#[async_trait]
impl StateFiles for SqliteStateFiles {
    async fn open(&self, identity: StateIdentity) -> Result<Arc<dyn StateStore>, StateError> {
        let opened = whole(&self.landing, self.clone().open_whole(identity)).await?;
        Ok(Arc::new(opened))
    }

    async fn delete(&self, identity: StateIdentity) -> Result<(), StateError> {
        whole(&self.landing, self.clone().delete_whole(identity)).await
    }

    async fn delete_holding(&self, identity: StateIdentity, held: Box<dyn Send>) -> Result<(), StateError> {
        let deleting = self.clone().delete_whole(identity);
        whole(&self.landing, async move {
            let deleted = deleting.await;
            drop(held);
            deleted
        })
        .await
    }

    async fn settled(&self) {
        drop(self.landing.write().await);
    }

    async fn other_row(&self, identity: &StateIdentity) -> Result<Option<StateIdentity>, StateError> {
        let StateIdentity::Service {
            origin,
            sign_in,
            account,
            device_row,
        } = identity
        else {
            return Ok(None);
        };
        let path = self.path(identity);
        // An open would make the file; this only reads one that is there.
        if !std::fs::exists(&path).map_err(io)? {
            return Ok(None);
        }
        let _lock = take_lock(&path)?;
        self.close(&path).await;
        let (pool, _) = connect(&path).await?;
        let held = match pool.begin().await {
            Ok(mut tx) => read(&mut tx, &RowKey::Binding).await,
            Err(error) => Err(sql(error)),
        };
        pool.close().await;
        let Some(Row::Binding(binding)) = held? else {
            return Ok(None);
        };
        let (provider, held_origin, held_account, _) = expected_binding(identity);
        let same_account = binding.provider == provider
            && binding.origin.as_ref().map(Origin::as_str) == held_origin.as_deref()
            && binding.account == held_account;
        if !same_account || binding.device == device_row.0 {
            return Ok(None);
        }
        Ok(Some(StateIdentity::Service {
            origin: origin.clone(),
            sign_in: sign_in.clone(),
            account: *account,
            device_row: DeviceRowId(binding.device),
        }))
    }
}

#[derive(Debug)]
pub struct SqliteState {
    identity: StateIdentity,
    opened: Opened,
    pool: SqlitePool,
    seal: Arc<Seal>,
    // A commit in flight holds it too, so the file stays locked until the commit lands, even past the store.
    lock: Arc<File>,
    landing: Arc<RwLock<()>>,
}

#[async_trait]
impl StateStore for SqliteState {
    fn identity(&self) -> &StateIdentity {
        &self.identity
    }

    fn opened(&self) -> &Opened {
        &self.opened
    }

    // One writer at a time: the pool holds one connection, and the transaction takes the write lock at once.
    async fn begin(&self) -> Result<Box<dyn StateTxn>, StateError> {
        let tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(sql)?;
        Ok(Box::new(SqliteTxn {
            tx,
            seal: Arc::clone(&self.seal),
            written: Written::default(),
            lock: Arc::clone(&self.lock),
            landing: Arc::clone(&self.landing),
        }))
    }

    async fn settled(&self) {
        drop(self.landing.write().await);
    }

    // `secure_delete` zeroes what a delete removes in its pages, but a page freed before it was on can still hold
    // older copies: the file is rebuilt, then the frames before it leave with a checkpoint that empties the WAL. A
    // state file is small and held exclusively, so neither waits on a reader or holds the file long.
    async fn purge(&self) -> Result<(), StateError> {
        sqlx::query("VACUUM").execute(&self.pool).await.map_err(sql)?;
        let (busy, _, _): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_one(&self.pool)
            .await
            .map_err(sql)?;
        if busy != 0 {
            return Err(StateError::Io {
                detail: "the WAL could not be checkpointed whole".to_owned(),
            });
        }
        Ok(())
    }

    async fn last_synced_ms(&self) -> Result<Option<i64>, StateError> {
        sqlx::query_scalar("SELECT at_ms FROM last_synced WHERE id = 0")
            .fetch_optional(&self.pool)
            .await
            .map_err(sql)
    }

    async fn set_last_synced_ms(&self, at_ms: i64) -> Result<(), StateError> {
        sqlx::query(
            "INSERT INTO last_synced (id, at_ms) VALUES (0, ?) ON CONFLICT (id) DO UPDATE SET at_ms = excluded.at_ms",
        )
        .bind(at_ms)
        .execute(&self.pool)
        .await
        .map_err(sql)?;
        Ok(())
    }

    // Key state never crosses rows: keys belong to (origin, account, device row) (0056, Keys).
    async fn move_to_row(&self, device_row: DeviceRowId) -> Result<(), StateError> {
        if self.seal.provider() != Provider::Service {
            return Err(StateError::WrongIdentity);
        }
        let (pool, seal, lock) = (self.pool.clone(), Arc::clone(&self.seal), Arc::clone(&self.lock));
        whole(&self.landing, async move {
            let moved = move_binding(&pool, &seal, device_row).await;
            drop(lock);
            moved
        })
        .await
    }
}

async fn move_binding(pool: &SqlitePool, seal: &Seal, device_row: DeviceRowId) -> Result<(), StateError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(sql)?;
    if integrity::holds_row_key_state(&mut tx).await? {
        return Err(StateError::WrongIdentity);
    }
    let Some(Row::Binding(mut binding)) = read(&mut tx, &RowKey::Binding).await? else {
        return Err(StateError::Integrity);
    };
    binding.device = device_row.0;
    write(&mut tx, &Row::Binding(binding)).await?;
    integrity::commit(seal, tx, Written::default()).await?;
    Ok(())
}

struct SqliteTxn {
    tx: Transaction<'static, Sqlite>,
    seal: Arc<Seal>,
    written: Written,
    lock: Arc<File>,
    landing: Arc<RwLock<()>>,
}

impl SqliteTxn {
    // An iCloud file has no key tables (0054, The device's key state).
    fn writes(&mut self, table: Table) -> Result<(), StateError> {
        if table.is_key_table() {
            if self.seal.provider() == Provider::ICloud {
                return Err(StateError::WrongIdentity);
            }
            self.written.key_tables = true;
        }
        Ok(())
    }
}

pub(super) async fn read(tx: &mut Transaction<'static, Sqlite>, key: &RowKey) -> Result<Option<Row>, StateError> {
    let table = key.table();
    let encoded = key.encoded();
    let statement = format!("SELECT columns FROM {} WHERE key = ?", table.name());
    let columns: Option<Vec<u8>> = sqlx::query_scalar(AssertSqlSafe(statement))
        .bind(&encoded)
        .fetch_optional(&mut **tx)
        .await
        .map_err(sql)?;
    columns
        .map(|columns| codec::decode(table, &encoded, &columns))
        .transpose()
}

pub(super) async fn write(tx: &mut Transaction<'static, Sqlite>, row: &Row) -> Result<(), StateError> {
    let key = row.key();
    let statement = format!(
        "INSERT INTO {} (key, columns) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET columns = excluded.columns",
        key.table().name()
    );
    sqlx::query(AssertSqlSafe(statement))
        .bind(key.encoded())
        .bind(codec::columns(row))
        .execute(&mut **tx)
        .await
        .map_err(sql)?;
    // In the row's own transaction, so no file holds the row and still admits a build that would lose it.
    match reader_of(row) {
        OLDEST_READER => Ok(()),
        reader => name_reader(tx, reader).await,
    }
}

// The least byte string above every string that starts with `prefix`, or None when no string is.
fn after_prefix(prefix: &[u8]) -> Option<Vec<u8>> {
    let mut upper = prefix.to_vec();
    while let Some(last) = upper.pop() {
        if last < u8::MAX {
            upper.push(last + 1);
            return Some(upper);
        }
    }
    None
}

#[async_trait]
impl StateTxn for SqliteTxn {
    async fn get(&mut self, key: &RowKey) -> Result<Option<Row>, StateError> {
        read(&mut self.tx, key).await
    }

    async fn scan(&mut self, range: &RowRange) -> Result<Vec<Row>, StateError> {
        let table = range.table();
        let prefix = range.encoded_prefix();
        let upper = after_prefix(&prefix);
        let bound = if upper.is_some() { " AND key < ?" } else { "" };
        let statement = format!(
            "SELECT key, columns FROM {} WHERE key >= ?{bound} ORDER BY key",
            table.name()
        );
        let mut query = sqlx::query_as::<_, (Vec<u8>, Vec<u8>)>(AssertSqlSafe(statement)).bind(prefix);
        if let Some(upper) = upper {
            query = query.bind(upper);
        }
        let rows = query.fetch_all(&mut *self.tx).await.map_err(sql)?;
        rows.iter()
            .map(|(key, columns)| codec::decode(table, key, columns))
            .collect()
    }

    // The binding row is the store's: what the file is bound to, its counter and the MAC the commit computes. A put of
    // it changes nothing.
    async fn put(&mut self, row: Row) -> Result<(), StateError> {
        if matches!(row, Row::Binding(_)) {
            return Ok(());
        }
        self.writes(row.key().table())?;
        write(&mut self.tx, &row).await
    }

    async fn delete(&mut self, key: &RowKey) -> Result<(), StateError> {
        if *key == RowKey::Binding {
            return Err(StateError::WrongIdentity);
        }
        self.writes(key.table())?;
        let statement = format!("DELETE FROM {} WHERE key = ?", key.table().name());
        sqlx::query(AssertSqlSafe(statement))
            .bind(key.encoded())
            .execute(&mut *self.tx)
            .await
            .map_err(sql)?;
        Ok(())
    }

    async fn clear_key_tables(&mut self) -> Result<(), StateError> {
        self.written.key_tables = true;
        self.written.settles.clear();
        for table in Table::KEY.into_iter().chain(Table::WITH_KEYS) {
            let statement = format!("DELETE FROM {}", table.name());
            sqlx::query(AssertSqlSafe(statement))
                .execute(&mut *self.tx)
                .await
                .map_err(sql)?;
        }
        Ok(())
    }

    fn settle_keys(&mut self, settled: KeysSettled) {
        self.written.settles.add(settled);
    }

    async fn commit(self: Box<Self>) -> Result<Committed, StateError> {
        self.commit_holding(Box::new(())).await
    }

    async fn commit_holding(self: Box<Self>, held: Box<dyn Send>) -> Result<Committed, StateError> {
        let Self {
            tx,
            seal,
            written,
            lock,
            landing,
        } = *self;
        whole(&landing, async move {
            let committed = integrity::commit(&seal, tx, written).await;
            drop((lock, held));
            committed
        })
        .await
    }
}
