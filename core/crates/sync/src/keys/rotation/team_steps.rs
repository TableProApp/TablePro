// The team rotations an account rotation owes, each run once.

use tablepro_keys::body::KeyObject;
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version};

use super::super::KeyService;
use super::account_rotation::{Resent, Standing, certificate_signature};
use super::review::TeamSteps;
use super::rotation_flows;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{TeamFlows, TeamKeys};
use crate::api::state::{KeyPendingRow, KeyVersionState, PendingFlow, Row, RowKey, RowRange, StateTxn, Table};
use crate::api::transport::{RejectedCode, TransportError};

impl KeyService {
    // The change set at `av` resent while its candidates have not applied, then, once this device holds the account
    // at `av`, each team of the account: this account's certificate copied in as `key.member`, and each team where it
    // held the key when the flow began rotated without the members the review marked, whether or not the server still
    // lists them. A rotation another device won at that `av` leaves nothing of this flow to do. A team the server does
    // not take yet, or whose key this device cannot reach yet, waits for a later pass; one it refuses is recorded,
    // tried again on the next pass, and holds no removal back (0056, Removing a device). A call that fails on the
    // network ends the steps with that error once the flow's row is written, so the pass backs off (0100).
    pub(super) async fn team_steps(&self, flow: PendingFlow) -> Result<(), SyncError> {
        let Some((av, mut steps)) = self.steps_to_run(flow).await? else {
            return Ok(());
        };
        // Nothing to judge until a pass read the teams with this device approved; it asks for none itself, so a
        // device that waits is not woken on every pass (0100).
        let Some(teams) = self.account_teams().await? else {
            return Ok(());
        };
        let mut waiting = false;
        for (team, row) in teams {
            if steps.done.contains(&team) {
                continue;
            }
            let mut failed = None;
            match self.team_step(team, av, &steps, row).await {
                Ok(Step::Done) => {
                    steps.retry.retain(|(retried, _)| *retried != team);
                    steps.stuck.retain(|stuck| *stuck != team);
                    steps.done.push(team);
                }
                Ok(Step::Wait) => waiting = true,
                Ok(Step::Retry(version)) => {
                    steps.retry.retain(|(retried, _)| *retried != team);
                    steps.retry.push((team, version));
                    waiting = true;
                }
                Err(error @ SyncError::Transport(_)) => failed = Some(error),
                Err(
                    SyncError::Rejected { .. }
                    | SyncError::Keys(_)
                    | SyncError::NotAllowed { .. }
                    | SyncError::TeamNotRead { .. }
                    | SyncError::Locked { .. },
                ) => {
                    if !steps.stuck.contains(&team) {
                        steps.stuck.push(team);
                    }
                }
                Err(other) => return Err(other),
            }
            let _serial = self.serialized().await;
            let mut txn = self.begin().await?;
            // A later rotation of this device carried what this flow owed and ended it meanwhile: nothing is left to
            // write back.
            if txn.get(&RowKey::KeyPending(flow)).await?.is_none() {
                return Ok(());
            }
            txn.put(Row::KeyPending(KeyPendingRow {
                flow,
                state: steps.encode(),
            }))
            .await?;
            txn.commit().await?;
            if let Some(error) = failed {
                return Err(error);
            }
        }
        // A team the server refused stays recorded and goes up again on the next pass; the row holds no removal back.
        if waiting || !steps.stuck.is_empty() {
            return Ok(());
        }
        self.end_team_steps(flow).await
    }

    // The `av` and team steps of `flow` once its account change set stands as this device's own, under one hold of
    // the serial lock: a recovery retried at the same `av` meanwhile writes the row again and stores keys a lost or gone
    // flow must not erase. Steps Sign Out kept have no change set left to settle.
    async fn steps_to_run(&self, flow: PendingFlow) -> Result<Option<(Version, TeamSteps)>, SyncError> {
        let _serial = self.serialized().await;
        let steps = {
            let mut txn = self.begin().await?;
            match txn.get(&RowKey::KeyPending(flow)).await? {
                Some(Row::KeyPending(row)) => TeamSteps::decode(&row.state)?,
                _ => return Ok(None),
            }
        };
        let av = match flow {
            PendingFlow::OwedTeamSteps { av } => return Ok(Some((av, steps))),
            PendingFlow::AccountRotation { av } => av,
            PendingFlow::Approval { .. } | PendingFlow::ResetProposal { .. } | PendingFlow::StopWithdrawal { .. } => {
                return Ok(None);
            }
        };
        if !self.comes_next(av, &steps).await? {
            return Ok(None);
        }
        match self.rotation_standing_locked(av, &steps).await? {
            Standing::Theirs => {
                self.drop_lost_rotation(av, &steps).await?;
                return Ok(None);
            }
            Standing::Gone => {
                self.end_gone_flow(av, &steps).await?;
                return Ok(None);
            }
            Standing::Held => return Ok(None),
            Standing::Unsent => {
                if let Resent::Refused(code) = self.push_own_candidates(av).await? {
                    if steps.after.is_some() {
                        self.second_refused(&code);
                        return Ok(None);
                    }
                    return Err(SyncError::Rejected { code });
                }
                if self.rotation_standing_locked(av, &steps).await? != Standing::Ours {
                    return Ok(None);
                }
            }
            Standing::Ours => {}
        }
        // The second change's own steps rotate the teams, under keys every teammate can follow.
        let mut txn = self.begin().await?;
        if self.second_steps(txn.as_mut(), av).await?.is_some() {
            return Ok(None);
        }
        Ok(Some((av, steps)))
    }

    // The account's teams are those a scopes body read with this device approved lists, each judged once the engine's
    // pull of it caught up after such a body and its roster was read, with where this device stands on each team's
    // key. None until then: a device that just recovered, or that was approved, has read none yet (0051, `members`).
    async fn account_teams(&self) -> Result<Option<Vec<(TeamId, TeamRow)>>, SyncError> {
        let body = self.scopes_body().await?;
        let approved = body
            .scopes
            .iter()
            .any(|info| info.scope == ScopeName::Personal && info.approved == Some(true));
        let teams: Vec<TeamId> = body
            .scopes
            .iter()
            .filter_map(|info| match info.scope {
                ScopeName::Team(team) => Some(team),
                _ => None,
            })
            .collect();
        // A team's roster counts only in the epoch the device synced it in, and that is the body's; a team that
        // refills against a new epoch has none in force yet.
        let mut unread = false;
        let mut txn = self.begin().await?;
        for team in &teams {
            let roster = self.current_roster(txn.as_mut(), *team).await?;
            unread |= !roster.is_some_and(|roster| roster.epoch() == Some(body.epoch));
        }
        drop(txn);
        if !approved || unread {
            return Ok(None);
        }
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        let mut rows = Vec::with_capacity(teams.len());
        for team in teams {
            rows.push((team, self.team_row(txn.as_mut(), team).await?));
        }
        Ok(Some(rows))
    }

    async fn team_row(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<TeamRow, SyncError> {
        let account = self.account();
        Ok(
            match txn
                .get(&RowKey::KeyVersion(ScopeName::Team(team), KeyPurpose::Team))
                .await?
            {
                Some(Row::KeyVersion(row)) => {
                    let holds = row.holders.iter().any(|holder| holder.account == account);
                    match row.state {
                        KeyVersionState::Ok => TeamRow::Ok { holds },
                        KeyVersionState::Stopped => TeamRow::Stopped { holds },
                        KeyVersionState::Ended => TeamRow::Ended,
                    }
                }
                _ if self.load_team(txn, team).await?.versions().next().is_some() => TeamRow::Unjudged,
                _ => TeamRow::Missing,
            },
        )
    }

    // One team's step. Two holders that rotate at once are serialized: the second meets `create_only`, pulls, and
    // rotates again only if a rotation is still due (0056, Version records).
    async fn team_step(&self, team: TeamId, av: Version, steps: &TeamSteps, row: TeamRow) -> Result<Step, SyncError> {
        match self.publish_member_certificate(team).await {
            // A team this account has left takes nothing more from it.
            Err(SyncError::Transport(TransportError::SeatRequired | TransportError::NotFound)) => {
                return Ok(Step::Done);
            }
            other => other?,
        }
        let named = steps.held.as_ref().is_some_and(|held| held.contains(&team));
        let holds = matches!(row, TeamRow::Ok { holds: true } | TeamRow::Stopped { holds: true });
        match row {
            // The team's next pull brings its row back, or its stop clears: until then this device cannot rotate it,
            // and every other holder leaves the rotation to this flow (0056, A member's account keys rotate).
            TeamRow::Unjudged => return Ok(Step::Wait),
            _ if !named && !holds => return Ok(Step::Done),
            TeamRow::Missing | TeamRow::Stopped { .. } => return Ok(Step::Wait),
            // The key ended here, or another holder left this account out: nothing of it is this device's to rotate.
            TeamRow::Ended | TeamRow::Ok { holds: false } => return Ok(Step::Done),
            TeamRow::Ok { holds: true } => {}
        }
        let marked = steps.removals_for(team);
        if self.owed_rotation_met(team, av, &marked).await? {
            return Ok(Step::Done);
        }
        let keys = self.team_keys(team).await?;
        // The server takes a rotation from a member who may not confirm only while one is due, so once someone else's met
        // the mark theirs would be refused on every pass.
        let me = self.account();
        let settled = !keys.rotation_due
            && keys
                .members
                .iter()
                .any(|member| member.account == me && !member.role.manages_keys());
        // A device recovering with R had read no team's holders when the flow began, so it named none.
        if (!named || settled) && !self.rotation_still_due(team, av, &keys, &marked).await? {
            return Ok(Step::Done);
        }
        if let Some((_, met_at)) = steps.retry.iter().find(|(retried, _)| *retried == team) {
            if keys.version.is_none_or(|version| version <= *met_at) {
                return Ok(Step::Wait);
            }
            if !self.rotation_still_due(team, av, &keys, &marked).await? {
                return Ok(Step::Done);
            }
        }
        // Only a holder that opens the version can rotate it. The next one an owner or admin writes for this device's
        // report brings the key back, and the step runs again only when a marked member holds it.
        if self.team_key_lost(team).await? {
            return Ok(Step::Retry(keys.version.unwrap_or(Version::FIRST)));
        }
        // The next version is there and waits for the person to accept someone's changed key.
        if self.version_behind_key_change(team).await?.is_some() {
            return Ok(Step::Wait);
        }
        if self.awaits_proof(team, &marked).await? {
            let _serial = self.serialized().await;
            self.copy_to_new_keys(team).await?;
            return Ok(Step::Wait);
        }
        match self.rotate_team_owed(team, av, &marked).await {
            Err(SyncError::Rejected {
                code: RejectedCode::CreateOnly,
            }) => Ok(Step::Retry(keys.version.unwrap_or(Version::FIRST))),
            other => other.map(|()| Step::Done),
        }
    }

    // The teams a flow named whose step has not run yet. What answers a report ends the step only once the step itself met
    // the version it cannot open, so the report waits for it.
    pub(crate) async fn steps_not_run(&self, txn: &mut dyn StateTxn) -> Result<Vec<TeamId>, SyncError> {
        let mut teams = Vec::new();
        for flow in team_step_flows(&mut *txn).await? {
            let Some(Row::KeyPending(row)) = txn.get(&RowKey::KeyPending(flow)).await? else {
                continue;
            };
            let steps = TeamSteps::decode(&row.state)?;
            let ran = |team: &TeamId| {
                steps.done.contains(team)
                    || steps.stuck.contains(team)
                    || steps.retry.iter().any(|(retried, _)| retried == team)
            };
            teams.extend(steps.held.iter().flatten().copied().filter(|team| !ran(team)));
        }
        Ok(teams)
    }

    async fn team_key_lost(&self, team: TeamId) -> Result<bool, SyncError> {
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        self.team_key_out_of_reach(txn.as_mut(), team).await
    }

    // Due unless a holder of the version in force wrapped it to this account at `av` or later, by a wrap that verifies,
    // and no member the review marked holds it. The server's `rotation_due` alone decides nothing: a version wrapped
    // to the old account key is one the lost device can open, also when it was wrapped to the new one since, and a server
    // can serve a wrap with any target.
    async fn rotation_still_due(
        &self,
        team: TeamId,
        av: Version,
        keys: &TeamKeys,
        marked: &[AccountId],
    ) -> Result<bool, SyncError> {
        let Some(version) = keys.version else {
            return Ok(false);
        };
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        Ok(match self.team_holders_since(txn.as_mut(), team, version, av).await? {
            Some((holders, wrapped_since)) => !wrapped_since || marked.iter().any(|account| holders.contains(account)),
            None => true,
        })
    }

    // Right after the account rotation applied. A step the server does not take yet stays in `key_pending` for the
    // next pass; the account part is done either way.
    pub(super) async fn team_steps_now(&self, av: Version) -> Result<(), SyncError> {
        match self.team_steps(PendingFlow::AccountRotation { av }).await {
            Err(SyncError::Transport(_)) => {
                self.hooks().pass_soon();
                Ok(())
            }
            other => other,
        }
    }

    // An account change set of this device that has not settled: a rotation's candidates waiting at an `av` above the
    // one the device follows, or its reset's activation. It settles before any new rotation or approval starts; team
    // steps alone hold nothing back.
    pub(crate) async fn rotation_pending(&self, txn: &mut dyn StateTxn) -> Result<bool, SyncError> {
        if self.activation_waiting(txn).await? {
            return Ok(true);
        }
        let followed = self.pin(txn, self.account()).await?.map(|pin| pin.av);
        for av in rotation_flows(txn).await? {
            if followed.is_some_and(|at| av <= at) {
                continue;
            }
            if self.rotation_candidates(txn, av).await?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // What a new rotation of this device owes its teams from the start: each team where the account holds the key
    // now, and what earlier rotations of this device that applied, or steps Sign Out kept, still owe.
    pub(crate) async fn carried_steps(&self, txn: &mut dyn StateTxn) -> Result<TeamSteps, SyncError> {
        let mut carried = TeamSteps {
            held: Some(self.held_teams(txn).await?),
            ..TeamSteps::default()
        };
        for flow in team_step_flows(txn).await? {
            let Some(Row::KeyPending(row)) = txn.get(&RowKey::KeyPending(flow)).await? else {
                continue;
            };
            let steps = TeamSteps::decode(&row.state)?;
            if let PendingFlow::AccountRotation { av } = flow {
                let applied = self.own_certificate(txn, av).await?;
                if applied.is_none_or(|certificate| steps.certificate != Some(certificate.sig)) {
                    continue;
                }
            }
            carried.carry(&steps.owed());
        }
        Ok(carried)
    }

    // Once a rotation of this device applied at `av`, the flows of earlier ones and the steps Sign Out kept end: it
    // carried what they still owed when it began, and a Sign Out since would have kept it too.
    pub(super) async fn end_superseded_flows(&self, txn: &mut dyn StateTxn, av: Version) -> Result<(), SyncError> {
        for flow in team_step_flows(txn).await? {
            let superseded = match flow {
                PendingFlow::AccountRotation { av: earlier } => earlier < av,
                _ => true,
            };
            if superseded {
                txn.delete(&RowKey::KeyPending(flow)).await?;
            }
        }
        Ok(())
    }

    async fn end_team_steps(&self, flow: PendingFlow) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        txn.delete(&RowKey::KeyPending(flow)).await?;
        txn.commit().await?;
        Ok(())
    }

    // The teams where this account holds the key just before its rotation: a stopped or held team counts, since the
    // server marks every team the account held a key in, and only this flow rotates it (0056, Teams).
    async fn held_teams(&self, txn: &mut dyn StateTxn) -> Result<Vec<TeamId>, SyncError> {
        let account = self.account();
        Ok(txn
            .scan(&RowRange::Table(Table::KeyVersions))
            .await?
            .into_iter()
            .filter_map(|row| match row {
                Row::KeyVersion(version) => match version.scope {
                    ScopeName::Team(team)
                        if version.purpose == KeyPurpose::Team
                            && version.state != KeyVersionState::Ended
                            && version.holders.iter().any(|holder| holder.account == account) =>
                    {
                        Some(team)
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect())
    }

    // Each flow's team steps as Sign Out keeps them, under the `av` it rotated to: what it has not written, with its
    // marks, and nothing else of the flow. A state this build cannot read may name more than that, so it goes.
    pub(crate) async fn owed_team_steps(&self, txn: &mut dyn StateTxn) -> Result<Vec<KeyPendingRow>, SyncError> {
        let mut kept = Vec::new();
        for flow in team_step_flows(txn).await? {
            let (Some(Row::KeyPending(row)), PendingFlow::AccountRotation { av } | PendingFlow::OwedTeamSteps { av }) =
                (txn.get(&RowKey::KeyPending(flow)).await?, flow)
            else {
                continue;
            };
            let Ok(steps) = TeamSteps::decode(&row.state) else {
                continue;
            };
            let owed = steps.owed();
            if owed.remove.is_empty() && owed.held.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            kept.push(KeyPendingRow {
                flow: PendingFlow::OwedTeamSteps { av },
                state: owed.encode(),
            });
        }
        Ok(kept)
    }

    // A replace's flow in `key_pending` as it starts: no team step done, its certificate named, and what this device
    // already owes its teams carried, the marks of an earlier removal included.
    pub(crate) async fn replace_flow_state(
        &self,
        txn: &mut dyn StateTxn,
        objects: &[KeyObject],
    ) -> Result<Vec<u8>, SyncError> {
        Ok(TeamSteps {
            certificate: certificate_signature(objects),
            ..self.carried_steps(txn).await?
        }
        .encode())
    }
}

// Where this device stands on a team's key when a step runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TeamRow {
    // No row: a device whose rows went has not pulled the team again.
    Missing,
    // No row, but the team's key objects are here: read before a recovery, and judged once the next object arrives.
    Unjudged,
    // Stopped or held; `holds` says whether this account holds the version it stopped at.
    Stopped { holds: bool },
    Ended,
    Ok { holds: bool },
}

// Where one team's step stands after this pass.
enum Step {
    Done,
    // Met `create_only` while this device held the version named, or cannot open that version: waits for a pull past it.
    Retry(Version),
    // A pull has not moved past the version named by an earlier `Retry`, or the team's row is not there to judge.
    Wait,
}

// The flows that still owe team steps: this device's account rotations and what Sign Out kept of them.
async fn team_step_flows(txn: &mut dyn StateTxn) -> Result<Vec<PendingFlow>, SyncError> {
    Ok(txn
        .scan(&RowRange::Table(Table::KeyPending))
        .await?
        .iter()
        .filter_map(|row| match row {
            Row::KeyPending(KeyPendingRow {
                flow: flow @ (PendingFlow::AccountRotation { .. } | PendingFlow::OwedTeamSteps { .. }),
                ..
            }) => Some(*flow),
            _ => None,
        })
        .collect())
}
