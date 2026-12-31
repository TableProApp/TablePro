use std::collections::HashMap;

use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_records::Kind;

use super::{ServiceSync, Session, begin};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::scopes::{ScopeInfo, ScopePolicies, ScopesAnswer, ScopesBody};
use crate::api::state::{Row, RowKey, RowRange, ScopeRow, Table, TeamScopeRow};
use crate::api::transport::{Proof, TransportError};
use crate::keys::newer_suite::forget_held_keys;

impl ServiceSync {
    // `GET /v2/sync/scopes` with the last body's ETag; 304 keeps the body this session holds. The proof makes the
    // server say whether this device is approved.
    pub(super) async fn poll_scopes(&self, session: &mut Session) -> Result<ScopesBody, SyncError> {
        let proof = self.keys.dpop_key().await?.map_or(Proof::None, Proof::Dpop);
        let held = session.body.is_some().then(|| session.etag.clone()).flatten();
        let added = self.keys.people_to_confirm().await;
        match self.transport.scopes(held, proof).await? {
            ScopesAnswer::Body {
                mut body,
                etag,
                served_to,
            } => {
                self.keep_team_scopes(&mut body).await?;
                self.leave_teams(&body).await?;
                self.saw_scopes(&body, served_to);
                session.etag = Some(etag);
                session.body = Some(*body);
            }
            ScopesAnswer::NotModified => {}
        }
        if let Some(body) = &session.body {
            self.offer_events(body);
            self.forget_taken_out(added, body).await;
        }
        session.body.clone().ok_or(SyncError::Transport(TransportError::Server {
            status: 304,
            code: "not_modified_without_body".to_owned(),
            retry_after_ms: None,
        }))
    }

    // `added` were all put in before the server wrote `body`, so whoever it leaves out was taken out since. Put back by
    // someone else, they are that person's to confirm.
    async fn forget_taken_out(&self, added: Vec<(TeamId, AccountId)>, body: &ScopesBody) {
        for (vault, account) in added {
            let listed = body.scopes.iter().any(|info| {
                info.scope == ScopeName::Team(vault) && info.members.iter().any(|member| member.account == account)
            });
            if !listed {
                self.keys.confirm_no_more(vault, account).await;
            }
        }
    }

    // Every team scope the body lists, so a device can tell a first vault from one it never heard of. A scope once
    // listed as a team's vault stays one, on this device and in `body`: under a first vault's rule anyone could start its
    // key (0163).
    async fn keep_team_scopes(&self, body: &mut ScopesBody) -> Result<(), SyncError> {
        let kept: HashMap<ScopeName, TeamScopeRow> = self
            .team_scopes()
            .await?
            .into_iter()
            .map(|row| (row.scope, row))
            .collect();
        let mut listed = HashMap::new();
        for info in &mut body.scopes {
            if !matches!(info.scope, ScopeName::Team(_)) {
                continue;
            }
            let mut row = TeamScopeRow {
                scope: info.scope,
                team: info.team,
                name: info.name.clone(),
            };
            if !row.is_vault()
                && let Some(vault) = kept.get(&info.scope).filter(|row| row.is_vault())
            {
                row.team = vault.team;
                info.team = vault.team;
            }
            listed.insert(info.scope, row);
        }
        for (scope, row) in kept.iter().filter(|(_, row)| row.is_vault()) {
            listed.entry(*scope).or_insert_with(|| row.clone());
        }
        if listed == kept {
            return Ok(());
        }
        let mut txn = begin(&self.state).await?;
        for scope in kept.keys().filter(|scope| !listed.contains_key(scope)) {
            txn.delete(&RowKey::TeamScope(*scope)).await?;
        }
        for row in listed.into_values() {
            txn.put(Row::TeamScope(row)).await?;
        }
        txn.commit().await?;
        Ok(())
    }

    // A team that no longer lists this account gives it no role, also after a start offline, while its row stays for
    // the edits still here. One whose waiting keys go is read from a snapshot once it lists the account again, so nothing
    // it still serves is missed.
    async fn leave_teams(&self, body: &ScopesBody) -> Result<(), SyncError> {
        let left = |scope: ScopeName| {
            matches!(scope, ScopeName::Team(_)) && !body.scopes.iter().any(|info| info.scope == scope)
        };
        let mut txn = begin(&self.state).await?;
        let forgotten = forget_held_keys(txn.as_mut(), left).await?;
        let mut changed = !forgotten.is_empty();
        for row in txn.scan(&RowRange::Table(Table::Scopes)).await? {
            let Row::Scope(mut row) = row else { continue };
            let forgets = forgotten.contains(&row.scope);
            if !forgets && (row.role.is_none() || !left(row.scope)) {
                continue;
            }
            if forgets {
                row.cursor = None;
            }
            row.role = None;
            changed = true;
            // Only a vault that was listed: one made a moment ago isn't yet.
            if let ScopeName::Team(vault) = row.scope {
                txn.delete(&RowKey::VaultRequest(vault)).await?;
            }
            txn.put(Row::Scope(row)).await?;
        }
        if changed {
            txn.commit().await?;
        }
        Ok(())
    }

    // The team scopes of the last body, and each vault an earlier one listed, which a restart keeps for the time before
    // the next one.
    pub async fn team_scopes(&self) -> Result<Vec<TeamScopeRow>, SyncError> {
        let rows = begin(&self.state)
            .await?
            .scan(&RowRange::Table(Table::TeamScopes))
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::TeamScope(row) => Some(row),
                _ => None,
            })
            .collect())
    }

    pub(super) async fn scope_row(&self, scope: ScopeName) -> Result<Option<ScopeRow>, SyncError> {
        let mut txn = begin(&self.state).await?;
        match txn.get(&RowKey::Scope(scope)).await? {
            Some(Row::Scope(row)) => Ok(Some(row)),
            _ => Ok(None),
        }
    }
}

// What the scopes body says of a scope, which a pull keeps in its row. The epoch and lineage are adopted only once a
// refill against them is done.
pub(super) fn refresh(row: &mut ScopeRow, info: &ScopeInfo) {
    row.role = info.role;
    row.horizon = Some(info.horizon);
    row.policies = info.policies;
    row.rotation_due = info.rotation_due;
}

// A kind a switch turns off in the scope sends nothing (0051, Policies). Key objects sync whatever `personal_sync` says.
pub(super) fn kind_off(policies: ScopePolicies, scope: ScopeName, kind: Kind) -> bool {
    let off = |switch: Option<bool>| switch == Some(false);
    match scope {
        ScopeName::Personal => {
            !kind.is_key()
                && (off(policies.personal_sync) || (kind == Kind::SecretEnvelope && off(policies.password_sync)))
        }
        ScopeName::History => kind == Kind::HistoryEntry && (off(policies.personal_sync) || off(policies.history_sync)),
        ScopeName::Team(_) => kind == Kind::SecretEnvelope && off(policies.password_sync),
    }
}
