// A device that joined a team where it can't prove every member's hold on the key (0108): it rotates nothing that would
// drop them, and hands the rotation to a teammate whose own device counted them. The person's Confirm proves one too.

use tablepro_keys::encoding::{AccountId, TeamId, Version};
use tablepro_keys::wrap::Recipient;

use super::build;
use super::roster;
use super::secrets;
use super::service_facts::{FactsCache, ServiceFacts};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::scopes::Role;
use crate::api::state::{Holder, KeyVersionState, Row, RowKey, StateTxn, TeamJoinRow};
use crate::api::transport::RejectedCode;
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
    pub(super) async fn end_handover(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<bool, SyncError> {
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

    // True when the rotation waits for a teammate. Every holder's app leaves a team to the member whose account keys
    // rotated last until the version in force is wrapped to those keys, so an owner or admin writes that wrap to
    // themselves. Nobody else may write one outside a rotation: their device reports the version instead (0100).
    pub(super) async fn hand_over(&self, team: TeamId, remove: &[AccountId]) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        if self.unproven_in(&mut *txn, team, remove).await?.is_empty() {
            return Ok(false);
        }
        let roster = self.roster_of(&mut *txn, team).await?;
        if !roster.role.is_some_and(Role::manages_keys) || !self.rotated_here(&mut *txn).await? {
            return Ok(true);
        }
        drop(txn);
        self.publish_certificates(team, false).await?;
        let mut txn = self.begin().await?;
        let (own, _, book, row) = self.held_team(&mut *txn, team).await?;
        let wrapped = book.wraps_of(row.version).any(|wrap| {
            wrap.target.recipient == Recipient::Account(self.account()) && wrap.target.recipient_version == own.av
        });
        if wrapped {
            return Ok(true);
        }
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        let certificate =
            roster::current_certificate(&mut facts, self.account())
                .await?
                .ok_or(SyncError::NotAllowed {
                    what: "hand a team rotation over before this account's certificate is in the team",
                })?;
        let key = secrets::team_key(self, team, &book, &mut facts, row.version, row.version).await?;
        let wrap = build::wrap_to(
            self.origin(),
            build::team_key(team, row.version),
            &key,
            &certificate,
            &self.signer(&own),
        )?;
        drop(txn);
        match self.push_team_set(team, std::slice::from_ref(&wrap)).await {
            Ok(txn) => {
                txn.commit().await?;
                Ok(true)
            }
            Err(SyncError::Rejected {
                code: RejectedCode::CreateOnly,
            }) => Ok(true),
            Err(other) => Err(other),
        }
    }
}
