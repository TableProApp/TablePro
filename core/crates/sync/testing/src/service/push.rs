// `POST /v2/sync/scopes/{scope}/changes` (0051, Push).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tablepro_keys::encoding::{AccountId, TeamId, WrapPurpose};
use tablepro_keys::record_id::{KeyKind, KeyRecordId};
use tablepro_keys::wrap::Recipient;
use tablepro_records::{kind as kinds, limits, merge_patch, record_id};
use tablepro_sync::api::ids::{ChangeTag, KindName, ScopeName};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::transport::{
    AppliedStamp, Change, ChangeOp, ChangeOutcome, DeletedReason, Proof, PushAnswer, PushBatch, RejectedCode,
    StoredCopy, StoredStamp, TransportError,
};
use uuid::Uuid;

use super::{Approval, FakeClient, ScopeOwner, State, StoredAnswer, StoredRecord, applied, history, sealed};

const MAX_CHANGES: usize = 500;
const MAX_CHANGE_SET: usize = 10_000;
const MAX_BODY_BYTES: usize = 4 << 20;
const IDEMPOTENCY_RETENTION_US: i64 = 86_400 * 1_000_000;
const REQUEST_LIFETIME_US: i64 = 600 * 1_000_000;
const RESET_HOLD_US: i64 = 7 * 24 * 3600 * 1_000_000;

// A switch that turns the kind off in the scope (0051, Policies).
pub(crate) fn policy_refuses(state: &State, owner: ScopeOwner, kind: &KindName) -> bool {
    let name = kind.as_str();
    let policies = state.policies;
    let team_password = match owner {
        ScopeOwner::Team(team) => state.teams.get(&team).is_some_and(|data| !data.password_sync),
        _ => false,
    };
    (name == "secret_envelope" && (!policies.password_sync || team_password))
        || (name == "history_entry" && (!policies.history_sync || !policies.personal_sync))
        || (matches!(owner, ScopeOwner::Personal(_)) && !kind.is_key() && !policies.personal_sync)
}

// The push body as the service receives it: the epoch, then each change as its JSON. Measured for the 4 MiB limit and
// hashed for idempotency, so neither depends on what stays on the device.
fn body(batch: &PushBatch) -> String {
    let changes: Vec<Value> = batch
        .changes
        .iter()
        .map(|change| {
            let base = change.base.as_ref().map(|tag| match tag {
                ChangeTag::Service(text) => Value::String(text.clone()),
                ChangeTag::CloudKit(_) => Value::Null,
            });
            let mut sent = match &change.op {
                ChangeOp::Write { patch, .. } => json!({
                    "kind": change.kind.as_str(), "record_id": change.record_id, "op": "patch",
                    "base_tag": base, "patch": patch,
                }),
                ChangeOp::Convert { fields } => json!({
                    "kind": change.kind.as_str(), "record_id": change.record_id, "op": "patch",
                    "base_tag": base, "patch": fields, "convert": true,
                }),
                ChangeOp::Delete => json!({
                    "kind": change.kind.as_str(), "record_id": change.record_id, "op": "delete", "base_tag": base,
                }),
            };
            if change.keep_replaced {
                sent["keep_replaced"] = Value::Bool(true);
            }
            sent
        })
        .collect();
    json!({"epoch": batch.epoch.map(|epoch| epoch.0.to_string()), "changes": changes}).to_string()
}

impl FakeClient {
    pub(crate) fn push_batch(&self, batch: &PushBatch) -> Result<PushAnswer, TransportError> {
        let mut state = self.server.lock();
        self.admit(&mut state, Some(batch.scope))?;
        let owner = ScopeOwner::of(batch.scope, self.account);
        let key = batch.idempotency_key.as_ref().ok_or(TransportError::ValidationFailed)?;
        // A push of key objects alone is judged as one change set, as each of 0051's change sets goes up alone.
        let change_set = !batch.changes.is_empty() && batch.changes.iter().all(|change| change.kind.is_key());
        let limit = if change_set { MAX_CHANGE_SET } else { MAX_CHANGES };
        if batch.changes.is_empty() || batch.changes.len() > limit || named_twice(&batch.changes) {
            return Err(TransportError::ValidationFailed);
        }
        if !state.record_versions && batch.changes.iter().any(|change| change.keep_replaced) {
            return Err(TransportError::ValidationFailed);
        }
        let body = body(batch);
        if body.len() > MAX_BODY_BYTES {
            return Err(TransportError::Server {
                status: 413,
                code: "payload_too_large".to_owned(),
                retry_after_ms: None,
            });
        }
        self.gate(&state, batch)?;
        if batch.epoch != Some(state.epoch()) {
            return Err(TransportError::EpochChanged);
        }
        let now = state.clock_us;
        state
            .idempotency
            .retain(|_, answer| now - answer.created_at_us < IDEMPOTENCY_RETENTION_US);
        let slot = (owner, self.account, key.0.clone());
        let digest: [u8; 32] = Sha256::digest(body.as_bytes()).into();
        let stored = state.idempotency.get(&slot).cloned();
        if stored.as_ref().is_some_and(|stored| stored.digest != digest) {
            return Err(TransportError::IdempotencyMismatch);
        }
        let before = state.clone();
        let (outcomes, applied) = self.judge_all(
            &mut state,
            owner,
            batch,
            stored.as_ref(),
            proof_key(&batch.proof).as_ref(),
        );
        if change_set
            && outcomes
                .iter()
                .any(|outcome| !matches!(outcome, ChangeOutcome::Applied { .. }))
        {
            *state = before;
            return Ok(PushAnswer {
                outcomes: whole_set_refused(outcomes),
            });
        }
        if change_set && applied.iter().any(Option::is_some) {
            mark_change_set(&mut state, owner, &applied);
        }
        let wrote_version = batch
            .changes
            .iter()
            .zip(&applied)
            .any(|(change, wrote)| wrote.is_some() && change.kind.as_str() == "key.version");
        if change_set && applied.iter().any(Option::is_some) {
            self.bind_rows(&mut state, owner, batch, proof_key(&batch.proof));
            if let ScopeOwner::Personal(account) = owner {
                applied::personal_set(&mut state, account, &self.device_row, &batch.changes);
            }
        }
        if applied.iter().any(Option::is_some) {
            let mut answer = stored.unwrap_or(StoredAnswer {
                digest,
                applied: vec![None; applied.len()],
                created_at_us: now,
            });
            for (held, wrote) in answer.applied.iter_mut().zip(applied) {
                if wrote.is_some() {
                    *held = wrote;
                }
            }
            state.idempotency.insert(slot, answer);
        }
        if let ScopeOwner::Team(team) = owner {
            // A team's new version meets every mark set before it (0051, Teams).
            if change_set
                && wrote_version
                && let Some(data) = state.teams.get_mut(&team)
            {
                data.rotation_due = data.due_again;
            }
            sealed::complete(&mut state, team);
        }
        Ok(PushAnswer { outcomes })
    }

    // Each change in the order sent. A replay answers what applied from the store, after the caller's role and every
    // other check pass again, and judges the rest again.
    fn judge_all(
        &self,
        state: &mut State,
        owner: ScopeOwner,
        batch: &PushBatch,
        stored: Option<&StoredAnswer>,
        proof: Option<&[u8; 32]>,
    ) -> (Vec<ChangeOutcome>, Vec<Option<ChangeOutcome>>) {
        let mut outcomes = Vec::with_capacity(batch.changes.len());
        let mut applied = Vec::with_capacity(batch.changes.len());
        for (index, change) in batch.changes.iter().enumerate() {
            let replayed = stored.and_then(|stored| stored.applied.get(index).cloned().flatten());
            let (outcome, wrote) = match replayed {
                Some(outcome) => match self.authorize(state, owner, change, &binding(batch, proof)) {
                    Ok(()) => (outcome, false),
                    Err(code) => (ChangeOutcome::Rejected { code }, false),
                },
                None => self.judge(state, owner, change, &binding(batch, proof)),
            };
            applied.push(wrote.then(|| outcome.clone()));
            outcomes.push(outcome);
        }
        (outcomes, applied)
    }

    // Whole-push refusals: approval, a lapse and the scope's own rules before any change is judged.
    fn gate(&self, state: &State, batch: &PushBatch) -> Result<(), TransportError> {
        // A build that does not see a sealed team would drop what its rotation owes it (0152, Key rotations from an old
        // app).
        if !self.library_header && batch.changes.iter().any(rotates_account) && self.holds_sealed_team(state) {
            // A 4xx on its first push makes a released build drop a replace's new keys (0102).
            let status = if batch.changes.iter().any(replaces_recovery_key) {
                503
            } else {
                403
            };
            return Err(TransportError::Server {
                status,
                code: "library_sealed".to_owned(),
                retry_after_ms: None,
            });
        }
        let approval = self.approval(state, &batch.proof);
        let keyed = |change: &Change| change.kind.is_key() || change.kind.as_str() == "secret_envelope";
        match batch.scope {
            ScopeName::Personal | ScopeName::History => {
                let allowed = match approval {
                    Approval::Approved => true,
                    Approval::Unapproved => batch.scope == ScopeName::Personal && before_approval(&batch.changes),
                    Approval::NoProof => false,
                };
                if !allowed {
                    return Err(TransportError::DeviceNotApproved);
                }
            }
            ScopeName::Team(team) => {
                let seals = state.teams.get(&team).is_some_and(super::Team::seals);
                if seals && batch.changes.iter().any(|change| seals_item(owner_of(team), change)) {
                    if state.license_key_rows.contains(&self.device_row) {
                        return Err(TransportError::InteractiveSignInRequired);
                    }
                    if approval != Approval::Approved {
                        return Err(TransportError::DeviceNotApproved);
                    }
                }
                if batch.changes.iter().any(keyed) && approval != Approval::Approved {
                    return Err(TransportError::DeviceNotApproved);
                }
            }
        }
        if state.lapsed && batch.changes.iter().any(|change| !change.kind.is_key()) {
            return Err(TransportError::LicenseExpired);
        }
        Ok(())
    }

    fn holds_sealed_team(&self, state: &State) -> bool {
        state.teams.iter().any(|(team, data)| {
            data.seals()
                && current_version(state, owner_of(*team), "team")
                    .is_some_and(|version| holds_team_key(state, *team, self.account, version))
        })
    }

    // One change, in the order sent; the flag says whether it wrote.
    fn judge(
        &self,
        state: &mut State,
        owner: ScopeOwner,
        change: &Change,
        bind: &Binding<'_>,
    ) -> (ChangeOutcome, bool) {
        if let Err(code) = self.check(state, owner, change, bind) {
            return (ChangeOutcome::Rejected { code }, false);
        }
        let stored = state
            .scopes
            .get(&owner)
            .and_then(|data| {
                data.records
                    .get(&(change.kind.as_str().to_owned(), change.record_id.clone()))
            })
            .cloned()
            // A live plaintext row an older build left is no record to a sealed write (0114, Rows that are not sealed).
            .filter(|record| {
                !sealed::is_personal_data(owner, &record.kind)
                    || record.deleted.is_some()
                    || record.fields.as_ref().is_some_and(sealed::is_sealed_body)
            });
        if change.kind.is_key() {
            return self.judge_key(state, owner, change, stored, bind);
        }
        match (&change.op, stored) {
            (ChangeOp::Delete, None) => (applied(None), false),
            (ChangeOp::Delete, Some(record)) if record.deleted.is_some() => (applied(Some(&record)), false),
            (_, Some(record)) if change.base.as_ref() != Some(&record.change_tag()) => (conflict(Some(&record)), false),
            (_, None) if change.base.is_some() => (conflict(None), false),
            (ChangeOp::Delete, Some(record)) => self.tombstone(state, owner, record),
            (ChangeOp::Write { patch, .. }, stored) => self.write(state, owner, change, patch, stored),
            (ChangeOp::Convert { fields }, stored) => self.convert(state, owner, change, fields, stored),
        }
    }

    fn judge_key(
        &self,
        state: &mut State,
        owner: ScopeOwner,
        change: &Change,
        stored: Option<StoredRecord>,
        bind: &Binding<'_>,
    ) -> (ChangeOutcome, bool) {
        let ChangeOp::Write { patch, .. } = &change.op else {
            return rejected(RejectedCode::CreateOnly);
        };
        if change.base.is_some() {
            return rejected(RejectedCode::CreateOnly);
        }
        match stored {
            // The same object again, as a retry or a push-back, answers applied and writes nothing.
            Some(record) if record.fields.as_ref() == Some(patch) => (applied(Some(&record)), false),
            Some(_) => rejected(RejectedCode::CreateOnly),
            None if keeps_released(state, owner, change, bind) => rejected(RejectedCode::BadStatement),
            None if let Err(code) = self.check_session(state, owner, change, patch, bind) => rejected(code),
            None => self.write(state, owner, change, patch, None),
        }
    }

    fn check(&self, state: &State, owner: ScopeOwner, change: &Change, bind: &Binding<'_>) -> Result<(), RejectedCode> {
        let kind = change.kind.as_str();
        if !record_id::well_formed(&change.record_id) {
            return Err(RejectedCode::BadRecordId);
        }
        if !kinds::admits(owner.scope().records_scope(), kind) {
            return Err(RejectedCode::KindNotInScope);
        }
        let reserved = kinds::is_reserved(kind);
        let id_fits = match change.kind.known() {
            Some(known) if reserved => record_id::check(known, &change.record_id).is_ok(),
            _ => true,
        };
        let personal_data = sealed::is_personal_data(owner, &change.kind);
        if !id_fits || (personal_data && !sealed::is_wire_id(&change.record_id)) {
            return Err(RejectedCode::BadRecordId);
        }
        self.authorize(state, owner, change, bind)?;
        self.check_library(state, owner, change)?;
        // A null in a patch removes its member (RFC 7396); the fields it leaves are checked again in `write`.
        if let ChangeOp::Write { patch, .. } | ChangeOp::Convert { fields: patch } = &change.op
            && let Err(refusal) = limits::check(&merge_patch::without_nulls(patch))
        {
            return Err(RejectedCode::parse(refusal.code()));
        }
        // A personal record is deleted by a sealed write, and only a client that asks for sealed records writes one.
        if personal_data && (!self.sealed_header || change.op == ChangeOp::Delete) {
            return Err(RejectedCode::SealedRequired);
        }
        check_quota(state, owner, change)?;
        check_case(state, owner, change)
    }

    // 0152, Checks per change, from the team's state to the writer's hold on its key.
    fn check_library(&self, state: &State, owner: ScopeOwner, change: &Change) -> Result<(), RejectedCode> {
        let ScopeOwner::Team(team) = owner else {
            return Ok(());
        };
        let Some(data) = state
            .teams
            .get(&team)
            .filter(|_| sealed::is_team_data(owner, &change.kind))
        else {
            return Ok(());
        };
        let marker = change.kind.as_str() == "library_state";
        let body = match &change.op {
            ChangeOp::Write { patch, .. } | ChangeOp::Convert { fields: patch } if sealed::is_sealed_body(patch) => {
                Some(patch)
            }
            _ => None,
        };
        if !data.seals() {
            if marker || body.is_some() || matches!(change.op, ChangeOp::Convert { .. }) {
                return Err(RejectedCode::LibraryNotSealed);
            }
            if data.sealed_required && change.op != ChangeOp::Delete {
                return Err(RejectedCode::SealedRequired);
            }
            return Ok(());
        }
        let Some(body) = body else {
            return Err(RejectedCode::SealedRequired);
        };
        if marker {
            let role = self.role(state, owner.scope());
            let stored = state.scopes.get(&owner).is_some_and(|scope| {
                scope
                    .records
                    .contains_key(&(change.kind.as_str().to_owned(), change.record_id.clone()))
            });
            if role != Some(Role::Owner) && (stored || data.library != Some(LibraryState::Sealed)) {
                return Err(RejectedCode::Role);
            }
        }
        if matches!(change.op, ChangeOp::Convert { .. })
            && (marker
                || self.role(state, owner.scope()) != Some(Role::Owner)
                || data.library != Some(LibraryState::Sealing))
        {
            return Err(RejectedCode::Role);
        }
        if data.rotation_due {
            return Err(RejectedCode::RotationDue);
        }
        let current = judged_version(state, owner, "team", body.get("kv"));
        match (body.get("kv").and_then(Value::as_u64), current.map(u64::from)) {
            (Some(kv), Some(current)) if kv < current => return Err(RejectedCode::KeyVersionStale),
            (Some(kv), Some(current)) if kv == current => {}
            _ => return Err(RejectedCode::KeyVersionUnknown),
        }
        if current.is_some_and(|version| holds_team_key(state, team, self.account, version)) {
            Ok(())
        } else {
            Err(RejectedCode::Role)
        }
    }

    // What a replay checks again before it answers from the store: the policies, the caller's role and the writer.
    fn authorize(
        &self,
        state: &State,
        owner: ScopeOwner,
        change: &Change,
        bind: &Binding<'_>,
    ) -> Result<(), RejectedCode> {
        if policy_refuses(state, owner, &change.kind) {
            return Err(RejectedCode::Policy);
        }
        self.check_role(state, owner, &change.kind)?;
        self.check_writer(change)?;
        self.check_bound(state, owner, change, bind)
    }

    // 0051, Roles in a team scope, without the holder checks a key object's statement carries.
    fn check_role(&self, state: &State, owner: ScopeOwner, kind: &KindName) -> Result<(), RejectedCode> {
        let ScopeOwner::Team(team) = owner else {
            return Ok(());
        };
        let role = self.role(state, owner.scope()).ok_or(RejectedCode::Role)?;
        let rotation_due = state.teams.get(&team).is_some_and(|data| data.rotation_due);
        let allowed = match (role, kind.as_str()) {
            (_, "key.member") | (Role::Owner | Role::Admin, _) => true,
            (Role::Editor | Role::Member, "key.version" | "key.wrap" | "key.ring") => rotation_due,
            (Role::Editor, name) => !name.starts_with("key."),
            (Role::Member, _) => false,
        };
        if allowed { Ok(()) } else { Err(RejectedCode::Role) }
    }

    // A key object whose id names an account is bound to that account (0051, Writer binding).
    fn check_writer(&self, change: &Change) -> Result<(), RejectedCode> {
        let Ok(kind) = KeyKind::parse(change.kind.as_str()) else {
            return Ok(());
        };
        let bound = KeyRecordId::parse(kind, &change.record_id)
            .ok()
            .and_then(|id| id.bound_account());
        match bound {
            Some(account) if account != self.account.0 => Err(RejectedCode::WriterBound),
            _ => Ok(()),
        }
    }

    // The binding 0051's table gives the rest (Writer binding): a request and its steps to their DPoP keys, a team
    // version, wrap or ring to its signer.
    fn check_bound(
        &self,
        state: &State,
        owner: ScopeOwner,
        change: &Change,
        bind: &Binding<'_>,
    ) -> Result<(), RejectedCode> {
        let ChangeOp::Write { patch, .. } = &change.op else {
            return Ok(());
        };
        if change.kind.as_str() == "key.reset" {
            return self.reset_bound(state, patch, bind);
        }
        if state.current_recipients
            && let ScopeOwner::Team(team) = owner
            && let Ok(KeyRecordId::Wrap(target)) = KeyRecordId::parse(KeyKind::Wrap, &change.record_id)
            && let Recipient::Account(account) = target.recipient
            && (state.current_av.get(&account) != Some(&target.recipient_version.get())
                || !state
                    .teams
                    .get(&team)
                    .is_some_and(|data| data.members.contains_key(&account)))
        {
            return Err(RejectedCode::BadStatement);
        }
        let me = self.account.to_wire();
        let bound = match (change.kind.as_str(), owner) {
            ("key.request", _) => bind.proof.is_some() && key_field(patch, "dsk") == bind.proof.copied(),
            ("key.sas", _) => self.sas_bound(state, owner, change, patch, bind),
            ("key.version", ScopeOwner::Team(_)) => patch.get("signer").and_then(Value::as_str) == Some(me.as_str()),
            ("key.wrap", ScopeOwner::Team(_)) => patch.get("wrapper").and_then(Value::as_str) == Some(me.as_str()),
            ("key.ring", ScopeOwner::Team(_)) => ring_signer(state, owner, change, bind) == Some(me),
            _ => true,
        };
        if bound { Ok(()) } else { Err(RejectedCode::WriterBound) }
    }

    // A reset proposal (0051, Resets): kind 2 from a row the push's DPoP key makes approved, kind 3 from one it does
    // not, else `bad_statement`; and the device certificate it proposes names that key, else `writer_bound`.
    fn reset_bound(&self, state: &State, patch: &Value, bind: &Binding<'_>) -> Result<(), RejectedCode> {
        let approved = bind.proof.is_some() && state.approved_dsk(&self.device_row).as_ref() == bind.proof;
        match patch
            .get("account")
            .and_then(|account| account.get("kind"))
            .and_then(Value::as_u64)
        {
            Some(2) if approved => {}
            Some(3) if !approved => {}
            _ => return Err(RejectedCode::BadStatement),
        }
        let dsk = patch.get("device").and_then(|device| key_field(device, "dsk"));
        if bind.proof.is_some() && dsk.as_ref() == bind.proof {
            Ok(())
        } else {
            Err(RejectedCode::WriterBound)
        }
    }

    // A `nonce` step's DSK is the caller's DPoP key; a `reveal` comes from the request's; a `cancel` from either.
    fn sas_bound(&self, state: &State, owner: ScopeOwner, change: &Change, patch: &Value, bind: &Binding<'_>) -> bool {
        let Some(proof) = bind.proof.copied() else {
            return false;
        };
        let Some((request, step)) = change.record_id.rsplit_once('/') else {
            return false;
        };
        let stored_key = |kind: &str, id: &str| {
            state
                .scopes
                .get(&owner)
                .and_then(|data| data.records.get(&(kind.to_owned(), id.to_owned())))
                .and_then(|record| record.fields.as_ref())
                .and_then(|fields| key_field(fields, "dsk"))
        };
        let requester = stored_key("key.request", request);
        let approver = stored_key("key.sas", &format!("{request}/nonce"));
        match step {
            "nonce" => key_field(patch, "dsk") == Some(proof),
            "reveal" => requester == Some(proof),
            "cancel" => requester == Some(proof) || approver == Some(proof),
            _ => false,
        }
    }

    // The account version step and the approval session's rules (0051, Change sets, Approval sessions): one open request
    // per row, steps and an approval only in an open session, and an approval only from the device that chose it, once
    // the new one revealed.
    fn check_session(
        &self,
        state: &State,
        owner: ScopeOwner,
        change: &Change,
        patch: &Value,
        bind: &Binding<'_>,
    ) -> Result<(), RejectedCode> {
        let ScopeOwner::Personal(account) = owner else {
            return Ok(());
        };
        let sets_account = bind.changes.iter().any(|other| other.kind.as_str() == "key.account");
        let id = KeyKind::parse(change.kind.as_str())
            .ok()
            .and_then(|kind| KeyRecordId::parse(kind, &change.record_id).ok());
        match id {
            Some(KeyRecordId::Account { av, .. }) if av.get() != state.current_av.get(&account).unwrap_or(&0) + 1 => {
                Err(RejectedCode::BadStatement)
            }
            Some(KeyRecordId::Request { .. }) => {
                let pending = sessions(state, account).any(|request| {
                    request.updated_device.as_ref() == Some(&self.device_row) && open(state, account, request)
                });
                // N asks again under the key device of a request that ended, with its own keys; no other device may.
                let taken = patch
                    .get("key_device")
                    .and_then(Value::as_str)
                    .is_some_and(|key_device| {
                        certified_ever(state, account, key_device)
                            || sessions(state, account)
                                .filter(|request| text(request, "key_device") == Some(key_device))
                                .any(|request| {
                                    open(state, account, request)
                                        || ["dsk", "dek"]
                                            .iter()
                                            .any(|key| text(request, key) != patch.get(*key).and_then(Value::as_str))
                                })
                    });
                match (pending, taken) {
                    (true, _) => Err(RejectedCode::RequestPending),
                    (_, true) => Err(RejectedCode::BadStatement),
                    _ => Ok(()),
                }
            }
            Some(KeyRecordId::Sas { .. }) => {
                let request = change.record_id.split('/').next().unwrap_or_default();
                let reveals = change.record_id.ends_with("/reveal");
                let running = sessions(state, account)
                    .any(|held| held.record_id == request && open(state, account, held))
                    && (!reveals || step(state, account, request, "nonce").is_some());
                if running {
                    Ok(())
                } else {
                    Err(RejectedCode::RequestClosed)
                }
            }
            Some(KeyRecordId::Device { key_device, .. }) if !sets_account && !state.unasked_approvals => {
                let wanted = key_device.to_wire();
                let chosen = sessions(state, account)
                    .filter(|request| open(state, account, request))
                    .filter(|request| text(request, "key_device") == Some(wanted.as_str()))
                    .filter(|request| step(state, account, &request.record_id, "reveal").is_some())
                    .filter(|request| {
                        !request
                            .updated_device
                            .as_ref()
                            .is_some_and(|row| state.removed_rows.contains(row))
                    })
                    .find_map(|request| step(state, account, &request.record_id, "nonce"))
                    .and_then(|nonce| nonce.fields.as_ref())
                    .ok_or(RejectedCode::RequestClosed)?;
                if key_field(chosen, "dsk").as_ref() == bind.proof {
                    Ok(())
                } else {
                    Err(RejectedCode::WriterBound)
                }
            }
            _ => Ok(()),
        }
    }

    // The `av` an account set reaches, and the row a change set approves, which holds its key device from then on: the
    // request's for an approval, the caller's for a genesis, a recovery and an activation.
    fn bind_rows(&self, state: &mut State, owner: ScopeOwner, batch: &PushBatch, proof: Option<[u8; 32]>) {
        let ScopeOwner::Personal(account) = owner else {
            return;
        };
        let reached: Option<u32> = batch
            .changes
            .iter()
            .filter(|change| change.kind.as_str() == "key.account")
            .filter_map(|change| change.record_id.rsplit('/').next()?.parse().ok())
            .max();
        let own_set = reached.is_some();
        if let Some(av) = reached {
            let current = state.current_av.entry(account).or_default();
            *current = av.max(*current);
        }
        if own_set && state.held_dsk(&self.device_row) == proof {
            return;
        }
        for change in batch
            .changes
            .iter()
            .filter(|change| change.kind.as_str() == "key.device")
        {
            let ChangeOp::Write { patch, .. } = &change.op else {
                continue;
            };
            let Some(dsk) = key_field(patch, "dsk") else { continue };
            let row = if own_set {
                (Some(dsk) == proof).then(|| self.device_row.clone())
            } else {
                sessions(state, account)
                    .find(|request| request.fields.as_ref().and_then(|fields| key_field(fields, "dsk")) == Some(dsk))
                    .and_then(|request| request.updated_device.clone())
            };
            if let Some(row) = row {
                state.bind_row(row, dsk);
            }
        }
    }

    fn write(
        &self,
        state: &mut State,
        owner: ScopeOwner,
        change: &Change,
        patch: &Value,
        stored: Option<StoredRecord>,
    ) -> (ChangeOutcome, bool) {
        let empty_patch = matches!(patch, Value::Object(members) if members.is_empty());
        if let Some(record) = &stored
            && empty_patch
            && record.deleted.is_none()
        {
            return (applied(Some(record)), false);
        }
        if let Some(record) = &stored
            && record.deleted.is_some()
            && change.kind.as_str() == "history_entry"
            && record.deleted != Some(DeletedReason::Policy)
        {
            return rejected(RejectedCode::CreateOnly);
        }
        if let Some(record) = &stored
            && record.deleted.is_none()
            && change.kind.as_str() == "history_entry"
        {
            return rejected(RejectedCode::CreateOnly);
        }
        // A sealed write replaces the fields whole, so no name of a plaintext row survives in it (0152).
        let base = stored
            .as_ref()
            .filter(|_| !seals_item(owner, change))
            .and_then(|record| record.fields.clone())
            .unwrap_or_else(|| Value::Object(Default::default()));
        let fields = merge_patch::apply(&base, patch);
        if let Err(refusal) = limits::check(&fields) {
            return rejected(RejectedCode::parse(refusal.code()));
        }
        if let Err(code) = check_sealed(state, owner, change.kind.as_str(), &fields) {
            return rejected(code);
        }
        let record = self.stamp(state, change, stored, Some(fields), None);
        (self.commit(state, owner, record, change.keep_replaced), true)
    }

    // A conversion replaces a live row that is still to convert, and the row keeps who wrote it and when (0152).
    fn convert(
        &self,
        state: &mut State,
        owner: ScopeOwner,
        change: &Change,
        fields: &Value,
        stored: Option<StoredRecord>,
    ) -> (ChangeOutcome, bool) {
        let from = match owner {
            ScopeOwner::Team(team) => state.teams.get(&team).and_then(|data| data.sealed_from),
            _ => None,
        };
        let Some(record) =
            stored.filter(|record| record.deleted.is_none() && from.is_some_and(|from| record.revision <= from))
        else {
            return rejected(RejectedCode::Role);
        };
        let mut converted = self.stamp(state, change, Some(record.clone()), Some(fields.clone()), None);
        converted.updated_by = record.updated_by;
        converted.updated_device = record.updated_device;
        converted.updated_at_us = record.updated_at_us;
        (self.commit(state, owner, converted, false), true)
    }

    fn tombstone(&self, state: &mut State, owner: ScopeOwner, record: StoredRecord) -> (ChangeOutcome, bool) {
        // Team library tombstones keep their fields until `/v1` sunsets (0051, Tombstones).
        let keep = record.kind.known().is_some_and(tablepro_records::Kind::is_team_library);
        let fields = if keep { record.fields.clone() } else { None };
        let change = Change {
            kind: record.kind.clone(),
            record_id: record.record_id.clone(),
            base: None,
            op: ChangeOp::Delete,
            keep_replaced: false,
        };
        let tombstone = self.stamp(state, &change, Some(record), fields, Some(DeletedReason::User));
        (self.commit(state, owner, tombstone, false), true)
    }

    fn stamp(
        &self,
        state: &mut State,
        change: &Change,
        stored: Option<StoredRecord>,
        fields: Option<Value>,
        deleted: Option<DeletedReason>,
    ) -> StoredRecord {
        let revision = state.take_revision();
        let now = state.clock_us;
        StoredRecord {
            kind: change.kind.clone(),
            record_id: change.record_id.clone(),
            version: stored.as_ref().map_or(1, |record| record.version + 1),
            revision,
            written_epoch: state.epoch(),
            write_tag: *Uuid::new_v4().as_bytes(),
            fields,
            deleted,
            taken_at_us: stored.as_ref().map_or(now, |record| record.taken_at_us),
            updated_at_us: now,
            updated_device: Some(self.device_row.clone()),
            updated_by: Some(self.account),
        }
    }

    fn commit(&self, state: &mut State, owner: ScopeOwner, record: StoredRecord, keep_replaced: bool) -> ChangeOutcome {
        let outcome = applied(Some(&record));
        let replaced = state
            .scopes
            .entry(owner)
            .or_default()
            .records
            .insert((record.kind.as_str().to_owned(), record.record_id.clone()), record);
        if let Some(old) = replaced {
            history::keep_replaced(state, owner, old, Some(self.account), keep_replaced);
        }
        outcome
    }
}

fn live<'a>(state: &'a State, account: AccountId, kind: &'a str) -> impl Iterator<Item = &'a StoredRecord> {
    state
        .scopes
        .get(&ScopeOwner::Personal(account))
        .into_iter()
        .flat_map(|data| data.records.values())
        .filter(move |record| record.kind.as_str() == kind && record.deleted.is_none())
}

fn sessions(state: &State, account: AccountId) -> impl Iterator<Item = &StoredRecord> {
    live(state, account, "key.request")
}

fn step<'a>(state: &'a State, account: AccountId, request: &str, step: &str) -> Option<&'a StoredRecord> {
    let id = format!("{request}/{step}");
    live(state, account, "key.sas").find(|record| record.record_id == id)
}

pub(crate) fn text<'a>(record: &'a StoredRecord, member: &str) -> Option<&'a str> {
    record.fields.as_ref()?.get(member)?.as_str()
}

fn open(state: &State, account: AccountId, request: &StoredRecord) -> bool {
    step(state, account, &request.record_id, "cancel").is_none()
        && !text(request, "key_device").is_some_and(|key_device| certified_ever(state, account, key_device))
        && expires_at(request).is_some_and(|expires| state.clock_us < expires)
        && identity(state, account, request.revision) == identity(state, account, u64::MAX)
}

// The account's IK in force at a revision. The words cover it, so a request from before a replace is over.
fn identity(state: &State, account: AccountId, before: u64) -> Option<&str> {
    let current = state.current_av.get(&account)?;
    live(state, account, "key.account")
        .filter(|record| record.revision < before)
        .filter_map(|record| Some((record.record_id.rsplit('/').next()?.parse::<u32>().ok()?, record)))
        .filter(|(av, _)| av <= current)
        .max_by_key(|(av, _)| *av)
        .and_then(|(_, record)| text(record, "ik"))
}

fn certified_ever(state: &State, account: AccountId, key_device: &str) -> bool {
    live(state, account, "key.device").any(|record| record.record_id.split('/').nth(1) == Some(key_device))
}

// Whether a `key.device` at the account's current `av` names the DSK.
pub(crate) fn certified_now(state: &State, account: AccountId, dsk: &[u8; 32]) -> bool {
    let Some(av) = state.current_av.get(&account).map(u32::to_string) else {
        return false;
    };
    live(state, account, "key.device").any(|record| {
        record.record_id.rsplit('/').next() == Some(av.as_str())
            && record
                .fields
                .as_ref()
                .and_then(|fields| key_field(fields, "dsk"))
                .as_ref()
                == Some(dsk)
    })
}

pub(crate) fn expires_at(record: &StoredRecord) -> Option<i64> {
    (record.kind.as_str() == "key.request").then_some(record.taken_at_us + REQUEST_LIFETIME_US)
}

pub(crate) fn held_until(record: &StoredRecord) -> Option<i64> {
    (record.kind.as_str() == "key.reset" && record.deleted.is_none()).then_some(record.taken_at_us + RESET_HOLD_US)
}

// What a device writes before approval (0051, Before approval): its request and that request's steps; a genesis,
// rotation or reset activation, each led by its `key.account`; a reset proposal; an IK-signed cancel.
fn before_approval(changes: &[Change]) -> bool {
    let all = |kinds: &[&str]| changes.iter().all(|change| kinds.contains(&change.kind.as_str()));
    let own_steps = changes.iter().all(|change| match change.kind.as_str() {
        "key.request" => true,
        "key.sas" => change.record_id.ends_with("/reveal") || change.record_id.ends_with("/cancel"),
        _ => false,
    });
    // A genesis, rotation or reset activation: one `key.account` and only the objects its change set holds.
    let account_set = all(&[
        "key.account",
        "key.device",
        "key.recovery",
        "key.version",
        "key.wrap",
        "key.ring",
    ]) && changes
        .iter()
        .filter(|change| change.kind.as_str() == "key.account")
        .count()
        == 1;
    // A cancel before approval carries the recovery key's IK signature.
    let signed_cancels = all(&["key.cancel"])
        && changes
            .iter()
            .all(|change| matches!(&change.op, ChangeOp::Write { patch, .. } if patch.get("sig").is_some()));
    own_steps || all(&["key.reset"]) || signed_cancels || account_set
}

// A genesis or a rotation keeps no key device but its writer's that a row of the account took and no row that was not
// removed holds now: the row signed out, was removed or took another (0051, After a restore). That device's
// certificate and `account` wraps are `bad_statement`.
fn keeps_released(state: &State, owner: ScopeOwner, change: &Change, bind: &Binding<'_>) -> bool {
    let ScopeOwner::Personal(account) = owner else {
        return false;
    };
    if !bind.changes.iter().any(|other| other.kind.as_str() == "key.account") {
        return false;
    }
    let Some(dsk) = kept_dsk(change, bind) else {
        return false;
    };
    let held = state
        .rows
        .iter()
        .any(|(row, of)| *of == account && state.held_dsk(row) == Some(dsk) && !state.removed_rows.contains(row));
    bind.proof != Some(&dsk) && state.taken.contains(&(account, dsk)) && !held
}

// The DSK of the key device a `key.device` certifies or an `account` wrap goes to, from its certificate in the push.
fn kept_dsk(change: &Change, bind: &Binding<'_>) -> Option<[u8; 32]> {
    let kind = KeyKind::parse(change.kind.as_str()).ok()?;
    let key_device = match KeyRecordId::parse(kind, &change.record_id).ok()? {
        KeyRecordId::Device { key_device, .. } => key_device,
        KeyRecordId::Wrap(target) if target.purpose == WrapPurpose::Account => match target.recipient {
            Recipient::Device(key_device) => key_device,
            Recipient::Account(_) => return None,
        },
        _ => return None,
    };
    bind.changes.iter().find_map(|other| {
        let ChangeOp::Write { patch, .. } = &other.op else {
            return None;
        };
        if other.kind.as_str() != "key.device" {
            return None;
        }
        match KeyRecordId::parse(KeyKind::Device, &other.record_id).ok()? {
            KeyRecordId::Device {
                key_device: certified, ..
            } if certified == key_device => key_field(patch, "dsk"),
            _ => None,
        }
    })
}

// What binds a change: the push's DPoP key and the push's other changes, where a ring's version record comes with it.
pub(crate) struct Binding<'a> {
    pub(crate) proof: Option<&'a [u8; 32]>,
    pub(crate) changes: &'a [Change],
}

fn binding<'a>(batch: &'a PushBatch, proof: Option<&'a [u8; 32]>) -> Binding<'a> {
    Binding {
        proof,
        changes: &batch.changes,
    }
}

pub(crate) fn proof_key(proof: &Proof) -> Option<[u8; 32]> {
    match proof {
        Proof::None => None,
        Proof::Dpop(key) => key.0.public().ok().map(|public| public.0),
    }
}

// A 32-byte key a body carries as canonical base64url.
pub(crate) fn key_field(fields: &Value, member: &str) -> Option<[u8; 32]> {
    let text = fields.get(member)?.as_str()?;
    let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
    bytes.try_into().ok()
}

// A ring's signer is its version record's, from the same change set or the scope.
fn ring_signer(state: &State, owner: ScopeOwner, change: &Change, bind: &Binding<'_>) -> Option<String> {
    let in_push = bind.changes.iter().find_map(|other| match &other.op {
        ChangeOp::Write { patch, .. }
            if other.kind.as_str() == "key.version" && other.record_id == change.record_id =>
        {
            patch.get("signer").and_then(Value::as_str).map(str::to_owned)
        }
        _ => None,
    });
    in_push.or_else(|| {
        state
            .scopes
            .get(&owner)?
            .records
            .get(&("key.version".to_owned(), change.record_id.clone()))?
            .fields
            .as_ref()?
            .get("signer")?
            .as_str()
            .map(str::to_owned)
    })
}

// The newest version of a scope key, from the version records the scope holds: `<owner>/<purpose>/<version>`. An
// account whose scope holds none has the personal version a test set, if any.
pub(crate) fn current_version(state: &State, owner: ScopeOwner, purpose: &str) -> Option<u32> {
    let held = state.scopes.get(&owner).and_then(|data| {
        data.records
            .values()
            .filter(|record| record.kind.as_str() == "key.version")
            .filter_map(|record| {
                let mut parts = record.record_id.rsplitn(3, '/');
                let version = parts.next()?.parse::<u32>().ok()?;
                (parts.next()? == purpose).then_some(version)
            })
            .max()
    });
    match (held, owner) {
        (Some(version), _) => Some(version),
        (None, ScopeOwner::Personal(account)) if purpose == "personal" => state
            .personal_versions
            .get(&account)
            .copied()
            .filter(|version| *version > 0),
        _ => None,
    }
}

// The version a body under `kv` is held against.
fn judged_version(state: &State, owner: ScopeOwner, purpose: &str, kv: Option<&Value>) -> Option<u32> {
    let current = current_version(state, owner, purpose)?;
    if !state.takes_older_versions || purpose != "team" {
        return Some(current);
    }
    let kv = kv.and_then(Value::as_u64).and_then(|kv| u32::try_from(kv).ok());
    Some(kv.map_or(current, |kv| kv.min(current)))
}

// An envelope or history entry only under its scope key's current version, and a team envelope not while the team is
// due a rotation (0051, Scopes and records; Teams).
fn check_sealed(state: &State, owner: ScopeOwner, kind: &str, fields: &Value) -> Result<(), RejectedCode> {
    let (key_owner, purpose) = match (kind, owner) {
        ("secret_envelope", ScopeOwner::Personal(account)) => (ScopeOwner::Personal(account), "personal"),
        ("secret_envelope", ScopeOwner::Team(team)) => {
            if state.teams.get(&team).is_some_and(|data| data.rotation_due) {
                return Err(RejectedCode::RotationDue);
            }
            (ScopeOwner::Team(team), "team")
        }
        ("history_entry", ScopeOwner::History(account)) => (ScopeOwner::Personal(account), "history"),
        (kind, ScopeOwner::Personal(account)) if kinds::is_personal_data(kind) => {
            if !sealed::is_sealed_body(fields) {
                return Err(RejectedCode::SealedRequired);
            }
            (ScopeOwner::Personal(account), "personal")
        }
        _ => return Ok(()),
    };
    let Some(kv) = fields.get("kv").and_then(Value::as_u64) else {
        return Err(RejectedCode::KeyVersionUnknown);
    };
    match judged_version(state, key_owner, purpose, fields.get("kv")).map(u64::from) {
        Some(current) if kv < current => Err(RejectedCode::KeyVersionStale),
        Some(current) if kv == current => Ok(()),
        _ => Err(RejectedCode::KeyVersionUnknown),
    }
}

// A new item over the team's limit. An edit of one it holds, and a deletion, always fit.
fn check_quota(state: &State, owner: ScopeOwner, change: &Change) -> Result<(), RejectedCode> {
    let ScopeOwner::Team(team) = owner else {
        return Ok(());
    };
    let Some(limit) = state.teams.get(&team).and_then(|data| data.item_limit) else {
        return Ok(());
    };
    let library = |kind: &str| matches!(kind, "library_connection" | "library_folder" | "library_query");
    let live = state.scopes.get(&owner).map_or(0, |data| {
        data.records
            .values()
            .filter(|record| record.deleted.is_none() && library(record.kind.as_str()))
            .filter(|record| record.kind != change.kind || record.record_id != change.record_id)
            .count()
    });
    if library(change.kind.as_str()) && change.op != ChangeOp::Delete && live >= limit {
        return Err(RejectedCode::QuotaExceeded);
    }
    Ok(())
}

// No two team library records of one kind whose ids match once lower-cased, tombstones included.
fn check_case(state: &State, owner: ScopeOwner, change: &Change) -> Result<(), RejectedCode> {
    let library = change.kind.known().is_some_and(tablepro_records::Kind::is_team_library);
    if !library || change.base.is_some() {
        return Ok(());
    }
    let collides = state.scopes.get(&owner).is_some_and(|data| {
        data.records.values().any(|record| {
            record.kind == change.kind
                && record.record_id != change.record_id
                && record_id::library_ids_match(&record.record_id, &change.record_id)
        })
    });
    if collides {
        Err(RejectedCode::IdCaseCollision)
    } else {
        Ok(())
    }
}

const fn owner_of(team: TeamId) -> ScopeOwner {
    ScopeOwner::Team(team)
}

fn seals_item(owner: ScopeOwner, change: &Change) -> bool {
    sealed::is_team_data(owner, &change.kind)
        && matches!(&change.op, ChangeOp::Write { patch, .. } | ChangeOp::Convert { fields: patch }
            if sealed::is_sealed_body(patch))
}

// The account has a wrap of the team key at `version`.
pub(crate) fn holds_team_key(state: &State, team: TeamId, account: AccountId, version: u32) -> bool {
    state.scopes.get(&owner_of(team)).is_some_and(|data| {
        data.records.values().any(|record| {
            record.kind.as_str() == "key.wrap"
                && matches!(
                    KeyRecordId::parse(KeyKind::Wrap, &record.record_id),
                    Ok(KeyRecordId::Wrap(target))
                        if target.version.get() == version && target.recipient == Recipient::Account(account)
                )
        })
    })
}

// A replace, a recovery or a rotation, and a reset's activation: any `key.account` but a genesis.
fn rotates_account(change: &Change) -> bool {
    let ChangeOp::Write { patch, .. } = &change.op else {
        return false;
    };
    let genesis = matches!(
        KeyRecordId::parse(KeyKind::Account, &change.record_id),
        Ok(KeyRecordId::Account { av, .. }) if av.get() == 1
    ) && patch.get("kind").and_then(Value::as_u64) == Some(0);
    change.kind.as_str() == "key.account" && !genesis
}

fn replaces_recovery_key(change: &Change) -> bool {
    matches!(&change.op, ChangeOp::Write { patch, .. }
        if change.kind.as_str() == "key.account" && patch.get("kind").and_then(Value::as_u64) == Some(1))
}

fn named_twice(changes: &[Change]) -> bool {
    let mut seen = std::collections::HashSet::new();
    !changes
        .iter()
        .all(|change| seen.insert((change.kind.as_str(), change.record_id.as_str())))
}

fn applied(record: Option<&StoredRecord>) -> ChangeOutcome {
    ChangeOutcome::Applied {
        tag: record.map(StoredRecord::change_tag),
        service: record.map(|record| AppliedStamp {
            version: record.version,
            revision: record.revision,
        }),
    }
}

fn conflict(record: Option<&StoredRecord>) -> ChangeOutcome {
    ChangeOutcome::Conflict {
        stored: record.map(|record| StoredCopy {
            tag: record.change_tag(),
            tombstone: record.deleted.is_some(),
            service: Some(StoredStamp {
                version: record.version,
                revision: record.revision,
                epoch: record.written_epoch,
            }),
            fields: None,
        }),
    }
}

fn rejected(code: RejectedCode) -> (ChangeOutcome, bool) {
    (ChangeOutcome::Rejected { code }, false)
}

// A change set applies whole or not at all: the rejected change keeps its code, every other answers `change_set`.
fn whole_set_refused(outcomes: Vec<ChangeOutcome>) -> Vec<ChangeOutcome> {
    outcomes
        .into_iter()
        .map(|outcome| match outcome {
            ChangeOutcome::Rejected { code } => ChangeOutcome::Rejected { code },
            _ => ChangeOutcome::Rejected {
                code: RejectedCode::ChangeSet,
            },
        })
        .collect()
}

// The revisions the set wrote, which are consecutive since nothing else writes under the lock.
fn mark_change_set(state: &mut State, owner: ScopeOwner, wrote: &[Option<ChangeOutcome>]) {
    let revisions: Vec<u64> = wrote
        .iter()
        .filter_map(|outcome| match outcome {
            Some(ChangeOutcome::Applied {
                service: Some(stamp), ..
            }) => Some(stamp.revision),
            _ => None,
        })
        .collect();
    if let (Some(first), Some(last)) = (revisions.iter().min(), revisions.iter().max())
        && let Some(data) = state.scopes.get_mut(&owner)
    {
        data.change_sets.push((*first, *last));
    }
}
