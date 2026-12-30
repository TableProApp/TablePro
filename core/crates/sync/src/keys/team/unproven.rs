// A device that joined a team where it can't prove every member's hold on the key (0108): it rotates nothing that would
// drop them, and nothing that would keep them, before the person confirms each.

use tablepro_keys::encoding::{AccountId, TeamId, Version};

use super::roster;
use super::service_facts::{FactsCache, ServiceFacts};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::scopes::Role;
use crate::api::state::{Holder, KeyVersionState, Row, RowKey, StateTxn, TeamJoinRow};
use crate::keys::KeyService;

impl KeyService {
    pub(super) async fn keep_unproven(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
        version: Version,
        unproven: Vec<Holder>,
    ) -> Result<(), SyncError> {
        if unproven.is_empty() {
            txn.delete(&RowKey::TeamJoin(team)).await?;
        } else {
            txn.put(Row::TeamJoin(TeamJoinRow {
                team,
                version,
                unproven,
            }))
            .await?;
        }
        Ok(())
    }

    // The team moved to another version, so nobody is unproven at the one before. True when this device may have
    // reported that it waited there.
    pub(super) async fn end_wait(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<bool, SyncError> {
        let key = RowKey::TeamJoin(team);
        if txn.get(&key).await?.is_none() {
            return Ok(false);
        }
        txn.delete(&key).await?;
        let role = self.current_roster(txn, team).await?.and_then(|roster| roster.role);
        Ok(!role.is_some_and(Role::manages_keys))
    }

    // The members this device can't prove, whom a rotation without them named would drop.
    pub(crate) async fn unproven_in(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
        remove: &[AccountId],
    ) -> Result<Vec<AccountId>, SyncError> {
        let book = self.load_team(&mut *txn, team).await?;
        if book.row().is_none_or(|row| row.state != KeyVersionState::Ok) {
            return Ok(Vec::new());
        }
        let Some(roster) = self.current_roster(&mut *txn, team).await? else {
            return Ok(Vec::new());
        };
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        roster::unproven_members(self.origin(), &mut facts, &roster, &book, remove).await
    }

    // Whether the rotation this account owes the team waits for an owner or admin, who alone read this device's report.
    pub(crate) async fn waits_for_an_admin(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<bool, SyncError> {
        let role = self
            .current_roster(&mut *txn, team)
            .await?
            .and_then(|roster| roster.role);
        Ok(role.is_some_and(|role| !role.manages_keys()) && !self.unproven_in(txn, team, &[]).await?.is_empty())
    }

    // Whether a rotation of the team waits for the person: they confirm the unproven, or leave them out by name.
    pub(crate) async fn awaits_proof(&self, team: TeamId, remove: &[AccountId]) -> Result<bool, SyncError> {
        let mut remove = remove.to_vec();
        remove.extend(self.owed_marks(team).await?);
        let mut txn = self.begin().await?;
        Ok(!self.unproven_in(&mut *txn, team, &remove).await?.is_empty())
    }
}
