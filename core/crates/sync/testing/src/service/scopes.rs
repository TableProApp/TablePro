// `GET /v2/sync/scopes`, the calls beyond pull and push, and the transport traits over them.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId, Version};
use tablepro_keys::record_id::{KeyKind, KeyRecordId};
use tablepro_records::Kind;
use tablepro_sync::api::events::{EVENTS, EventStream, NoStream};
use tablepro_sync::api::history::{self, KeptCopy};
use tablepro_sync::api::ids::{DeviceRowId, IdempotencyKey, ScopeName};
use tablepro_sync::api::key_flows::VaultMaker;
use tablepro_sync::api::scopes::{
    LibraryInfo, LibraryState, LineageEpoch, Role, ScopeInfo, ScopePolicies, ScopesAnswer, ScopesBody, ServerLimits,
    SignInMethod, StopReport, TeamMember,
};
use tablepro_sync::api::transport::{
    ClearedKeyDevice, DpopKey, LibraryReadiness, LibrarySeal, Proof, PullRequest, PulledPage, PushAnswer, PushBatch,
    RowKeyDevice, ServiceTransport, StepUpChallenge, Transport, TransportError,
};
use tablepro_sync::api::vaults::{TeamVaults, Vault, VaultPerson, VaultRefusal};
use tablepro_sync::live::{Follow, LiveTransport};

use super::{
    Approval, FakeClient, ScopeData, ScopeOwner, State, StoredRecord, Team, begin_sealing, keep, planted, sealed,
};

pub const STEP_UP_ACR: &str = "urn:tablepro:acr:passkey";

impl FakeClient {
    fn body(&self, state: &State, proof: &Proof) -> ScopesBody {
        let approved = match self.approval(state, proof) {
            Approval::NoProof => None,
            approval => Some(approval == Approval::Approved),
        };
        let keyless = state.keyless_plans.contains(&self.account);
        // A license key's sign-in gets its teams only (tablepro-cloud's api.md, Sync, scopes).
        let license_key = state.license_key_rows.contains(&self.device_row);
        let mut scopes: Vec<ScopeInfo> = [ScopeName::Personal, ScopeName::History]
            .into_iter()
            .filter(|_| !license_key)
            .filter(|scope| {
                !keyless
                    || state
                        .scopes
                        .get(&ScopeOwner::of(*scope, self.account))
                        .is_some_and(|data| !data.records.is_empty())
            })
            .map(|scope| self.scope_info(state, scope, approved))
            .collect();
        let teams = state
            .teams
            .iter()
            .filter(|(_, team)| team.members.contains_key(&self.account) && self.serves(team))
            .map(|(team, _)| *team);
        scopes.extend(teams.map(|team| self.scope_info(state, ScopeName::Team(team), None)));
        ScopesBody {
            epoch: state.epoch(),
            scopes,
            limits: ServerLimits::ADR_0051,
            server_version: "fake".to_owned(),
            capabilities: [
                (state.sealed_records, "sealed_records"),
                (state.sealed_library, "sealed_library"),
                (state.record_versions, history::CAPABILITY),
                (state.clear_vault_versions, history::CLEAR_VAULT),
                (self.server.lists_events(), EVENTS),
            ]
            .into_iter()
            .filter(|(listed, _)| *listed)
            .map(|(_, capability)| capability.to_owned())
            .collect(),
            idempotency_retention_secs: 86_400,
            poll_interval_secs: self.server.poll_secs(),
        }
    }

    fn scope_info(&self, state: &State, scope: ScopeName, approved: Option<bool>) -> ScopeInfo {
        let owner = ScopeOwner::of(scope, self.account);
        let policies = state.policies;
        let (role, rotation_due, members, stopped, policies) = match scope {
            ScopeName::Team(team) => {
                let data = state.teams.get(&team);
                let role = self.role(state, scope);
                let members = data.map_or_else(Vec::new, |data| {
                    data.members
                        .iter()
                        .map(|(account, role)| TeamMember {
                            account: *account,
                            role: *role,
                        })
                        .collect()
                });
                let stopped = if role.is_some_and(|role| role.manages_keys()) {
                    team_reports(state, team)
                } else {
                    Vec::new()
                };
                let password = policies.password_sync && data.is_some_and(|data| data.password_sync);
                let policies = ScopePolicies {
                    password_sync: Some(password),
                    ..ScopePolicies::default()
                };
                (
                    role,
                    data.is_some_and(|data| data.rotation_due),
                    members,
                    stopped,
                    policies,
                )
            }
            ScopeName::Personal => {
                let policies = ScopePolicies {
                    personal_sync: Some(policies.personal_sync),
                    password_sync: Some(policies.password_sync),
                    history_sync: None,
                };
                (None, false, Vec::new(), Vec::new(), policies)
            }
            ScopeName::History => {
                let policies = ScopePolicies {
                    personal_sync: Some(policies.personal_sync),
                    password_sync: None,
                    history_sync: Some(policies.history_sync),
                };
                (None, false, Vec::new(), Vec::new(), policies)
            }
        };
        ScopeInfo {
            scope,
            role,
            horizon: state.scopes.get(&owner).map_or(0, super::ScopeData::horizon),
            epochs: state
                .lineage
                .iter()
                .map(|epoch| LineageEpoch {
                    id: epoch.id,
                    kept_revision: epoch.cuts.get(&owner).copied().unwrap_or(0),
                })
                .collect(),
            writable: !state.lapsed,
            policies,
            quota: None,
            rotation_due,
            members,
            stopped,
            live_editing: match scope {
                ScopeName::Team(team) => state.teams.get(&team).is_some_and(|data| data.live_editing),
                _ => false,
            },
            library: match scope {
                ScopeName::Team(team) if state.sealed_library => {
                    state.teams.get(&team).and_then(|data| Some((data.library?, data)))
                }
                _ => None,
            }
            .map(|(library, data)| LibraryInfo {
                state: library,
                required_after: data.sealed_required.then(|| "2026-01-01T00:00:00Z".to_owned()),
            }),
            team: team_data(state, scope).and_then(|data| data.owned_by),
            name: team_data(state, scope).and_then(|data| data.name.clone()),
            approved: if matches!(scope, ScopeName::Team(_)) {
                None
            } else {
                approved
            },
        }
    }

    fn vault_gate(&self, state: &mut State, vault: TeamId, proof: &DpopKey) -> Result<(), TransportError> {
        self.stop_gate(state, vault, proof)?;
        if !self.role(state, ScopeName::Team(vault)).is_some_and(Role::manages_keys) {
            return Err(TransportError::Vault(VaultRefusal::Role));
        }
        Ok(())
    }

    fn vault_view(&self, state: &State, id: TeamId) -> Vault {
        let has_key = super::push::current_version(state, ScopeOwner::Team(id), "team").is_some();
        let data = state.teams.get(&id);
        let people = data.map_or_else(Vec::new, |data| {
            data.members
                .iter()
                .map(|(account, role)| VaultPerson {
                    account: *account,
                    role: *role,
                    has_seat: true,
                    has_keys: certified(state, *account),
                })
                .collect()
        });
        Vault {
            id,
            name: data
                .and_then(|data| data.name.clone())
                .unwrap_or_else(|| "Team Library".to_owned()),
            role: self.role(state, ScopeName::Team(id)),
            people,
            maker: data
                .and_then(|data| data.creator)
                .map_or(VaultMaker::Gone, VaultMaker::Account),
            has_key,
            unused: !has_key && data.is_some_and(|data| data.owned_by.is_some()),
        }
    }

    fn stop_gate(&self, state: &mut State, team: TeamId, proof: &DpopKey) -> Result<(), TransportError> {
        self.admit(state, Some(ScopeName::Team(team)))?;
        if self.approval(state, &Proof::Dpop(proof.clone())) != Approval::Approved {
            return Err(TransportError::DeviceNotApproved);
        }
        Ok(())
    }
}

const MAX_VAULTS: u32 = 20;

fn certified(state: &State, account: AccountId) -> bool {
    state.scopes.get(&ScopeOwner::Personal(account)).is_some_and(|scope| {
        scope
            .records
            .values()
            .any(|record| record.kind.as_str() == "key.account")
    })
}

// The server's own copy of each certificate of someone put in a vault, as their `key.member` (0163).
fn copy_certificates(state: &mut State, vault: TeamId, account: AccountId) {
    let held: Vec<(String, serde_json::Value)> = state
        .scopes
        .get(&ScopeOwner::Personal(account))
        .into_iter()
        .flat_map(|scope| scope.records.values())
        .filter(|record| record.kind.as_str() == "key.account")
        .filter_map(|record| {
            let Ok(KeyRecordId::Account { av, .. }) = KeyRecordId::parse(KeyKind::Account, &record.record_id) else {
                return None;
            };
            Some((KeyRecordId::Member { account, av }.to_wire(), record.fields.clone()?))
        })
        .collect();
    for (record_id, fields) in held {
        let owner = ScopeOwner::Team(vault);
        let there = (Kind::KeyMember.as_str().to_owned(), record_id.clone());
        if state
            .scopes
            .get(&owner)
            .is_some_and(|scope| scope.records.contains_key(&there))
        {
            continue;
        }
        let record = planted(state, Kind::KeyMember, &record_id, fields);
        keep(state, owner, record);
    }
}

fn seal_said(state: &State, team: TeamId) -> LibrarySeal {
    let data = state.teams.get(&team);
    let library = data.and_then(|data| data.library).unwrap_or(LibraryState::Off);
    let from = data.and_then(|data| data.sealed_from);
    LibrarySeal {
        state: library,
        sealed_from: from.filter(|_| library == LibraryState::Sealing).map(|from| {
            if data.is_some_and(|data| data.raises_sealed_from) {
                state
                    .scopes
                    .get(&ScopeOwner::Team(team))
                    .map_or(from, ScopeData::horizon)
            } else {
                from
            }
        }),
    }
}

fn not_ready() -> TransportError {
    TransportError::Server {
        status: 409,
        code: "library_not_ready".to_owned(),
        retry_after_ms: None,
    }
}

impl FakeClient {
    // Only the team's owner is answered, from an approved device, and not while turning it on is closed.
    fn library_gate(&self, state: &mut State, team: TeamId, proof: &DpopKey) -> Result<(), TransportError> {
        self.stop_gate(state, team, proof)?;
        let open = state.sealed_library && state.teams.get(&team).is_some_and(|data| data.library.is_some());
        if !open || self.role(state, ScopeName::Team(team)) != Some(Role::Owner) {
            return Err(TransportError::NotFound);
        }
        if state.license_key_rows.contains(&self.device_row) {
            return Err(TransportError::InteractiveSignInRequired);
        }
        Ok(())
    }

    fn library_readiness(&self, state: &State, team: TeamId) -> LibraryReadiness {
        let owner = ScopeOwner::Team(team);
        let data = state.teams.get(&team);
        let holds = super::push::current_version(state, owner, "team")
            .is_some_and(|version| super::push::holds_team_key(state, team, self.account, version));
        let blockers = [
            (!holds, "not_holder"),
            (data.is_some_and(|data| data.rotation_due), "rotation_due"),
            (!team_reports(state, team).is_empty(), "stopped"),
        ];
        let said = seal_said(state, team);
        let from = said.sealed_from;
        let unsealed = state.scopes.get(&owner).map_or(0, |scope| {
            scope
                .records
                .values()
                .filter(|record| {
                    said.state != LibraryState::Sealed
                        && record.deleted.is_none()
                        && record.kind.as_str() != "library_state"
                        && sealed::is_team_data(owner, &record.kind)
                        && from.is_none_or(|from| record.revision <= from)
                })
                .count()
        });
        LibraryReadiness {
            seal: said,
            unsealed: u64::try_from(unsealed).unwrap_or(u64::MAX),
            blockers: blockers
                .into_iter()
                .filter(|(stands, _)| *stands)
                .map(|(_, code)| code.to_owned())
                .collect(),
            people: data.map(|data| data.at_risk.clone()).unwrap_or_default(),
        }
    }
}

// Tombstones each pending `key.reset` of the account whose proposed device's DSK is `key`.
fn end_resets_proposed_under(state: &mut State, account: tablepro_keys::encoding::AccountId, key: &[u8; 32]) {
    let owner = ScopeOwner::Personal(account);
    let ids: Vec<(String, String)> = state.scopes.get(&owner).map_or_else(Vec::new, |data| {
        data.records
            .iter()
            .filter(|(_, record)| record.kind.as_str() == "key.reset" && record.deleted.is_none())
            .filter(|(_, record)| {
                record
                    .fields
                    .as_ref()
                    .and_then(|fields| fields.get("device"))
                    .and_then(|device| super::push::key_field(device, "dsk"))
                    == Some(*key)
            })
            .map(|(id, _)| id.clone())
            .collect()
    });
    for id in ids {
        let revision = state.take_revision();
        let epoch = state.epoch();
        let now = state.clock_us;
        if let Some(record) = state.scopes.get_mut(&owner).and_then(|data| data.records.get_mut(&id)) {
            record.version += 1;
            record.revision = revision;
            record.written_epoch = epoch;
            record.write_tag = *uuid::Uuid::new_v4().as_bytes();
            record.deleted = Some(tablepro_sync::api::transport::DeletedReason::User);
            record.fields = None;
            record.updated_at_us = now;
        }
    }
}

fn team_data(state: &State, scope: ScopeName) -> Option<&super::Team> {
    match scope {
        ScopeName::Team(team) => state.teams.get(&team),
        _ => None,
    }
}

fn team_reports(state: &State, team: TeamId) -> Vec<StopReport> {
    state
        .stopped
        .iter()
        .filter(|((reported, _), _)| *reported == team)
        .map(|(_, report)| report.clone())
        .collect()
}

#[async_trait]
impl Transport for FakeClient {
    async fn pull(&self, request: PullRequest) -> Result<PulledPage, TransportError> {
        self.pull_page(&request)
    }

    async fn push(&self, batch: PushBatch) -> Result<PushAnswer, TransportError> {
        let was = self.server.horizon(ScopeOwner::of(batch.scope, self.account));
        let answer = self.push_batch(&batch);
        self.tell_if_moved(batch.scope, was);
        answer
    }
}

#[async_trait]
impl ServiceTransport for FakeClient {
    fn live(self: Arc<Self>) -> Option<Arc<dyn LiveTransport>> {
        Some(self)
    }

    async fn scopes(&self, if_none_match: Option<String>, proof: Proof) -> Result<ScopesAnswer, TransportError> {
        let mut state = self.server.lock();
        self.admit(&mut state, None)?;
        let body = self.body(&state, &proof);
        let digest = Sha256::digest(format!("{body:?}").as_bytes());
        let etag = format!("\"{}\"", URL_SAFE_NO_PAD.encode(digest));
        if if_none_match.as_deref() == Some(etag.as_str()) {
            return Ok(ScopesAnswer::NotModified);
        }
        Ok(ScopesAnswer::Body {
            body: Box::new(body),
            etag,
            served_to: state
                .license_key_rows
                .contains(&self.device_row)
                .then_some(SignInMethod::LicenseKey),
        })
    }

    async fn events(
        &self,
        first_comment_within: Duration,
        follow: Option<Follow>,
    ) -> Result<Box<dyn EventStream>, NoStream> {
        // This server has no live editing.
        let _ = follow;
        self.open_events(first_comment_within).await
    }

    async fn revoke_key_device(&self, proof: DpopKey) -> Result<(), TransportError> {
        let mut state = self.server.lock();
        self.admit(&mut state, None)?;
        // Taken from any signed-in device; it clears the row's key device only under that key device's own DSK, and
        // ends a pending reset only under the DSK its `key.reset` names (0051, Sign Out).
        let key = super::push::proof_key(&Proof::Dpop(proof.clone()));
        if self.approval(&state, &Proof::Dpop(proof)) == Approval::Approved {
            state.release(&self.device_row);
        }
        if let Some(key) = key {
            end_resets_proposed_under(&mut state, self.account, &key);
        }
        Ok(())
    }

    async fn report_stopped(&self, team: TeamId, version: Version, proof: DpopKey) -> Result<(), TransportError> {
        let mut state = self.server.lock();
        self.stop_gate(&mut state, team, &proof)?;
        let report = StopReport {
            account: self.account,
            device: self.device_row.clone(),
            version,
        };
        state.stopped.insert((team, self.device_row.clone()), report);
        drop(state);
        // The server's trigger fires for a report that says the same again.
        self.server.tell(ScopeOwner::Team(team));
        Ok(())
    }

    async fn withdraw_stopped(&self, team: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        let mut state = self.server.lock();
        self.stop_gate(&mut state, team, &proof)?;
        let held = state.stopped.remove(&(team, self.device_row.clone())).is_some();
        drop(state);
        if held {
            self.server.tell(ScopeOwner::Team(team));
        }
        Ok(())
    }

    // The row's key device is read under the server's lock: one other than `expected` answers `key_device_changed`
    // and changes nothing; otherwise the answer names the key device the removal cleared.
    async fn remove_device_row(
        &self,
        device: DeviceRowId,
        expected: Option<KeyDeviceId>,
        proof: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError> {
        let mut state = self.server.lock();
        self.admit(&mut state, None)?;
        if self.approval(&state, &Proof::Dpop(proof)) != Approval::Approved {
            return Err(TransportError::DeviceNotApproved);
        }
        // Only a row of the caller's own account, and only on a sign-in with a fresh step-up.
        if state.rows.get(&device) != Some(&self.account) {
            return Err(TransportError::NotFound);
        }
        if !state.stepped_up.contains(&self.device_row) {
            return Err(TransportError::StepUpRequired(StepUpChallenge {
                acr_values: vec![STEP_UP_ACR.to_owned()],
                max_age_secs: 300,
            }));
        }
        let held = row_key_device(&state, self.account, &device);
        if held != expected {
            return Err(TransportError::KeyDeviceChanged);
        }
        state.release(&device);
        state.removed_rows.insert(device.clone());
        state.stopped.retain(|(_, row), _| *row != device);
        Ok(ClearedKeyDevice::Said(held))
    }

    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError> {
        let mut state = self.server.lock();
        self.admit(&mut state, None)?;
        let mut rows: Vec<RowKeyDevice> = state
            .rows
            .iter()
            .filter(|(row, account)| **account == self.account && !state.removed_rows.contains(*row))
            .filter_map(|(row, _)| {
                Some(RowKeyDevice {
                    device: row.clone(),
                    key_device: row_key_device(&state, self.account, row)?,
                })
            })
            .collect();
        rows.sort_by(|a, b| a.device.0.cmp(&b.device.0));
        Ok(rows)
    }

    async fn vault_makers(&self, team: TeamId) -> Result<Vec<(TeamId, VaultMaker)>, TransportError> {
        let mut state = self.server.lock();
        self.admit(&mut state, None)?;
        Ok(state
            .teams
            .iter()
            .filter(|(_, vault)| vault.owned_by == Some(team))
            .map(|(id, vault)| (*id, vault.creator.map_or(VaultMaker::Gone, VaultMaker::Account)))
            .collect())
    }

    async fn vaults(&self, team: TeamId) -> Result<TeamVaults, TransportError> {
        let mut state = self.server.lock();
        self.admit(&mut state, None)?;
        let manages = self.role(&state, ScopeName::Team(team)).is_some_and(Role::manages_keys);
        let vaults: Vec<Vault> = state
            .teams
            .iter()
            .filter(|(id, vault)| **id == team || vault.owned_by == Some(team))
            .filter(|(_, vault)| manages || vault.members.contains_key(&self.account))
            .map(|(id, _)| self.vault_view(&state, *id))
            .collect();
        Ok(TeamVaults {
            vaults,
            limit: Some(MAX_VAULTS),
            creation_open: Some(true),
        })
    }

    async fn create_vault(
        &self,
        team: TeamId,
        name: String,
        key: IdempotencyKey,
        proof: DpopKey,
    ) -> Result<Vault, TransportError> {
        let mut state = self.server.lock();
        self.stop_gate(&mut state, team, &proof)?;
        let made = state.teams.iter().find_map(|(id, vault)| {
            let (with, named) = vault.made_with.as_ref()?;
            (*with == key.0).then(|| (*id, named.clone()))
        });
        if let Some((id, named)) = made {
            return if named == name {
                Ok(self.vault_view(&state, id))
            } else {
                Err(TransportError::IdempotencyMismatch)
            };
        }
        let owner = state.teams.get(&team).and_then(|team| {
            team.members
                .iter()
                .find(|(_, role)| **role == Role::Owner)
                .map(|(account, _)| *account)
        });
        let of_team = state
            .teams
            .values()
            .filter(|vault| vault.owned_by == Some(team))
            .count();
        if of_team + 1 >= MAX_VAULTS as usize {
            return Err(TransportError::Vault(VaultRefusal::TooMany));
        }
        let vault = TeamId(uuid::Uuid::new_v4());
        let mut members = BTreeMap::from([(self.account, Role::Admin)]);
        members.extend(owner.map(|owner| (owner, Role::Owner)));
        let row = Team {
            members: members.clone(),
            library: Some(LibraryState::Sealed),
            owned_by: Some(team),
            name: Some(name.clone()),
            creator: Some(self.account),
            made_with: Some((key.0, name)),
            password_sync: true,
            ..Team::default()
        };
        state.teams.insert(vault, row);
        for account in members.keys() {
            copy_certificates(&mut state, vault, *account);
        }
        Ok(self.vault_view(&state, vault))
    }

    async fn rename_vault(&self, vault: TeamId, name: String, proof: DpopKey) -> Result<Vault, TransportError> {
        let mut state = self.server.lock();
        self.vault_gate(&mut state, vault, &proof)?;
        if let Some(data) = state.teams.get_mut(&vault) {
            data.name = Some(name);
        }
        Ok(self.vault_view(&state, vault))
    }

    async fn put_vault_person(
        &self,
        vault: TeamId,
        account: AccountId,
        role: Role,
        proof: DpopKey,
    ) -> Result<Vault, TransportError> {
        let mut state = self.server.lock();
        self.vault_gate(&mut state, vault, &proof)?;
        let data = state.teams.get(&vault).ok_or(TransportError::NotFound)?;
        if data.members.get(&account) == Some(&Role::Owner) || role == Role::Owner {
            return Err(TransportError::Vault(VaultRefusal::OwnerFixed));
        }
        let team = data.owned_by.unwrap_or(vault);
        if !state
            .teams
            .get(&team)
            .is_some_and(|team| team.members.contains_key(&account))
        {
            return Err(TransportError::Vault(VaultRefusal::PersonNeedsSeat));
        }
        if let Some(data) = state.teams.get_mut(&vault) {
            data.members.insert(account, role);
        }
        copy_certificates(&mut state, vault, account);
        Ok(self.vault_view(&state, vault))
    }

    async fn remove_vault_person(&self, vault: TeamId, account: AccountId, proof: Proof) -> Result<(), TransportError> {
        let mut state = self.server.lock();
        self.admit(&mut state, Some(ScopeName::Team(vault)))?;
        let keyless = !certified(&state, self.account);
        match &proof {
            Proof::Dpop(key) if account != self.account => self.vault_gate(&mut state, vault, key)?,
            Proof::Dpop(_) if self.approval(&state, &proof) == Approval::Approved => {}
            _ if account == self.account && keyless => {}
            _ => return Err(TransportError::DeviceNotApproved),
        }
        let Some(data) = state.teams.get_mut(&vault) else {
            return Err(TransportError::NotFound);
        };
        if data.members.get(&account) == Some(&Role::Owner) {
            return Err(TransportError::Vault(VaultRefusal::OwnerFixed));
        }
        if data.members.remove(&account).is_some() {
            data.rotation_due = true;
        }
        Ok(())
    }

    async fn delete_vault(&self, vault: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        let mut state = self.server.lock();
        self.stop_gate(&mut state, vault, &proof)?;
        let view = self.vault_view(&state, vault);
        if state.teams.get(&vault).is_none_or(|data| data.owned_by.is_none()) {
            return Err(TransportError::Vault(VaultRefusal::First));
        }
        let made_it = view.maker == VaultMaker::Account(self.account) && view.role == Some(Role::Admin);
        if view.role != Some(Role::Owner) && !(made_it && view.unused) {
            return Err(TransportError::Vault(VaultRefusal::Role));
        }
        if !view.unused && !state.stepped_up.contains(&self.device_row) {
            return Err(TransportError::StepUpRequired(StepUpChallenge {
                acr_values: vec![STEP_UP_ACR.to_owned()],
                max_age_secs: 300,
            }));
        }
        state.teams.remove(&vault);
        state.scopes.remove(&ScopeOwner::Team(vault));
        Ok(())
    }

    async fn record_versions(&self, vault: TeamId, kind: Kind, id: String) -> Result<Vec<KeptCopy>, TransportError> {
        self.versions_of(vault, kind, &id)
    }

    async fn clear_record_versions(
        &self,
        vault: TeamId,
        kind: Kind,
        id: String,
        proof: DpopKey,
    ) -> Result<(), TransportError> {
        self.clear_versions(vault, Some((kind, &id)), proof)
    }

    async fn clear_vault_versions(&self, vault: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        self.clear_versions(vault, None, proof)
    }

    async fn library(&self, team: TeamId, proof: DpopKey) -> Result<LibraryReadiness, TransportError> {
        let mut state = self.server.lock();
        self.library_gate(&mut state, team, &proof)?;
        Ok(self.library_readiness(&state, team))
    }

    async fn seal_library(
        &self,
        team: TeamId,
        marker: serde_json::Value,
        acknowledged: Vec<AccountId>,
        proof: DpopKey,
    ) -> Result<LibrarySeal, TransportError> {
        let mut state = self.server.lock();
        self.library_gate(&mut state, team, &proof)?;
        if !state.stepped_up.contains(&self.device_row) {
            return Err(TransportError::StepUpRequired(StepUpChallenge {
                acr_values: vec![STEP_UP_ACR.to_owned()],
                max_age_secs: 300,
            }));
        }
        let ready = self.library_readiness(&state, team);
        if ready.seal.state != LibraryState::Off {
            return Ok(ready.seal);
        }
        let current = super::push::current_version(&state, ScopeOwner::Team(team), "team");
        let sealed_under = marker.get("kv").and_then(serde_json::Value::as_u64);
        if !ready.blockers.is_empty()
            || ready
                .people
                .iter()
                .any(|person| !acknowledged.contains(&person.account))
            || sealed_under != current.map(u64::from)
        {
            return Err(not_ready());
        }
        let stored = StoredRecord {
            updated_by: Some(self.account),
            updated_device: Some(self.device_row.clone()),
            ..planted(
                &mut state,
                tablepro_records::Kind::LibraryState,
                tablepro_records::record_id::LIBRARY_STATE_ID,
                marker,
            )
        };
        keep(&mut state, ScopeOwner::Team(team), stored);
        begin_sealing(&mut state, team);
        Ok(seal_said(&state, team))
    }
}

// A row holds the key device whose certificate names the DSK `approve` gave it.
fn row_key_device(state: &State, account: AccountId, row: &DeviceRowId) -> Option<KeyDeviceId> {
    let dsk = state.held_dsk(row)?;
    let records = state.scopes.get(&ScopeOwner::Personal(account))?;
    records.records.values().find_map(|record| {
        let fields = record.fields.as_ref()?;
        if record.kind.as_str() != "key.device" || super::push::key_field(fields, "dsk") != Some(dsk) {
            return None;
        }
        match KeyRecordId::parse(KeyKind::Device, &record.record_id).ok()? {
            KeyRecordId::Device { key_device, .. } => Some(key_device),
            _ => None,
        }
    })
}
