// A pull takes nothing for a copy kept on the device, yet its cursor passes it: once the copy syncs again, or a push
// conflict's pull brings no copy, the scope reads a snapshot, as a kind turned on again does (0105).

use std::collections::HashSet;

use tablepro_records::Kind;

use super::{ServiceSync, begin};
use crate::api::error::SyncError;
use crate::api::ids::{KindName, RecordKey, ScopeName};
use crate::api::state::{Row, RowKey, RowRange, Standing, StateTxn, Table};

// The personal and history scopes' next pulls read a snapshot, in the commit that lets a kept copy sync again.
pub(super) async fn read_personal_again(txn: &mut dyn StateTxn) -> Result<(), SyncError> {
    for scope in [ScopeName::Personal, ScopeName::History] {
        if let Some(Row::Scope(mut row)) = txn.get(&RowKey::Scope(scope)).await? {
            row.read_kinds.clear();
            txn.put(Row::Scope(row)).await?;
        }
    }
    Ok(())
}

impl ServiceSync {
    // In one commit, so a crash before the snapshot still reads it.
    pub(super) async fn read_rejoined(&self, scope: ScopeName) -> Result<(), SyncError> {
        if scope != ScopeName::Personal {
            return Ok(());
        }
        let name = KindName::of(Kind::Connection);
        let kept: Vec<RecordKey> = begin(&self.state)
            .await?
            .scan(&RowRange::ScopeKind(Table::Standing, scope, name))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::Standing(row) if row.standing == Standing::LocalOnly => Some(row.key),
                _ => None,
            })
            .collect();
        if kept.is_empty() {
            return Ok(());
        }
        let Some(adapter) = self
            .adapters
            .in_scope(scope)
            .into_iter()
            .find(|adapter| adapter.kind() == Kind::Connection)
        else {
            return Ok(());
        };
        let Ok(connections) = adapter.records(scope).await else {
            return Ok(());
        };
        let syncing: HashSet<&str> = connections
            .records
            .iter()
            .filter(|record| record.standing == Standing::Syncs)
            .map(|record| record.record_id.as_str())
            .collect();
        let back: Vec<RecordKey> = kept
            .into_iter()
            .filter(|key| syncing.contains(key.record_id.as_str()))
            .collect();
        if back.is_empty() {
            return Ok(());
        }
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        for key in back {
            txn.delete(&RowKey::Standing(key)).await?;
        }
        read_personal_again(txn.as_mut()).await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }

    pub(super) async fn read_again(&self, scope: ScopeName) -> Result<(), SyncError> {
        self.check_stop()?;
        let mut txn = begin(&self.state).await?;
        let Some(Row::Scope(mut row)) = txn.get(&RowKey::Scope(scope)).await? else {
            return Ok(());
        };
        row.read_kinds.clear();
        txn.put(Row::Scope(row)).await?;
        self.check_stop()?;
        txn.commit().await?;
        Ok(())
    }
}
