// Records a pull, a move from iCloud or the Mac's own store bring, each under its own id. Two of them,
// or one of them and one this store holds, can meet in one place under one name or one keyword; every
// device settles that the same way (core ADR 0052, Collisions; 0098).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::SystemTime;

use sqlx::{AssertSqlSafe, SqliteConnection};
use uuid::Uuid;

use crate::StorageError;
use crate::name_rules::{self, numbered_names};
use crate::unix_time::to_unix_millis;

use super::folders::{SavedQueryFolder, name_key};
use super::{MAX_NAME_CHARS, MAX_QUERY_BYTES, SavedQuery, keyword_form, keyword_key};

const IDS_PER_STATEMENT: usize = 500;

// Deeper than this a pulled folder sits at the top instead: every app draws the whole chain above a folder.
const MAX_FOLDER_DEPTH: usize = 64;

// A name past the length a local write takes keeps its first characters.
fn capped(name: &str) -> String {
    name.chars().take(MAX_NAME_CHARS).collect()
}

// The record created first keeps the place: the earliest `created_at`, then the lowest id compared as
// bytes, which orders the upper-case text the wire carries the same way.
pub(super) fn holds_first(left: (i64, Uuid), right: (i64, Uuid)) -> Ordering {
    left.0
        .cmp(&right.0)
        .then_with(|| left.1.as_bytes().cmp(right.1.as_bytes()))
}

// A keyword with no connection expands in every connection, so it meets every other.
pub(super) fn scopes_meet(left: Option<&str>, right: Option<&str>) -> bool {
    left.is_none() || right.is_none() || left == right
}

struct Query {
    rowid: Option<i64>,
    id: Uuid,
    owner: Option<String>,
    name: String,
    keyword: Option<String>,
    created_at: i64,
    settled: bool,
}

// The record id, its rowid and what the rule compares, for each query the store holds.
type StoredQuery = (i64, String, Option<String>, String, Option<String>, i64);

// Who meets in one place: each record's `created_at` and id.
type Contenders = Vec<(i64, Uuid)>;

pub(super) async fn put_queries(
    database: &mut SqliteConnection,
    incoming: &[SavedQuery],
    now: SystemTime,
) -> Result<Vec<Uuid>, StorageError> {
    let incoming = latest_versions(incoming, |query| query.id);
    for query in &incoming {
        if query.name.trim().is_empty() {
            return Err(StorageError::EmptyName);
        }
        if query.query.len() > MAX_QUERY_BYTES {
            return Err(StorageError::TooLarge {
                got: query.query.len(),
                limit: MAX_QUERY_BYTES,
            });
        }
    }
    let mut world = stored_queries(database).await?;
    for query in &incoming {
        take_query(&mut world, query);
    }
    let arriving: HashSet<Uuid> = incoming.iter().map(|query| query.id).collect();
    settle_query_names(&mut world, &arriving);
    let touched: HashSet<String> = incoming
        .iter()
        .filter_map(|query| world.get(&query.id)?.keyword.as_deref().map(keyword_key))
        .collect();
    settle_keywords(&mut world, &touched);
    write_queries(database, &world, &incoming, now).await?;
    Ok(world
        .values()
        .filter(|query| query.settled)
        .map(|query| query.id)
        .collect())
}

async fn stored_queries(database: &mut SqliteConnection) -> Result<BTreeMap<Uuid, Query>, StorageError> {
    let stored: Vec<StoredQuery> =
        sqlx::query_as("SELECT id, record_id, connection_id, name, keyword, created_at FROM saved_queries")
            .fetch_all(&mut *database)
            .await?;
    let mut world = BTreeMap::new();
    for (rowid, id, owner, name, keyword, created_at) in stored {
        let id = Uuid::parse_str(&id).map_err(|_| StorageError::Schema("record_id is not a UUID".to_owned()))?;
        world.insert(
            id,
            Query {
                rowid: Some(rowid),
                id,
                owner,
                name,
                keyword,
                created_at,
                settled: false,
            },
        );
    }
    Ok(world)
}

fn take_query(world: &mut BTreeMap<Uuid, Query>, query: &SavedQuery) {
    let rowid = world.get(&query.id).and_then(|held| held.rowid);
    let name = capped(&query.name);
    // The unique indexes compare the stored text, so a keyword is stored as `set_keyword` keeps it.
    let (keyword, cleared) = match query.keyword.as_deref().map(keyword_form) {
        None => (None, false),
        Some(Ok(keyword)) => {
            let changed = keyword
                .as_deref()
                .is_some_and(|kept| Some(kept) != query.keyword.as_deref());
            (keyword, changed)
        }
        Some(Err(_)) => (None, true),
    };
    world.insert(
        query.id,
        Query {
            rowid,
            id: query.id,
            owner: query.connection_id.map(|id| id.to_string()),
            settled: name != query.name || cleared,
            name,
            keyword,
            created_at: to_unix_millis(query.created_at),
        },
    );
}

async fn write_queries(
    database: &mut SqliteConnection,
    world: &BTreeMap<Uuid, Query>,
    incoming: &[SavedQuery],
    now: SystemTime,
) -> Result<(), StorageError> {
    let incoming_ids: HashSet<Uuid> = incoming.iter().map(|query| query.id).collect();
    let replaced: Vec<i64> = incoming
        .iter()
        .filter_map(|query| world.get(&query.id)?.rowid)
        .collect();
    delete_rows(database, "saved_queries", &replaced).await?;
    let stamp = to_unix_millis(now);
    let changed: Vec<&Query> = world
        .values()
        .filter(|query| query.settled && !incoming_ids.contains(&query.id))
        .collect();
    let rows: Vec<i64> = changed.iter().filter_map(|query| query.rowid).collect();
    if !rows.is_empty() {
        set_aside(database, "saved_queries", &rows).await?;
        for query in changed {
            sqlx::query("UPDATE temp.settled SET name = ?, keyword = ?, updated_at = ? WHERE id = ?")
                .bind(&query.name)
                .bind(&query.keyword)
                .bind(stamp)
                .bind(query.rowid)
                .execute(&mut *database)
                .await?;
        }
        put_back(database, "saved_queries").await?;
    }
    for query in incoming {
        let Some(settled) = world.get(&query.id) else {
            continue;
        };
        let updated_at = match settled.settled {
            true => stamp,
            false => to_unix_millis(query.updated_at),
        };
        sqlx::query(
            "INSERT INTO saved_queries (id, record_id, name, query, connection_id, connection_name, keyword, \
             folder_record_id, sort_order, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(settled.rowid)
        .bind(query.id.to_string())
        .bind(&settled.name)
        .bind(&query.query)
        .bind(&settled.owner)
        .bind(&query.connection_name)
        .bind(&settled.keyword)
        .bind(query.folder_id.map(|id| id.to_string()))
        .bind(query.order)
        .bind(settled.created_at)
        .bind(updated_at)
        .execute(&mut *database)
        .await?;
    }
    Ok(())
}

// The store holds no two queries of one connection, or of none, under one name, so a collision has one of the
// incoming in it.
fn settle_query_names(world: &mut BTreeMap<Uuid, Query>, arriving: &HashSet<Uuid>) {
    let mut places: BTreeMap<Option<String>, Contenders> = BTreeMap::new();
    for query in world.values() {
        places
            .entry(query.owner.clone())
            .or_default()
            .push((query.created_at, query.id));
    }
    let mut renamed = Vec::new();
    for mut contenders in places.into_values() {
        contenders.sort_by(|left, right| holds_first(*left, *right));
        let ranked: Vec<(Uuid, &str)> = contenders
            .iter()
            .filter_map(|(_, id)| Some((*id, world.get(id)?.name.as_str())))
            .collect();
        renamed.extend(numbered_names(&ranked, str::to_owned, |id| arriving.contains(&id)));
    }
    for (id, name) in renamed {
        if let Some(query) = world.get_mut(&id) {
            query.name = name;
            query.settled = true;
        }
    }
}

// In the order the rule gives, a record keeps its keyword unless one that meets it kept it first.
fn settle_keywords(world: &mut BTreeMap<Uuid, Query>, touched: &HashSet<String>) {
    let mut holders_of: BTreeMap<String, Vec<(i64, Uuid, Option<String>)>> = BTreeMap::new();
    for query in world.values() {
        if let Some(key) = query.keyword.as_deref().map(keyword_key)
            && touched.contains(&key)
        {
            holders_of
                .entry(key)
                .or_default()
                .push((query.created_at, query.id, query.owner.clone()));
        }
    }
    for mut holders in holders_of.into_values() {
        holders.sort_by(|left, right| holds_first((left.0, left.1), (right.0, right.1)));
        let mut kept: Vec<Option<String>> = Vec::new();
        for (_, id, owner) in holders {
            if kept.iter().any(|scope| scopes_meet(scope.as_deref(), owner.as_deref())) {
                if let Some(query) = world.get_mut(&id) {
                    query.keyword = None;
                    query.settled = true;
                }
            } else {
                kept.push(owner);
            }
        }
    }
}

struct Folder {
    rowid: Option<i64>,
    id: Uuid,
    owner: Option<String>,
    parent: Option<Uuid>,
    name: String,
    created_at: i64,
    settled: bool,
}

// The record id, its rowid, its place and what the rule compares, for each folder the store holds.
type StoredFolder = (i64, String, Option<String>, Option<String>, String, i64);

pub(super) async fn put_folders(
    database: &mut SqliteConnection,
    incoming: &[SavedQueryFolder],
    now: SystemTime,
) -> Result<Vec<Uuid>, StorageError> {
    let incoming = latest_versions(incoming, |folder| folder.id);
    // A name is stored in the form the list shows, which the sibling index then compares as the store does.
    let names: Vec<String> = incoming
        .iter()
        .map(|folder| capped(&name_rules::cleaned(&folder.name)))
        .collect();
    if names.iter().any(String::is_empty) {
        return Err(StorageError::EmptyName);
    }
    let mut world = stored_folders(database).await?;
    for (folder, name) in incoming.iter().zip(names) {
        let rowid = world.get(&folder.id).and_then(|held| held.rowid);
        world.insert(
            folder.id,
            Folder {
                rowid,
                id: folder.id,
                owner: folder.connection_id.map(|id| id.to_string()),
                parent: folder.parent_id,
                settled: name != folder.name,
                name,
                created_at: to_unix_millis(folder.created_at),
            },
        );
    }
    let ids: Vec<Uuid> = incoming.iter().map(|folder| folder.id).collect();
    break_cycles(&mut world, &ids);
    lift_deep_folders(&mut world, &ids);
    settle_folder_names(&mut world, &ids);
    write_folders(database, &world, &incoming, now).await?;
    Ok(world
        .values()
        .filter(|folder| folder.settled)
        .map(|folder| folder.id)
        .collect())
}

async fn stored_folders(database: &mut SqliteConnection) -> Result<BTreeMap<Uuid, Folder>, StorageError> {
    let stored: Vec<StoredFolder> = sqlx::query_as(
        "SELECT id, record_id, connection_id, parent_record_id, name, created_at FROM saved_query_folders",
    )
    .fetch_all(&mut *database)
    .await?;
    let parse = |text: &str| {
        Uuid::parse_str(text).map_err(|_| StorageError::Schema("saved query folder id is not a UUID".to_owned()))
    };
    let mut world: BTreeMap<Uuid, Folder> = BTreeMap::new();
    for (rowid, id, owner, parent, name, created_at) in stored {
        let id = parse(&id)?;
        world.insert(
            id,
            Folder {
                rowid: Some(rowid),
                id,
                owner,
                parent: parent.as_deref().map(parse).transpose()?,
                name,
                created_at,
                settled: false,
            },
        );
    }
    Ok(world)
}

async fn write_folders(
    database: &mut SqliteConnection,
    world: &BTreeMap<Uuid, Folder>,
    incoming: &[SavedQueryFolder],
    now: SystemTime,
) -> Result<(), StorageError> {
    let incoming_ids: HashSet<Uuid> = incoming.iter().map(|folder| folder.id).collect();
    let replaced: Vec<i64> = incoming
        .iter()
        .filter_map(|folder| world.get(&folder.id)?.rowid)
        .collect();
    delete_rows(database, "saved_query_folders", &replaced).await?;
    let stamp = to_unix_millis(now);
    let changed: Vec<&Folder> = world
        .values()
        .filter(|folder| folder.settled && !incoming_ids.contains(&folder.id))
        .collect();
    let rows: Vec<i64> = changed.iter().filter_map(|folder| folder.rowid).collect();
    if !rows.is_empty() {
        set_aside(database, "saved_query_folders", &rows).await?;
        // The rules only ever lift a held folder to the top, so a parent it keeps stays as stored.
        for folder in changed {
            sqlx::query(
                "UPDATE temp.settled SET name = ?, \
                 parent_record_id = CASE WHEN ? THEN NULL ELSE parent_record_id END, updated_at = ? WHERE id = ?",
            )
            .bind(&folder.name)
            .bind(folder.parent.is_none())
            .bind(stamp)
            .bind(folder.rowid)
            .execute(&mut *database)
            .await?;
        }
        put_back(database, "saved_query_folders").await?;
    }
    for folder in incoming {
        let Some(settled) = world.get(&folder.id) else {
            continue;
        };
        let updated_at = match settled.settled {
            true => stamp,
            false => to_unix_millis(folder.updated_at),
        };
        sqlx::query(
            "INSERT INTO saved_query_folders (id, record_id, connection_id, name, parent_record_id, sort_order, \
             created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(settled.rowid)
        .bind(folder.id.to_string())
        .bind(&settled.owner)
        .bind(&settled.name)
        .bind(settled.parent.map(|id| id.to_string()))
        .bind(folder.order)
        .bind(settled.created_at)
        .bind(updated_at)
        .execute(&mut *database)
        .await?;
    }
    Ok(())
}

// Two held rows can trade names in one write, and an update in place would meet the name the other still holds, as
// SQLite checks a unique index row by row. The rows the rules change wait in `temp.settled`, out of the table and its
// indexes, while their new values are written there, and `put_back` returns them under their rowids.
async fn set_aside(database: &mut SqliteConnection, table: &str, rows: &[i64]) -> Result<(), StorageError> {
    sqlx::query(AssertSqlSafe(format!(
        "CREATE TEMP TABLE settled AS SELECT * FROM main.{table} WHERE 0"
    )))
    .execute(&mut *database)
    .await?;
    for chunk in rows.chunks(IDS_PER_STATEMENT) {
        let sql = format!(
            "INSERT INTO temp.settled SELECT * FROM main.{table} WHERE id IN ({})",
            vec!["?"; chunk.len()].join(",")
        );
        let mut statement = sqlx::query(AssertSqlSafe(sql));
        for id in chunk {
            statement = statement.bind(id);
        }
        statement.execute(&mut *database).await?;
    }
    delete_rows(database, table, rows).await
}

async fn put_back(database: &mut SqliteConnection, table: &str) -> Result<(), StorageError> {
    sqlx::query(AssertSqlSafe(format!(
        "INSERT INTO main.{table} SELECT * FROM temp.settled"
    )))
    .execute(&mut *database)
    .await?;
    sqlx::query("DROP TABLE temp.settled").execute(&mut *database).await?;
    Ok(())
}

// The folders on the cycle above `start`, if its parents lead back into one. A parent this store does not hold
// ends the walk, as it reads as the top level.
fn cycle_above(world: &BTreeMap<Uuid, Folder>, start: Uuid) -> Option<Vec<Uuid>> {
    let mut path: Vec<Uuid> = vec![start];
    let mut above = world.get(&start).and_then(|folder| folder.parent);
    while let Some(id) = above {
        if let Some(at) = path.iter().position(|seen| *seen == id) {
            return Some(path.split_off(at));
        }
        path.push(id);
        above = world.get(&id).and_then(|folder| folder.parent);
    }
    None
}

// Two moves on two devices can close a cycle no single write made, and refusing it would refuse every later
// pull of those records. The folder on it created last goes to the top, on every device alike.
fn break_cycles(world: &mut BTreeMap<Uuid, Folder>, incoming: &[Uuid]) {
    for start in incoming {
        while let Some(cycle) = cycle_above(world, *start) {
            let newest = cycle
                .iter()
                .filter_map(|id| world.get(id).map(|folder| (folder.created_at, folder.id)))
                .max_by(|left, right| holds_first(*left, *right));
            let Some(folder) = newest.and_then(|(_, id)| world.get_mut(&id)) else {
                break;
            };
            folder.parent = None;
            folder.settled = true;
        }
    }
}

fn depth(world: &BTreeMap<Uuid, Folder>, start: Uuid) -> usize {
    let mut levels = 0;
    let mut above = world.get(&start).and_then(|folder| folder.parent);
    while let Some(id) = above.filter(|id| world.contains_key(id)) {
        levels += 1;
        above = world.get(&id).and_then(|folder| folder.parent);
    }
    levels
}

fn lift_deep_folders(world: &mut BTreeMap<Uuid, Folder>, incoming: &[Uuid]) {
    for id in incoming {
        if depth(world, *id) >= MAX_FOLDER_DEPTH
            && let Some(folder) = world.get_mut(id)
        {
            folder.parent = None;
            folder.settled = true;
        }
    }
}

type FolderPlace = (Option<String>, Option<Uuid>);

// A folder arrives in a place when it is pulled there or lifted there out of a cycle or past the depth cap.
fn settle_folder_names(world: &mut BTreeMap<Uuid, Folder>, incoming: &[Uuid]) {
    let mut places: BTreeMap<FolderPlace, Contenders> = BTreeMap::new();
    for folder in world.values() {
        places
            .entry((folder.owner.clone(), folder.parent))
            .or_default()
            .push((folder.created_at, folder.id));
    }
    let arriving = |id: Uuid| incoming.contains(&id) || world.get(&id).is_some_and(|folder| folder.settled);
    let mut renamed = Vec::new();
    for mut contenders in places.into_values() {
        contenders.sort_by(|left, right| holds_first(*left, *right));
        let ranked: Vec<(Uuid, &str)> = contenders
            .iter()
            .filter_map(|(_, id)| Some((*id, world.get(id)?.name.as_str())))
            .collect();
        renamed.extend(numbered_names(&ranked, name_key, arriving));
    }
    for (id, name) in renamed {
        if let Some(folder) = world.get_mut(&id) {
            folder.name = name;
            folder.settled = true;
        }
    }
}

// A record listed twice is written once, as its last version, in the place its first came.
fn latest_versions<T: Clone>(records: &[T], id: impl Fn(&T) -> Uuid) -> Vec<T> {
    let mut order: Vec<Uuid> = Vec::new();
    let mut latest: HashMap<Uuid, T> = HashMap::new();
    for record in records {
        if latest.insert(id(record), record.clone()).is_none() {
            order.push(id(record));
        }
    }
    order.into_iter().filter_map(|id| latest.remove(&id)).collect()
}

async fn delete_rows(database: &mut SqliteConnection, table: &str, ids: &[i64]) -> Result<(), StorageError> {
    for chunk in ids.chunks(IDS_PER_STATEMENT) {
        let sql = format!("DELETE FROM {table} WHERE id IN ({})", vec!["?"; chunk.len()].join(","));
        let mut statement = sqlx::query(AssertSqlSafe(sql));
        for id in chunk {
            statement = statement.bind(id);
        }
        statement.execute(&mut *database).await?;
    }
    Ok(())
}
