// A device that joined a team where it can't prove every member's hold on the key (0108): it rotates nothing that would
// drop them, and nothing that would keep them, before the person confirms each.

use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version};
use tablepro_keys::wrap::Recipient;

use super::service_facts::{FactsCache, ServiceFacts};
use super::{build, roster, secrets};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::scopes::Role;
use crate::api::state::{Holder, KeyVersionRow, KeyVersionState, Row, RowKey, StateTxn, TeamJoinRow};
use crate::api::transport::RejectedCode;
use crate::keys::KeyService;

impl KeyService {
    // Once nobody is left, the row of a device that waited at this version stays, empty, until the team moves on: the
    // rotation is still to come, and may fail the first time.
    pub(super) async fn keep_unproven(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
        row: &KeyVersionRow,
        unproven: Vec<Holder>,
    ) -> Result<(), SyncError> {
        let version = row.version;
        if unproven.is_empty()
            && (row.state != KeyVersionState::Ok || self.waited_here(&mut *txn, team, version).await?.is_none())
        {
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

    // Who is still unproven at `version`, None when this device never had to wait there.
    pub(super) async fn waited_here(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
        version: Version,
    ) -> Result<Option<Vec<Holder>>, SyncError> {
        Ok(match txn.get(&RowKey::TeamJoin(team)).await? {
            Some(Row::TeamJoin(join)) if join.version == version => Some(join.unproven),
            _ => None,
        })
    }

    // Whether the wait ended here and the rotation it was for has not landed, whatever the server says is due.
    pub(super) async fn owes_rotation(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<bool, SyncError> {
        let Some(Row::KeyVersion(row)) = txn
            .get(&RowKey::KeyVersion(ScopeName::Team(team), KeyPurpose::Team))
            .await?
        else {
            return Ok(false);
        };
        let ended = row.state == KeyVersionState::Ok
            && self
                .waited_here(&mut *txn, team, row.version)
                .await?
                .is_some_and(|left| left.is_empty());
        let roster = self.current_roster(txn, team).await?;
        Ok(ended && roster.and_then(|roster| roster.role).is_some_and(Role::manages_keys))
    }

    // Whether a rotation this device knows of has to come before anything is sealed.
    pub(super) async fn waits_or_owes(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<bool, SyncError> {
        Ok(self.owes_rotation(&mut *txn, team).await? || !self.unproven_in(txn, team, &[]).await?.is_empty())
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

    // The version wrapped to this account's own new keys while its rotation waits. The next computer it approves or
    // recovers on gets those alone (0100), and could open nothing of the team otherwise. Outside a rotation the server
    // takes a wrap from an owner or admin only. The caller holds the serial lock.
    pub(crate) async fn copy_to_new_keys(&self, team: TeamId) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        let (own, roster, book, row) = self.held_team(&mut *txn, team).await?;
        let copied = book.wraps_of(row.version).any(|wrap| {
            wrap.target.recipient == Recipient::Account(self.account()) && wrap.target.recipient_version == own.av
        });
        if copied || !roster.role.is_some_and(Role::manages_keys) {
            return Ok(());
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
                    what: "wrap a team key before this account's certificate is in the team",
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
                Ok(())
            }
            Err(SyncError::Rejected {
                code: RejectedCode::CreateOnly,
            }) => Ok(()),
            Err(other) => Err(other),
        }
    }
}
