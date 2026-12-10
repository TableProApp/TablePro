// 0126: a team copy 0.73 to 0.86 published holds a tunnel command, which a build before 0126 dropped on pull, so the
// store never took it while the base kept the server's copy. Its members now wait for the person, so the store's lack
// would read as this device's removal at the next push or merge. Once per team, before the first pass pulls or pushes
// it, each member the base holds and the store lacks waits as a pulled change does, and the store keeps what it holds.
// The mark sits in the store's record of the team, so a removal made here later goes up as any edit does.

use serde_json::Value;
use tablepro_records::Kind;

use super::super::{ServiceSync, begin};
use super::team_of;
use crate::adapters::approval;
use crate::adapters::fields::set;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::state::{BaseRow, Row, RowRange, Standing, Table};

const TUNNEL: &str = "/tunnelCommand";

fn tunnel_of(base: &BaseRow) -> Option<&Value> {
    base.fields
        .as_ref()
        .filter(|_| base.deleted.is_none())
        .and_then(|fields| fields.get("tunnelCommand"))
        .filter(|tunnel| !tunnel.is_null())
}

impl ServiceSync {
    // A team with no state row was never pulled, so no build before 0126 left it a base. With no store attached, as
    // the engine's own tests run, nothing could record that it ran, so it waits for one.
    pub(in crate::service) async fn ask_kept_tunnels(&self) -> Result<(), SyncError> {
        if self.team_library.attached.get().is_none() || self.team_library_off() {
            return Ok(());
        }
        let mut teams = Vec::new();
        for row in begin(&self.state).await?.scan(&RowRange::Table(Table::Scopes)).await? {
            if let Row::Scope(row) = row
                && team_of(row.scope).is_some()
            {
                teams.push(row.scope);
            }
        }
        for scope in teams {
            if self.team_local(scope).await?.tunnels_asked {
                continue;
            }
            self.ask_tunnels_of(scope).await?;
            self.update_local(scope, |local| local.tunnels_asked = true).await?;
        }
        Ok(())
    }

    // The rows commit before the mark, so a crash between the two asks again, and a row already there asks nothing new.
    async fn ask_tunnels_of(&self, scope: ScopeName) -> Result<(), SyncError> {
        let Some(adapter) = self
            .adapters
            .in_scope(scope)
            .into_iter()
            .find(|adapter| adapter.kind() == Kind::LibraryConnection)
        else {
            return Ok(());
        };
        let records = adapter.records(scope).await?.records;
        let bases = self.bases_in(scope, Kind::LibraryConnection).await?;
        let mut txn = begin(&self.state).await?;
        let mut asked = false;
        for base in &bases {
            let Some(tunnel) = tunnel_of(base) else {
                continue;
            };
            let Some(stored) = records
                .iter()
                .find(|record| record.record_id == base.key.record_id && record.standing != Standing::LocalOnly)
            else {
                continue;
            };
            let mut pulled = stored.fields.clone();
            set(&mut pulled, TUNNEL, Some(tunnel.clone()));
            let rows = approval::rows_of(txn.as_mut(), &base.key).await?;
            let split = approval::split(Kind::LibraryConnection, &base.key, Some(&stored.fields), &pulled, &rows);
            for row in split.put {
                txn.put(Row::Approval(row)).await?;
                asked = true;
            }
        }
        if asked {
            self.check_stop()?;
            txn.commit().await?;
        }
        Ok(())
    }
}
