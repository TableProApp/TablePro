// A state file whose commit of a team's cursor, or of the personal scope's new epoch, can be made not to land, as a kill
// between a pull's store write or a push-back and it leaves the two.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tablepro_sync::api::error::StateError;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::state::{
    Committed, KeysSettled, Opened, Row, RowKey, RowRange, StateIdentity, StateStore, StateTxn,
};

pub struct Killable {
    inner: Arc<dyn StateStore>,
    armed: Arc<AtomicBool>,
    adoption: Arc<AtomicBool>,
}

impl Killable {
    pub fn new(inner: Arc<dyn StateStore>, armed: Arc<AtomicBool>, adoption: Arc<AtomicBool>) -> Self {
        Self { inner, armed, adoption }
    }
}

#[async_trait]
impl StateStore for Killable {
    fn identity(&self) -> &StateIdentity {
        self.inner.identity()
    }

    fn opened(&self) -> &Opened {
        self.inner.opened()
    }

    async fn begin(&self) -> Result<Box<dyn StateTxn>, StateError> {
        Ok(Box::new(KillableTxn {
            inner: self.inner.begin().await?,
            armed: Arc::clone(&self.armed),
            adoption: Arc::clone(&self.adoption),
            moves_items: false,
            moves_cursor: false,
            moves_epoch: false,
        }))
    }

    async fn purge(&self) -> Result<(), StateError> {
        self.inner.purge().await
    }
}

struct KillableTxn {
    inner: Box<dyn StateTxn>,
    armed: Arc<AtomicBool>,
    adoption: Arc<AtomicBool>,
    moves_items: bool,
    moves_cursor: bool,
    moves_epoch: bool,
}

#[async_trait]
impl StateTxn for KillableTxn {
    async fn get(&mut self, key: &RowKey) -> Result<Option<Row>, StateError> {
        self.inner.get(key).await
    }

    async fn scan(&mut self, range: &RowRange) -> Result<Vec<Row>, StateError> {
        self.inner.scan(range).await
    }

    async fn put(&mut self, row: Row) -> Result<(), StateError> {
        self.moves_items |= matches!(&row, Row::Base(base) if matches!(base.key.scope, ScopeName::Team(_)));
        self.moves_cursor |= matches!(&row, Row::Scope(row) if matches!(row.scope, ScopeName::Team(_)));
        if let Row::Scope(next) = &row
            && next.scope == ScopeName::Personal
        {
            let held = self.inner.get(&RowKey::Scope(next.scope)).await?;
            self.moves_epoch |= matches!(held, Some(Row::Scope(held)) if held.epoch != next.epoch);
        }
        self.inner.put(row).await
    }

    async fn delete(&mut self, key: &RowKey) -> Result<(), StateError> {
        self.inner.delete(key).await
    }

    async fn clear_key_tables(&mut self) -> Result<(), StateError> {
        self.inner.clear_key_tables().await
    }

    fn settle_keys(&mut self, settled: KeysSettled) {
        self.inner.settle_keys(settled);
    }

    async fn commit(self: Box<Self>) -> Result<Committed, StateError> {
        let stops = self.moves_items && self.moves_cursor && self.armed.swap(false, Ordering::SeqCst)
            || self.moves_epoch && self.adoption.swap(false, Ordering::SeqCst);
        if stops {
            return Err(StateError::Io {
                detail: "the process stopped".to_owned(),
            });
        }
        self.inner.commit().await
    }
}
