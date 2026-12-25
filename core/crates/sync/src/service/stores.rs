// The stores as a pass found them: their identities, and the kinds that still owe a refill.

use std::collections::{BTreeSet, HashMap, HashSet};

use tablepro_records::Kind;

use super::{PassCtx, ServiceSync, Session, StoreSeen, begin};
use crate::api::adapter::StoreStamp;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, ScopeName};
use crate::api::scopes::ScopeInfo;
use crate::api::state::{Row, RowKey, RowRange, StateTxn, StoreRow, StoresKindRow, Table};

// The stores whose records another store held before: the saved queries, their folders and favourites split out of
// the history's file (K4h).
const SPLIT_FROM: [(&str, &str); 1] = [(
    crate::adapters::saved_queries::SAVED_QUERY_STORE,
    crate::adapters::history::HISTORY_STORE,
)];

// A store this file never saw, split out of one the file did see: its kinds keep their bases and merge as before, so
// an edit made offline before the split still goes up, and a refill the old store's name still owed moves with it
// (K4h; Codex review round 2). A file that never saw the old store either, as a new or stale one, refills as usual.
async fn carried_over(
    txn: &mut dyn StateTxn,
    store: &str,
    kind: Kind,
    known: &HashSet<String>,
) -> Result<bool, SyncError> {
    let Some((_, old)) = SPLIT_FROM.iter().find(|(new, _)| *new == store) else {
        return Ok(false);
    };
    if !known.contains(*old) {
        return Ok(false);
    }
    let name = KindName::of(kind);
    if txn
        .get(&RowKey::StoresKind((*old).to_owned(), name.clone()))
        .await?
        .is_some()
    {
        txn.delete(&RowKey::StoresKind((*old).to_owned(), name.clone())).await?;
        txn.put(Row::StoresKind(StoresKindRow {
            store: store.to_owned(),
            kind: name,
        }))
        .await?;
    }
    Ok(true)
}

impl ServiceSync {
    // Each store's identity against what the state saw (0054, Store identity; 0060). A store whose adapter refills, on
    // a new generation or a lower sequence, or when the state never saw it, as on the first pass or after a stale file,
    // owes each of its kinds a refill in `stores_kinds`, in the commit that moves its row (0066, Per-kind refills). A
    // kind takes it once its category is on, so a pass cut short, or a kind that is off, refills later.
    pub(super) async fn read_stores(&self, ctx: &mut PassCtx, scopes: &[ScopeInfo]) -> Result<(), SyncError> {
        // The stores the file held rows of as this pass began, before it writes any.
        let known: HashSet<String> = begin(&self.state)
            .await?
            .scan(&RowRange::Table(Table::Stores))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Store(row) => Some(row.store),
                _ => None,
            })
            .collect();
        let mut kinds: HashMap<String, BTreeSet<Kind>> = HashMap::new();
        for info in scopes {
            for adapter in self.adapters.in_scope(info.scope) {
                kinds
                    .entry(adapter.store().to_owned())
                    .or_default()
                    .insert(adapter.kind());
            }
        }
        for info in scopes {
            for adapter in self.adapters.in_scope(info.scope) {
                let store = adapter.store().to_owned();
                if let Some(seen) = ctx.stores.get_mut(&store) {
                    seen.scopes.insert(info.scope);
                    continue;
                }
                let start = adapter.identity().await?;
                let mut txn = begin(&self.state).await?;
                let stored = match txn.get(&RowKey::Store(store.clone())).await? {
                    Some(Row::Store(row)) => Some(StoreStamp {
                        generation: row.generation,
                        sequence: row.sequence,
                    }),
                    _ => None,
                };
                let marked = adapter.refills() && stored.is_none_or(|stored| start.needs_refill(stored));
                if marked {
                    for kind in kinds.get(&store).into_iter().flatten() {
                        if stored.is_none() && carried_over(txn.as_mut(), &store, *kind, &known).await? {
                            continue;
                        }
                        txn.put(Row::StoresKind(StoresKindRow {
                            store: store.clone(),
                            kind: KindName::of(*kind),
                        }))
                        .await?;
                    }
                    txn.put(Row::Store(StoreRow {
                        store: store.clone(),
                        generation: start.generation,
                        sequence: start.sequence,
                    }))
                    .await?;
                    self.check_stop()?;
                    txn.commit().await?;
                    txn = begin(&self.state).await?;
                }
                let owed = txn
                    .scan(&RowRange::Table(Table::StoresKinds))
                    .await?
                    .into_iter()
                    .filter_map(|row| match row {
                        Row::StoresKind(row) if row.store == store => row.kind.known(),
                        _ => None,
                    })
                    .collect();
                drop(txn);
                // The row this pass wrote, or the one the state held, so a store that moved on since gets its row.
                let seen = StoreSeen {
                    start,
                    stored: if marked { Some(start) } else { stored },
                    owed,
                    marked,
                    scopes: HashSet::from([info.scope]),
                };
                ctx.stores.insert(store, seen);
            }
        }
        Ok(())
    }

    // A store that went on has its newer sequence kept; the kinds it still owes a refill keep their marks.
    pub(super) async fn write_stores(&self, ctx: &PassCtx) -> Result<(), SyncError> {
        let mut rows = Vec::new();
        for (store, seen) in &ctx.stores {
            if let Some(row) = self.store_row(store, seen).await? {
                rows.push(row);
            }
        }
        if rows.is_empty() {
            return Ok(());
        }
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        for row in rows {
            txn.put(row).await?;
        }
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }

    // The store's identity now, unless it is the one the state holds or the store was replaced during the pass.
    async fn store_row(&self, store: &str, seen: &StoreSeen) -> Result<Option<Row>, SyncError> {
        let adapter = seen
            .scopes
            .iter()
            .flat_map(|scope| self.adapters.in_scope(*scope))
            .find(|adapter| adapter.store() == store);
        let Some(adapter) = adapter else {
            return Ok(None);
        };
        let now = adapter.identity().await?;
        let went_on = now.generation == seen.start.generation && now.sequence >= seen.start.sequence;
        Ok((went_on && seen.stored != Some(now)).then(|| {
            Row::Store(StoreRow {
                store: store.to_owned(),
                generation: now.generation,
                sequence: now.sequence,
            })
        }))
    }

    // The refills `scope`'s snapshot ends: each owed kind whose category is on and whose every scope has its snapshot
    // once `scope`'s is done, of a store not replaced during the pass, clears its mark in that commit. `except` waits,
    // and a kind that is off keeps its mark until it is on (0066, Per-kind refills).
    pub(super) async fn settled_refills(
        &self,
        ctx: &mut PassCtx,
        scope: ScopeName,
        except: Option<&str>,
    ) -> Result<Vec<RowKey>, SyncError> {
        let done = |held: &ScopeName| *held == scope || ctx.snapshots_done.contains(held);
        let mut settling: Vec<(String, Kind)> = Vec::new();
        for (store, seen) in ctx.stores.iter().filter(|(store, _)| except != Some(store.as_str())) {
            for kind in seen.owed.iter().filter(|kind| ctx.categories.syncs(**kind)) {
                // A scope this mode does not carry the kind in, as the personal scope of a teams-only pass, meets it
                // again when it arrives, so only the scopes that carry it take the refill.
                let scopes: Vec<ScopeName> = seen
                    .scopes
                    .iter()
                    .copied()
                    .filter(|held| ctx.categories_in(*held).syncs(*kind))
                    .filter(|held| {
                        self.adapters
                            .in_scope(*held)
                            .iter()
                            .any(|adapter| adapter.store() == store && adapter.kind() == *kind)
                    })
                    .collect();
                if scopes.contains(&scope) && scopes.iter().all(done) {
                    settling.push((store.clone(), *kind));
                }
            }
        }
        let mut cleared = Vec::new();
        for (store, kind) in settling {
            let Some(seen) = ctx.stores.get(&store) else {
                continue;
            };
            if !self.went_on(&store, seen).await? {
                continue;
            }
            if let Some(seen) = ctx.stores.get_mut(&store) {
                seen.owed.remove(&kind);
            }
            cleared.push(RowKey::StoresKind(store, KindName::of(kind)));
        }
        Ok(cleared)
    }

    // The store kept its generation and moved only forward since the pass began.
    async fn went_on(&self, store: &str, seen: &StoreSeen) -> Result<bool, SyncError> {
        let adapter = seen
            .scopes
            .iter()
            .flat_map(|scope| self.adapters.in_scope(*scope))
            .find(|adapter| adapter.store() == store);
        let Some(adapter) = adapter else {
            return Ok(false);
        };
        let now = adapter.identity().await?;
        Ok(now.generation == seen.start.generation && now.sequence >= seen.start.sequence)
    }

    // A restored, replaced or uncertain state file trusts none of its sync tables: every store that refills does, so
    // the pull wins, and what the provider never saw goes up as creates once the person picks Move my data (0054, A
    // stale file; 0073).
    pub(super) async fn refill_stale_file(&self, session: &mut Session) -> Result<(), SyncError> {
        if session.stale_handled {
            return Ok(());
        }
        if self.state.opened().sync_tables == crate::api::state::SyncTrust::Refill {
            self.check_stop()?;
            let mut txn = begin(&self.state).await?;
            for row in txn.scan(&RowRange::Table(Table::Stores)).await? {
                txn.delete(&row.key()).await?;
            }
            txn.delete(&RowKey::Move).await?;
            self.check_stop()?;
            txn.commit().await?;
        }
        session.stale_handled = true;
        Ok(())
    }
}
