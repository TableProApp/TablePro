// The owner's calls around a team's encryption (0152, Turning it on): what stands in the way, the start with the marker,
// pause and resume, and the answers to Keep or Remove. The work itself runs in the passes.

use std::sync::PoisonError;

use serde_json::Value;
use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_keys::padding::padded_len;
use tablepro_records::record_id::LIBRARY_STATE_ID;
use tablepro_records::{Kind, limits};

use super::super::library_seal::{marker_fields, marker_key};
use super::super::push::{next_rv, sent_floor};
use super::super::sealed::{self, SentPlain};
use super::super::{ServiceSync, Session, begin};
use super::convert::Job;
use super::unsent::name_of;
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{KindName, ScopeName};
use crate::api::key_flows::{MemberKeyStatus, MemberKeys, RecordBody, RecordToSeal};
use crate::api::scopes::{LibraryState, Role, ScopeInfo, ScopesBody};
use crate::api::state::Row;
use crate::api::team_encryption::{
    TeamConversion, TeamConversionPhase, TeamEncryption, TeamEncryptionBlocker, TeamEncryptionReadiness,
    TeamItemDecision, TeamNamedItem, TeamPersonAtRisk, TeamRiskReason, TeamUndecidedReason,
};
use crate::api::team_library::{TeamItemRef, TeamLibraryError, UnsentState};
use crate::api::transport::{LibraryPerson, LibrarySeal, RejectedCode, TransportError};

fn count(items: usize) -> u32 {
    u32::try_from(items).unwrap_or(u32::MAX)
}

// The bytes a sealed record's `fields` take: the plaintext padded with its tag in base64, and the members around it.
fn sealed_len(fields: &Value) -> u64 {
    const FRAME: usize = 256;
    let padded = padded_len(limits::encoded_len(fields) + FRAME).unwrap_or(usize::MAX);
    u64::try_from(
        padded
            .saturating_add(16)
            .div_ceil(3)
            .saturating_mul(4)
            .saturating_add(FRAME),
    )
    .unwrap_or(u64::MAX)
}

fn blocker(code: String) -> TeamEncryptionBlocker {
    match code.as_str() {
        "not_holder" => TeamEncryptionBlocker::NotHolder,
        "rotation_due" => TeamEncryptionBlocker::RotationDue,
        "stopped" => TeamEncryptionBlocker::StoppedDevice,
        _ => TeamEncryptionBlocker::Unknown { code },
    }
}

fn at_risk(person: LibraryPerson) -> TeamPersonAtRisk {
    TeamPersonAtRisk {
        account: person.account,
        reasons: person
            .reasons
            .into_iter()
            .map(|code| match code.as_str() {
                "no_keys" => TeamRiskReason::NoKeys,
                "not_confirmed" => TeamRiskReason::NotConfirmed,
                "license_key" => TeamRiskReason::LicenseKey,
                "old_app" => TeamRiskReason::OldApp,
                _ => TeamRiskReason::Unknown { code },
            })
            .collect(),
        devices: person.devices,
    }
}

// Those this device knows to wait for a confirmation, whom the server's list leaves out.
fn add_unconfirmed(people: &mut Vec<TeamPersonAtRisk>, members: &[MemberKeys]) {
    let reason = TeamRiskReason::NotConfirmed;
    for member in members {
        let waits = match member.status {
            MemberKeyStatus::AwaitingConfirmation => true,
            MemberKeyStatus::UpdateNeeded | MemberKeyStatus::WordsDiffer => !member.holder,
            MemberKeyStatus::NoKeys | MemberKeyStatus::Holder | MemberKeyStatus::Alert => false,
        };
        if !waits {
            continue;
        }
        match people.iter_mut().find(|person| person.account == member.account) {
            Some(person) if person.reasons.contains(&reason) => {}
            Some(person) => person.reasons.push(reason.clone()),
            None => people.push(TeamPersonAtRisk {
                account: member.account,
                reasons: vec![reason.clone()],
                devices: Vec::new(),
            }),
        }
    }
}

// The paths answer 404 to the owner only while turning on is closed, or by a server without them.
fn refused(error: SyncError) -> SyncError {
    match error {
        SyncError::Transport(TransportError::NotFound) => TeamLibraryError::EncryptionUnavailable.into(),
        SyncError::Transport(TransportError::Server { code, .. }) if code == "library_not_ready" => {
            TeamLibraryError::NotReady.into()
        }
        error => error,
    }
}

impl ServiceSync {
    // The team as the last scopes body has it, for its owner.
    pub(super) fn owned_team(&self, session: &Session, scope: ScopeName) -> Result<(ScopesBody, ScopeInfo), SyncError> {
        let body = session.body.clone().ok_or(TeamLibraryError::UnknownTeam)?;
        let info = body
            .scopes
            .iter()
            .find(|info| info.scope == scope)
            .cloned()
            .ok_or(TeamLibraryError::UnknownTeam)?;
        if info.role != Some(Role::Owner) {
            return Err(TeamLibraryError::NotOwner.into());
        }
        Ok((body, info))
    }

    pub(super) async fn encryption_readiness(&self, team: TeamId) -> Result<TeamEncryptionReadiness, SyncError> {
        let scope = ScopeName::Team(team);
        self.signed_in()?;
        if let Err(error) = self.run_pass(PassReason::Person).await {
            tracing::debug!(code = error.code(), "the readiness is read after a pass that failed");
        }
        self.signed_in()?;
        let session = self.session.lock().await;
        let (body, _) = self.owned_team(&session, scope)?;
        let state = self
            .team_encryption(Some(&body), scope)
            .await?
            .unwrap_or(TeamEncryption::Unavailable);
        let said = self.library_said(team).await.map_err(refused)?;
        let mut blockers: Vec<TeamEncryptionBlocker> = said.blockers.into_iter().map(blocker).collect();
        if !matches!(state, TeamEncryption::Sealing | TeamEncryption::Sealed) {
            blockers.extend(self.own_blockers(&body, scope, state).await?);
        }
        let members = match self.keys.team_keys(team).await {
            Ok(keys) => keys.members,
            Err(error) => {
                tracing::debug!(code = error.code(), "the team's holders are not known");
                Vec::new()
            }
        };
        let holders = members.iter().filter(|member| member.holder).count();
        let mut people: Vec<TeamPersonAtRisk> = said.people.into_iter().map(at_risk).collect();
        add_unconfirmed(&mut people, &members);
        Ok(TeamEncryptionReadiness {
            state,
            unsealed: u32::try_from(said.unsealed).unwrap_or(u32::MAX),
            blockers,
            people,
            sole_holder: holders == 1,
        })
    }

    // What only this device knows. Edits that wait for the encryption itself are no reason to wait: a team whose
    // encryption was taken back holds them until it is on again, and so does one the server takes only encrypted.
    async fn own_blockers(
        &self,
        body: &ScopesBody,
        scope: ScopeName,
        state: TeamEncryption,
    ) -> Result<Vec<TeamEncryptionBlocker>, SyncError> {
        let mut out = Vec::new();
        let unsent = self.team_diff(scope).await?;
        let conflicts = unsent
            .iter()
            .filter(|unsent| unsent.state == UnsentState::Conflict)
            .count();
        let local = self.team_local(scope).await?;
        let waiting = unsent.len() - conflicts + local.imports.len() + local.left_passwords.len();
        let waits_for_this = state == TeamEncryption::Undone
            || self.problem(scope).as_deref() == Some(TeamLibraryError::EncryptionOff.code());
        if waiting > 0 && !waits_for_this {
            out.push(TeamEncryptionBlocker::UnsentEdits { count: count(waiting) });
        }
        if conflicts > 0 {
            out.push(TeamEncryptionBlocker::OpenConflicts {
                count: count(conflicts),
            });
        }
        let mut large = Vec::new();
        for (kind, base) in self.team_bases(scope).await? {
            let Some(fields) = base.fields.as_ref().filter(|_| base.deleted.is_none()) else {
                continue;
            };
            if sealed_len(fields) > body.limits.record_bytes {
                large.push(TeamNamedItem {
                    name: name_of(Some(fields)),
                    item: TeamItemRef {
                        kind,
                        id: base.key.record_id,
                    },
                });
            }
        }
        if !large.is_empty() {
            out.push(TeamEncryptionBlocker::TooLarge { items: large });
        }
        Ok(out)
    }

    pub(super) async fn turn_on(
        &self,
        team: TeamId,
        acknowledged: Vec<AccountId>,
    ) -> Result<TeamConversion, SyncError> {
        let scope = ScopeName::Team(team);
        self.signed_in()?;
        let mut session = self.session.lock().await;
        let (body, _) = self.owned_team(&session, scope)?;
        let state = self.team_encryption(Some(&body), scope).await?;
        match state {
            Some(TeamEncryption::Sealing) => {
                drop(session);
                return self.resume_conversion(team).await;
            }
            Some(TeamEncryption::Sealed) => {
                self.finish_conversion(team, &body.limits).await?;
                return Ok(self.job(team, |job| job.view()));
            }
            Some(TeamEncryption::Off { .. } | TeamEncryption::Undone) => {}
            Some(TeamEncryption::Unavailable | TeamEncryption::ServerTooOld) | None => {
                return Err(TeamLibraryError::EncryptionUnavailable.into());
            }
        }
        let state = state.unwrap_or(TeamEncryption::Unavailable);
        if !self.team_pulled(scope).await? {
            return Err(SyncError::TeamNotRead { what: "library" });
        }
        if !self.own_blockers(&body, scope, state).await?.is_empty() {
            return Err(TeamLibraryError::NotReady.into());
        }
        drop(self.policy_read().await?);
        let said = self.start(team, acknowledged).await?;
        if let Some(library) = session
            .body
            .iter_mut()
            .flat_map(|body| &mut body.scopes)
            .find(|info| info.scope == scope)
            .and_then(|info| info.library.as_mut())
        {
            library.state = said.state;
        }
        session.etag = None;
        if let Some(body) = session.body.clone() {
            *self.scopes_seen.lock().unwrap_or_else(PoisonError::into_inner) = body.scopes;
        }
        self.job(team, |job| {
            *job = Job::paused();
            job.resume();
        });
        // The start landed, so a check cut off here is the next pass's.
        if said.state == LibraryState::Sealed
            && let Err(error) = self.finish_conversion(team, &body.limits).await
        {
            tracing::debug!(code = error.code(), "the team's rows are checked in the next pass");
        }
        drop(session);
        let view = self.job(team, |job| job.view());
        self.journal.pass_soon(PassReason::Person);
        Ok(view)
    }

    // The marker at its floor's next revision, so a device pinned before a restore takes it. This device pins itself only
    // once the server took the start: a lost answer leaves it as it was, and the marker it then pulls pins it.
    async fn start(&self, team: TeamId, acknowledged: Vec<AccountId>) -> Result<LibrarySeal, SyncError> {
        let key = marker_key(team);
        let kv = match self.keys.team_writing_version(team).await {
            Ok(kv) => kv,
            Err(error) => return Err(self.key_refusal(team, error).await?),
        };
        let floor = sealed::floor(begin(&self.state).await?.as_mut(), &key).await?;
        let rv = next_rv(floor.as_ref().and_then(|floor| floor.copy.as_ref()), kv)
            .ok_or(SyncError::TeamNotRead { what: "key version" })?;
        let body = RecordBody::Fields(marker_fields());
        let marker = self
            .keys
            .seal_team_records(
                team,
                kv,
                vec![RecordToSeal {
                    kind: KindName::of(Kind::LibraryState),
                    wire_id: LIBRARY_STATE_ID.to_owned(),
                    local_id: LIBRARY_STATE_ID.to_owned(),
                    rv,
                    body: body.clone(),
                }],
            )
            .await?
            .pop()
            .ok_or(SyncError::Malformed { what: "sealed records" })?;
        let proof = self
            .keys
            .dpop_key()
            .await?
            .ok_or(SyncError::Transport(TransportError::DeviceNotApproved))?;
        self.team_commit_check()?;
        let said = self
            .transport
            .seal_library(team, marker.fields, acknowledged, proof)
            .await
            .map_err(|error| refused(error.into()))?;
        if said.state == LibraryState::Off {
            return Err(SyncError::Malformed {
                what: "a start that left the team as it was",
            });
        }
        let sent = SentPlain {
            kv,
            rv,
            wire_id: LIBRARY_STATE_ID.to_owned(),
            body,
            digest: marker.digest,
        };
        let mut txn = begin(&self.state).await?;
        let held = sealed::floor(txn.as_mut(), &key).await?;
        txn.put(Row::SealedFloor(sent_floor(&key, held, &sent))).await?;
        txn.commit().await?;
        Ok(said)
    }

    // Why this account may not write the marker, in the words the team's edits wait under; anything else as it came.
    async fn key_refusal(&self, team: TeamId, error: SyncError) -> Result<SyncError, SyncError> {
        Ok(match error {
            SyncError::Rejected {
                code: RejectedCode::RotationDue,
            } => TeamLibraryError::RotationDue.into(),
            SyncError::NotAllowed { .. } => self.no_key_error(team).await?.into(),
            error => error,
        })
    }

    pub(super) async fn resume_conversion(&self, team: TeamId) -> Result<TeamConversion, SyncError> {
        self.signed_in()?;
        drop(self.policy_read().await?);
        self.converting(team)?;
        let view = self.job(team, |job| {
            job.resume();
            job.view()
        });
        self.journal.pass_soon(PassReason::Person);
        Ok(view)
    }

    pub(super) fn pause_conversion(&self, team: TeamId) -> Result<(), SyncError> {
        self.signed_in()?;
        self.jobs(team, |jobs| {
            if let Some(job) = jobs.get_mut(&team).filter(|job| job.phase != TeamConversionPhase::Done) {
                job.phase = TeamConversionPhase::Paused;
            }
        });
        Ok(())
    }

    // Read with no session lock, so the sheet opens while a pass runs.
    pub(super) fn conversion(&self, team: TeamId) -> Result<Option<TeamConversion>, SyncError> {
        self.signed_in()?;
        let held = self.jobs(team, |jobs| jobs.get(&team).map(Job::view));
        if held.is_some() {
            return Ok(held);
        }
        Ok(self.converting(team).is_ok().then(|| TeamConversion::paused(0)))
    }

    fn converting(&self, team: TeamId) -> Result<(), SyncError> {
        let seen = self.scopes_seen();
        let info = seen
            .iter()
            .find(|info| info.scope == ScopeName::Team(team))
            .ok_or(TeamLibraryError::UnknownTeam)?;
        if info.role != Some(Role::Owner) {
            return Err(TeamLibraryError::NotOwner.into());
        }
        if info.library.as_ref().map(|library| library.state) != Some(LibraryState::Sealing) {
            return Err(TeamLibraryError::EncryptionUnavailable.into());
        }
        Ok(())
    }

    pub(super) fn decide(&self, team: TeamId, decisions: Vec<TeamItemDecision>) -> Result<TeamConversion, SyncError> {
        self.signed_in()?;
        self.converting(team)?;
        let (view, taken) = self.job(team, |job| {
            let mut taken = false;
            for decision in decisions {
                let Some(at) = job.undecided.iter().position(|item| {
                    item.kind == decision.kind && item.id == decision.id && item.digest == decision.digest
                }) else {
                    continue;
                };
                let only_remove = matches!(
                    job.undecided[at].reason,
                    TeamUndecidedReason::Refused { .. } | TeamUndecidedReason::SameId
                );
                if decision.keep && only_remove {
                    continue;
                }
                job.undecided.remove(at);
                job.answers.insert(decision.digest, decision.keep);
                taken = true;
            }
            if taken {
                job.look_again();
                if job.phase == TeamConversionPhase::WaitingForDecisions {
                    job.phase = TeamConversionPhase::Converting;
                }
            }
            (job.view(), taken)
        });
        if taken {
            self.journal.pass_soon(PassReason::Person);
        }
        Ok(view)
    }
}

#[cfg(test)]
#[expect(clippy::disallowed_types, reason = "fields here are built with `json!`")]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn someone_this_device_did_not_confirm_is_at_risk_whatever_the_server_lists() {
        let account = |n| AccountId(uuid::Uuid::from_u128(n));
        let member = |n, status| MemberKeys {
            account: account(n),
            role: Role::Editor,
            status,
            holder: status == MemberKeyStatus::Holder,
        };
        let person = |n, reasons: &[TeamRiskReason]| TeamPersonAtRisk {
            account: account(n),
            reasons: reasons.to_vec(),
            devices: Vec::new(),
        };
        let mut people = vec![
            person(1, &[TeamRiskReason::OldApp]),
            person(2, &[TeamRiskReason::NotConfirmed]),
        ];
        let waits = MemberKeyStatus::AwaitingConfirmation;

        add_unconfirmed(
            &mut people,
            &[
                member(1, waits),
                member(2, waits),
                member(3, waits),
                member(4, MemberKeyStatus::Holder),
            ],
        );

        assert_eq!(
            people,
            [
                person(1, &[TeamRiskReason::OldApp, TeamRiskReason::NotConfirmed]),
                person(2, &[TeamRiskReason::NotConfirmed]),
                person(3, &[TeamRiskReason::NotConfirmed]),
            ]
        );
    }

    #[test]
    fn the_sealed_size_is_never_below_what_a_seal_makes() {
        for len in [0, 1, 4_000, 700_000] {
            let fields = json!({"name": "n", "query": "x".repeat(len)});
            let plain = format!(r#"{{"id":"{}","rv":4294967295,"fields":{fields}}}"#, "a".repeat(36));
            let ct = (padded_len(plain.len()).unwrap() + 16).div_ceil(3) * 4;
            assert!(sealed_len(&fields) >= u64::try_from(ct + 60).unwrap());
        }
    }
}
