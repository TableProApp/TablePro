// The end-to-end flows of 0056, one trait per lane that fills them, so each lane writes its own `impl` in its own
// files. Every method answers `sync.unimplemented` until its lane overrides it; the fake in `tablepro-sync-testing`
// overrides them all. Flows a person starts come through the FFI; the `apply_*`, `seal_*`, `open_*` and `resume_*`
// calls are the engine's, made during a pass in revision order. `KeyHooks` is how a flow stops or locks the engine
// and reports to the app.

use async_trait::async_trait;
use secrecy::SecretString;
use serde_json::Value;
use tablepro_keys::KeysError;
use tablepro_keys::encoding::{AccountId, HistoryId, KeyDeviceId, RequestId, ResetId, TeamId, Version};
use tablepro_keys::envelope::EnvelopeId;
use tablepro_keys::keys::{Ed25519Public, ScopeKey};
use tablepro_keys::live::VersionKey;
use tablepro_keys::record::RecordIdKey;
use tablepro_keys::scope_key::{Start, VersionRecord};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use super::error::SyncError;
use super::ids::{DeviceRowId, EpochId, KindName, ScopeName};
use super::scopes::{Role, ScopeInfo, SignInMethod, StopReport, TeamMember};
use super::state::{KeyVersionState, PendingFlow, StoppedCause};
use super::transport::{Change, ChangeOutcome, DpopKey, PulledPage, PulledRecord};

pub trait KeyFlows:
    AccountFlows + ApprovalFlows + DeviceFlows + ResetFlows + TeamFlows + RestoreFlows + StopFlows
{
}

impl<T> KeyFlows for T where
    T: AccountFlows + ApprovalFlows + DeviceFlows + ResetFlows + TeamFlows + RestoreFlows + StopFlows
{
}

fn unimplemented<T>(what: &'static str) -> Result<T, SyncError> {
    Err(SyncError::unimplemented(what))
}

// K7-1: Keys, The recovery key, Pins, Genesis, Sign Out, Replace, Envelopes and history, Rollback.
#[async_trait]
pub trait AccountFlows: Send + Sync {
    async fn key_state(&self) -> Result<KeyState, SyncError> {
        unimplemented("keys.key_state")
    }

    // Whether the scopes body a pass just read lists the personal scope, and how the sign-in it was served to was made.
    fn saw_personal_scope(&self, listed: bool, served_to: Option<SignInMethod>) {
        let _ = (listed, served_to);
    }

    // The last scopes body was served to a license key's sign-in, which writes no key object and no envelope (core ADR
    // 0051, Interactive sign-in; 0112).
    fn license_key_sign_in(&self) -> bool {
        false
    }

    // Genesis step 1: R is made and shown, with the two groups the person types back before anything is pushed.
    async fn begin_genesis(&self) -> Result<RecoveryKeyDraft, SyncError> {
        unimplemented("keys.begin_genesis")
    }

    // Genesis step 2: the change set at `av` 1. When another device's genesis won, this device asks for approval.
    async fn finish_genesis(&self, draft: DraftId, typed: TypedBack) -> Result<GenesisOutcome, SyncError> {
        let _ = (draft, typed);
        unimplemented("keys.finish_genesis")
    }

    // A pass sends a genesis whose push was never answered again, the same objects, until the server answers it.
    async fn resume_genesis(&self) -> Result<(), SyncError> {
        unimplemented("keys.resume_genesis")
    }

    // Judges the account key objects this device already holds, once per start: an earlier build may have stopped short
    // of a change it can follow, and nothing more arrives for that change (0056, A device left out).
    async fn settle_held(&self) -> Result<(), SyncError> {
        Ok(())
    }

    // The revoke when online, then the device keys and key device id erased; nothing rotates (D7).
    async fn sign_out(&self) -> Result<SignOutOutcome, SyncError> {
        unimplemented("keys.sign_out")
    }

    // Replace Recovery Key: a rotation with R' and IK' endorsed by the old IK, which needs the current R.
    // Shows R' and the devices the rotation can keep: this one, and those it compared with that a device row holds.
    async fn begin_replace(&self, recovery_key: SecretString) -> Result<RotationDraft, SyncError> {
        let _ = recovery_key;
        unimplemented("keys.begin_replace")
    }

    // `keep` is the own-device pins the person ticked, each one the draft could keep; every other device joins again
    // by approval. A push never answered is queued: it goes up again on the next pass, and R' is the recovery key
    // once it applies.
    async fn finish_replace(
        &self,
        draft: DraftId,
        typed: TypedBack,
        keep: Vec<KeyDeviceId>,
    ) -> Result<FinishOutcome, SyncError> {
        let _ = (draft, typed, keep);
        unimplemented("keys.finish_replace")
    }

    async fn own_fingerprint(&self) -> Result<Fingerprint, SyncError> {
        unimplemented("keys.own_fingerprint")
    }

    // Another account's words, from the IK this device pinned for it.
    async fn fingerprint(&self, account: AccountId) -> Result<Fingerprint, SyncError> {
        let _ = account;
        unimplemented("keys.fingerprint")
    }

    // Who the person compared here, by the name and email the last comparison was made under.
    async fn compared_names(&self) -> Result<Vec<(AccountId, ShownAs)>, SyncError> {
        unimplemented("keys.compared_names")
    }

    // A scanned `TPF1:` code against the account's pinned IK. `Matches` and `Differs` count as `words_compared` and
    // `account_words_differ` do; anyone else's code says nothing about the account.
    async fn compare_qr(&self, account: AccountId, text: String, shown_as: ShownAs) -> Result<ScannedCode, SyncError> {
        let _ = (account, text, shown_as);
        unimplemented("keys.compare_qr")
    }

    // The account's words didn't match the person's. Nothing is wrapped to `shown`, the IK of the words they saw, until
    // a later comparison matches or its key changes (0056, Pins).
    async fn account_words_differ(&self, account: AccountId, shown: Ed25519Public) -> Result<(), SyncError> {
        let _ = (account, shown);
        unimplemented("keys.account_words_differ")
    }

    // The person compared the account's words another way, as on a call. `shown` is the IK of the words they saw: one
    // this device no longer pins, one replaced since, or other keys on offer, refuses it (0163).
    async fn words_compared(
        &self,
        account: AccountId,
        shown: Ed25519Public,
        shown_as: ShownAs,
    ) -> Result<(), SyncError> {
        let _ = (account, shown, shown_as);
        unimplemented("keys.words_compared")
    }

    // An open key-change alert: the IK pinned and the one offered, each with its words, to compare before accepting.
    async fn key_change(&self, account: AccountId) -> Result<Option<KeyChange>, SyncError> {
        let _ = account;
        unimplemented("keys.key_change")
    }

    // Re-confirming after a key-change alert, by comparing or by accepting, which is recorded as `first_use`. Bound to
    // the offered IK the person saw, so a different one offered since is not accepted with it.
    async fn accept_key_change(
        &self,
        account: AccountId,
        offered: Ed25519Public,
        how: Acceptance,
        shown_as: ShownAs,
    ) -> Result<(), SyncError> {
        let _ = (account, offered, how, shown_as);
        unimplemented("keys.accept_key_change")
    }

    async fn notices(&self) -> Result<Vec<KeyNotice>, SyncError> {
        unimplemented("keys.notices")
    }

    async fn dismiss_notice(&self, notice: NoticeId) -> Result<(), SyncError> {
        let _ = notice;
        unimplemented("keys.dismiss_notice")
    }

    // The personal scope's account certificates, device certificates, recovery blobs, PK and HK version records,
    // their rings and their wraps.
    async fn apply_account_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let _ = arrival;
        unimplemented("keys.apply_account_objects")
    }

    // A personal envelope under the newest PK version, after a pull of the key objects (0056, Writing).
    async fn seal_personal_envelope(
        &self,
        envelope: EnvelopeId,
        secret: SecretString,
        dest: Value,
    ) -> Result<Value, SyncError> {
        let _ = (envelope, secret, dest);
        unimplemented("keys.seal_personal_envelope")
    }

    // A pulled personal envelope, taken only under the version in force at its place in the order and never below
    // the copy held (0056, Rollback, In order). `in_force` is None in a snapshot.
    async fn open_personal_envelope(
        &self,
        envelope: EnvelopeId,
        fields: Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        let _ = (envelope, fields, in_force);
        unimplemented("keys.open_personal_envelope")
    }

    // The version a personal envelope is written under now; None while this device writes none (0056, Writing). One
    // held under an older version is sealed again, so after a rotation no secret rests under a key a removed device
    // held (0044, Removing a device).
    async fn personal_envelope_version(&self) -> Result<Option<Version>, SyncError> {
        unimplemented("keys.personal_envelope_version")
    }

    // The key that names sealed personal records on TablePro Sync's wire, from the root of the PK chain this device holds
    // (0114, Record ids on the wire). None while the device holds no PK.
    async fn record_ids(&self) -> Result<Option<RecordIds>, SyncError> {
        unimplemented("keys.record_ids")
    }

    // Personal records sealed whole under PK at `kv`, which must be the version they are written under now
    // (`personal_envelope_version`), each with the digest of its plaintext (0114, Writing).
    async fn seal_personal_records(
        &self,
        kv: Version,
        records: Vec<RecordToSeal>,
    ) -> Result<Vec<SealedOut>, SyncError> {
        let _ = (kv, records);
        unimplemented("keys.seal_personal_records")
    }

    // Each pulled copy opened under PK at its own `kv`, through the rings for an older one, its `id` checked against its
    // wire id; one result per copy, in order. The floor and the order are the engine's to judge (0114, Reading).
    async fn open_personal_records(&self, records: Vec<RecordToOpen>) -> Result<OpenedRecords, SyncError> {
        let _ = records;
        unimplemented("keys.open_personal_records")
    }

    // A history entry encrypted at push time under the newest HK version.
    async fn seal_history_entry(&self, entry: HistoryId, plaintext: Value) -> Result<Value, SyncError> {
        let _ = (entry, plaintext);
        unimplemented("keys.seal_history_entry")
    }

    async fn open_history_entry(&self, entry: HistoryId, fields: Value) -> Result<Value, SyncError> {
        let _ = (entry, fields);
        unimplemented("keys.open_history_entry")
    }

    // The DSK of the device keys in force, which every personal and history call and every key-object or envelope
    // write carries (0051, DPoP); None while the device holds no keys (0066, Rules).
    async fn dpop_key(&self) -> Result<Option<DpopKey>, SyncError> {
        unimplemented("keys.dpop_key")
    }

    // A stale file's key tables still rebuild, so no envelope opens yet: the ones held meanwhile are read again once
    // the rebuild ends, though no key row moved (0054, A stale file).
    fn rebuilding(&self) -> bool {
        false
    }
}

// K7-2: Approving a device.
#[async_trait]
pub trait ApprovalFlows: Send + Sync {
    // N: fixes its view, draws r_N and writes `key.request`.
    async fn request_approval(&self) -> Result<RequestId, SyncError> {
        unimplemented("keys.request_approval")
    }

    // A: the open requests of the account, newest first.
    async fn approval_requests(&self) -> Result<Vec<ApprovalRequest>, SyncError> {
        unimplemented("keys.approval_requests")
    }

    // A: writes the `nonce` step. Another approver's step first is `create_only`, which closes this sheet.
    async fn choose_request(&self, request: RequestId) -> Result<ApprovalSession, SyncError> {
        let _ = request;
        unimplemented("keys.choose_request")
    }

    // Either side, polled every 1 to 2 seconds while the sheet is open. Words show once.
    async fn approval_session(&self, request: RequestId) -> Result<ApprovalSession, SyncError> {
        let _ = request;
        unimplemented("keys.approval_session")
    }

    // The person confirmed the words: A pushes the approval change set; N merges once it arrives.
    async fn confirm_session(&self, request: RequestId) -> Result<ApprovalSession, SyncError> {
        let _ = request;
        unimplemented("keys.confirm_session")
    }

    // The person says the words differ: a `cancel` step with `mismatch`.
    async fn words_differ(&self, request: RequestId) -> Result<(), SyncError> {
        let _ = request;
        unimplemented("keys.words_differ")
    }

    // A `cancel` step with `user`.
    async fn cancel_session(&self, request: RequestId) -> Result<(), SyncError> {
        let _ = request;
        unimplemented("keys.cancel_session")
    }

    // `key.request` and `key.sas` records as a pull serves them.
    async fn apply_session_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let _ = arrival;
        unimplemented("keys.apply_session_objects")
    }

    async fn resume_approval(&self, request: RequestId) -> Result<(), SyncError> {
        let _ = request;
        unimplemented("keys.resume_approval")
    }

    // N's own session runs, from its request until its approval merges or the session ends. Its steps and the approval
    // arrive only in the personal scope, which a locked device reads for nothing else.
    async fn asks_for_approval(&self) -> Result<bool, SyncError> {
        Ok(false)
    }
}

// K7-2: Rotation, Removing a device, Recovery.
#[async_trait]
pub trait DeviceFlows: Send + Sync {
    // The account's key devices, as certificates, own-device pins and the server's device rows show them. A read of
    // the rows that fails fails the list, so a device is never shown on no row only because the read did not load.
    async fn account_devices(&self) -> Result<Vec<AccountDevice>, SyncError> {
        unimplemented("keys.account_devices")
    }

    // The key devices the account certifies, from what this device holds alone: what a pass tells the app it read.
    async fn certified_key_devices(&self) -> Result<Vec<KeyDeviceId>, SyncError> {
        Ok(self
            .account_devices()
            .await?
            .into_iter()
            .map(|device| device.key_device)
            .collect())
    }

    // Whether a record the server says `device` wrote is this device's own.
    fn is_this_device(&self, device: &DeviceRowId) -> bool {
        let _ = device;
        false
    }

    // The key device the server says a device row holds now, None when it holds none. Read where a failure shows, so a
    // removal never takes a row for keyless on a list that did not load (E2E F38).
    async fn row_key_device(&self, device: DeviceRowId) -> Result<Option<KeyDeviceId>, SyncError> {
        let _ = device;
        unimplemented("keys.row_key_device")
    }

    // Step 1 of a removal: the row goes first, behind a fresh step-up (`sync.step_up_required` carries the challenge).
    // Returns the key device the server had the row hold just before, which the key change then takes, whatever the
    // app read when the person chose the row.
    async fn remove_device_row(&self, device: DeviceRowId) -> Result<Option<KeyDeviceId>, SyncError> {
        let _ = device;
        unimplemented("keys.remove_device_row")
    }

    // Step 2: R typed, the sheet of devices to keep and members to review. Every key device no device row holds is
    // lost with `lost`: removing a row drops each key device it held, those from before a sign-out too.
    async fn begin_removal(
        &self,
        recovery_key: SecretString,
        lost: Vec<KeyDeviceId>,
    ) -> Result<RemovalReview, SyncError> {
        let _ = (recovery_key, lost);
        unimplemented("keys.begin_removal")
    }

    // Step 4: the rotation keeping `keep`, then each team rotated without `remove`; the choices stay in `key_pending`.
    async fn finish_removal(
        &self,
        review: DraftId,
        keep: Vec<KeyDeviceId>,
        remove: Vec<ReviewedMember>,
    ) -> Result<(), SyncError> {
        let _ = (review, keep, remove);
        unimplemented("keys.finish_removal")
    }

    // Recovery with R on a device with no approved device at hand: a rotation that keeps only this device.
    async fn recover(&self, recovery_key: SecretString) -> Result<(), SyncError> {
        let _ = recovery_key;
        unimplemented("keys.recover")
    }

    async fn resume_rotation(&self, av: Version) -> Result<(), SyncError> {
        let _ = av;
        unimplemented("keys.resume_rotation")
    }
}

// K7-2: Reset.
#[async_trait]
pub trait ResetFlows: Send + Sync {
    async fn pending_reset(&self) -> Result<Option<PendingReset>, SyncError> {
        unimplemented("keys.pending_reset")
    }

    // Kind 2 from an approved device, kind 3 from one that needs approval or that a rotation left out (0106). A lock
    // a new sign-in clears refuses as `Locked`. R' is shown.
    async fn begin_reset(&self, kind: ResetKind) -> Result<RecoveryKeyDraft, SyncError> {
        let _ = kind;
        unimplemented("keys.begin_reset")
    }

    // The `key.reset` alone; the honest server holds it 7 days.
    async fn finish_reset_proposal(&self, draft: DraftId, typed: TypedBack) -> Result<PendingReset, SyncError> {
        let _ = (draft, typed);
        unimplemented("keys.finish_reset_proposal")
    }

    async fn cancel_reset(&self, reset: ResetId, with: CancelWith) -> Result<(), SyncError> {
        let _ = (reset, with);
        unimplemented("keys.cancel_reset")
    }

    // The activation change set, from the proposing device, once `held_until` passed. The reset is done once it
    // applies: a team that did not take the new certificate is listed, and later passes send it again (0106).
    async fn activate_reset(&self, reset: ResetId) -> Result<ResetActivated, SyncError> {
        let _ = reset;
        unimplemented("keys.activate_reset")
    }

    // `key.reset` and `key.cancel` records as a pull serves them.
    async fn apply_reset_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let _ = arrival;
        unimplemented("keys.apply_reset_objects")
    }

    // The teams where this account is the only owner or admin while another member holds the current key, which a
    // reset would leave with no one to confirm it again (0106).
    async fn teams_only_this_account_confirms(&self) -> Result<Vec<TeamId>, SyncError> {
        unimplemented("keys.teams_only_this_account_confirms")
    }

    // A kind 3 proposal a restore lost answers `StepUpRequired` until the person steps up and calls again (0106).
    async fn resume_reset(&self, reset: ResetId) -> Result<(), SyncError> {
        let _ = reset;
        unimplemented("keys.resume_reset")
    }
}

// K7-3: Teams.
#[async_trait]
pub trait TeamFlows: Send + Sync {
    async fn team_keys(&self, team: TeamId) -> Result<TeamKeys, SyncError> {
        let _ = team;
        unimplemented("keys.team_keys")
    }

    // A team creation: the owner's `key.member`, TK v1 with `start` 1 and its wrap to the owner's AEK.
    async fn create_team_keys(&self, team: TeamId) -> Result<(), SyncError> {
        let _ = team;
        unimplemented("keys.create_team_keys")
    }

    // The person made this vault here, or pressed Set Up in one without a key: this device starts the key, now or in a
    // later pass, and remembers that across a restart (0163). `owner` is the Owner as the app shows them, None when it
    // can't say. The key goes to them only if the person compared them as that (0160). The app calls this again once the
    // words match where this wait asked for them: a comparison made elsewhere says nothing of who the Owner is.
    async fn request_vault_key(&self, vault: TeamId, owner: Option<ShownAs>) -> Result<VaultKey, SyncError> {
        let _ = (vault, owner);
        unimplemented("keys.request_vault_key")
    }

    // Whether this device was asked to start the vault's key and hasn't yet.
    async fn starts_vault_key(&self, vault: TeamId) -> Result<bool, SyncError> {
        let _ = vault;
        Ok(false)
    }

    // This person just put `account` in the vault. True when this device has its key, or starts it, and wraps it to them
    // once it read them there, since the person compared them before and no alert is open (0160). Not remembered across a
    // restart.
    async fn confirm_once_read(&self, vault: TeamId, account: AccountId, shown_as: ShownAs) -> Result<bool, SyncError> {
        let _ = (vault, account, shown_as);
        Ok(false)
    }

    // Whom `confirm_once_read` still waits to read.
    async fn people_to_confirm(&self) -> Vec<(TeamId, AccountId)> {
        Vec::new()
    }

    // `account` is taken out again, by this person or someone else.
    async fn confirm_no_more(&self, vault: TeamId, account: AccountId) {
        let _ = (vault, account);
    }

    // The server took `account` out. The key changes without them now, when this device may change it, whatever the server
    // says is due and whomever it still lists.
    async fn rotate_without(&self, vault: TeamId, account: AccountId) -> Result<(), SyncError> {
        let _ = (vault, account);
        Ok(())
    }

    // None for a team's first vault, whose key 0056 covers.
    async fn vault_key(&self, vault: TeamId) -> Result<Option<VaultKey>, SyncError> {
        let _ = vault;
        unimplemented("keys.vault_key")
    }

    // Whether the next roster has to say who made the vault: until the device holds a version of its key (0163).
    async fn wants_vault_maker(&self, vault: TeamId) -> Result<bool, SyncError> {
        let _ = vault;
        Ok(false)
    }

    // This account's current certificate as `key.member`: on joining, with every replace, and after every `av` change.
    async fn publish_member_certificate(&self, team: TeamId) -> Result<(), SyncError> {
        let _ = team;
        unimplemented("keys.publish_member_certificate")
    }

    // An owner's or admin's Confirm: the current version wrapped to the member's AEK. Pins on first use. Someone compared
    // under another name than `shown_as` is refused with `NameChanged`.
    async fn confirm_member(&self, team: TeamId, account: AccountId, shown_as: ShownAs) -> Result<(), SyncError> {
        let _ = (team, account, shown_as);
        unimplemented("keys.confirm_member")
    }

    // The next version, its ring and a wrap to each holder on the roster with no open alert, less `remove`. Also how
    // an owner or admin who held a stopped device's version confirms it again.
    async fn rotate_team(&self, team: TeamId, remove: Vec<AccountId>) -> Result<(), SyncError> {
        let _ = (team, remove);
        unimplemented("keys.rotate_team")
    }

    // An owner's restart with `start` 1 when no member on the roster holds the current version, wrapping to `confirm`.
    async fn restart_team(&self, team: TeamId, confirm: Vec<AccountId>) -> Result<(), SyncError> {
        let _ = (team, confirm);
        unimplemented("keys.restart_team")
    }

    // A restart of a team key this device held a version of, which it holds until the person compares the restarting
    // owner's words (0064).
    async fn held_restart(&self, team: TeamId) -> Result<Option<HeldRestart>, SyncError> {
        let _ = team;
        unimplemented("keys.held_restart")
    }

    // How the version after the one held starts, while it waits for the person to accept its signer's changed key.
    async fn version_behind_key_change(&self, team: TeamId) -> Result<Option<Start>, SyncError> {
        let _ = team;
        Ok(None)
    }

    // The person compared the restarting owner's six words and accepts: the restart applies, its signer is the holder
    // and its pin `compared`. Bound to the IK the person compared; accepting without comparing is not offered.
    async fn accept_restart(&self, team: TeamId, signer_ik: Ed25519Public) -> Result<(), SyncError> {
        let _ = (team, signer_ik);
        unimplemented("keys.accept_restart")
    }

    // "Credentials to rotate": the envelopes a removed party could read (0056, Old data), each judged by the value
    // `held` gives it too, so a value sealed again under a later version stays listed (0101).
    async fn credentials_to_rotate(
        &self,
        scope: ScopeName,
        held: Vec<HeldEnvelope>,
    ) -> Result<Vec<EnvelopeId>, SyncError> {
        let _ = (scope, held);
        unimplemented("keys.credentials_to_rotate")
    }

    // The roster, `rotation_due` and the caller's role from a scopes body, decided on only after the team's pull is
    // caught up.
    async fn roster_read(&self, team: TeamId, roster: Roster) -> Result<(), SyncError> {
        let _ = (team, roster);
        unimplemented("keys.roster_read")
    }

    // A team scope's `key.member`, version records, rings and wraps.
    async fn apply_team_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let _ = arrival;
        unimplemented("keys.apply_team_objects")
    }

    // Where the replay of the team's version records this device holds as the server served them reaches from `from`
    // (0056, Rollback, In order). Past the version a pull left in force when that pull met a record it could not verify
    // then, as one its own account signed before the approval brought the account's pin (0119).
    async fn team_replay(&self, team: TeamId, from: Option<Version>) -> Result<Option<Version>, SyncError> {
        let _ = (team, from);
        unimplemented("keys.team_replay")
    }

    // The version a team secret goes up under now, refused for the reason a push would be: the team due a rotation,
    // a role that writes no envelope, or no current version this account holds.
    async fn team_writing_version(&self, team: TeamId) -> Result<Version, SyncError> {
        let _ = team;
        unimplemented("keys.team_writing_version")
    }

    // As `team_writing_version`, for an envelope this device keeps until it goes up: a team due a rotation refuses none.
    async fn team_holding_version(&self, team: TeamId) -> Result<Version, SyncError> {
        self.team_writing_version(team).await
    }

    // `since` is the version a copy of the same value was first sealed under, when this seals that value again; a new
    // value starts at the version written now (0101).
    async fn seal_team_envelope(
        &self,
        team: TeamId,
        envelope: EnvelopeId,
        secret: SecretString,
        dest: Value,
        since: Option<Version>,
    ) -> Result<Value, SyncError> {
        let _ = (team, envelope, secret, dest, since);
        unimplemented("keys.seal_team_envelope")
    }

    async fn open_team_envelope(
        &self,
        team: TeamId,
        envelope: EnvelopeId,
        fields: Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        let _ = (team, envelope, fields, in_force);
        unimplemented("keys.open_team_envelope")
    }

    // A copy the device's own Team Library store holds, which a pull already judged or this device sealed: opened under
    // any version the device took, with no rollback floor and nothing recorded, so reading a copy that has not gone up
    // never moves the floor a pulled one is judged against (0056, Rollback).
    async fn open_held_team_envelope(
        &self,
        team: TeamId,
        envelope: EnvelopeId,
        fields: Value,
    ) -> Result<OpenedEnvelope, SyncError> {
        let _ = (team, envelope, fields);
        unimplemented("keys.open_held_team_envelope")
    }

    // A team's items and its marker, sealed under `kv`, which must be the version this device writes under now; each
    // `wire_id` is the record id itself (0152, The sealed record).
    async fn seal_team_records(
        &self,
        team: TeamId,
        kv: Version,
        records: Vec<RecordToSeal>,
    ) -> Result<Vec<SealedOut>, SyncError> {
        let _ = (team, kv, records);
        unimplemented("keys.seal_team_records")
    }

    // The newest restart of the team this account signed, below which no key reaches. None for a team that never started
    // over, or whose restart another account signed.
    async fn team_restarted_at(&self, team: TeamId) -> Result<Option<Version>, SyncError> {
        let _ = team;
        Ok(None)
    }

    // The key a live message under `version` opens with (0164). What this device can't read now is an answer, not an error:
    // the session waits for it. Only for opening: it says nothing about whether this version may still be written under.
    async fn vault_key_at(&self, vault: TeamId, version: Version) -> Result<VaultKeyAt, SyncError> {
        let _ = (vault, version);
        unimplemented("keys.vault_key_at")
    }

    // The key each live message is sealed under, asked for again for every one. Refused as a push is.
    async fn vault_sealing_key(&self, vault: TeamId) -> Result<HeldVaultKey, SyncError> {
        let _ = vault;
        unimplemented("keys.vault_sealing_key")
    }

    // Whether this account holds the team's newest key, so a copy sealed under it opens here. False for a member no holder
    // confirmed, and while the key tables cannot be trusted.
    async fn team_opens(&self, team: TeamId) -> Result<bool, SyncError> {
        let _ = team;
        unimplemented("keys.team_opens")
    }

    // Whether a key of the team, or this account's own, moved to a suite this build does not know (0051, Key suites).
    async fn team_needs_update(&self, team: TeamId) -> Result<bool, SyncError> {
        let _ = team;
        Ok(false)
    }

    // Whether a rotation the team is due waits for a holder whose own keys moved to such a suite.
    async fn team_rotation_blocked(&self, team: TeamId) -> Result<bool, SyncError> {
        let _ = team;
        Ok(false)
    }

    // Each body opened under TK at its own version. One that only waits for a key answers `NotAllowed`; one that names
    // a secret at any depth is `keys.encoding`, as the server refused it while it could read it.
    async fn open_team_records(&self, team: TeamId, records: Vec<RecordToOpen>) -> Result<OpenedRecords, SyncError> {
        let _ = (team, records);
        unimplemented("keys.open_team_records")
    }
}

// K7-4: After a restore; What cannot go back.
#[async_trait]
pub trait RestoreFlows: Send + Sync {
    // On a new epoch, before any other record: the key objects this account signed that the snapshot lacks, as
    // change sets in 0051's order. The engine pushes them one at a time and answers each.
    async fn push_back(&self, epoch: EpochId) -> Result<Vec<KeyChangeSet>, SyncError> {
        let _ = epoch;
        unimplemented("keys.push_back")
    }

    // A refused account set locks the account's devices and a refused team version ends the team on this device. A
    // wrap or `key.member` alone ends nothing, and a set refused only for `key_dependency` waits (0064). An account set
    // refused only for kept devices that a row released after the plan read the rows is planned again (0087).
    async fn push_back_answered(
        &self,
        set: KeyChangeSet,
        outcomes: Vec<ChangeOutcome>,
    ) -> Result<PushBackVerdict, SyncError> {
        let _ = (set, outcomes);
        unimplemented("keys.push_back_answered")
    }
}

// K7-4: A stopped device.
#[async_trait]
pub trait StopFlows: Send + Sync {
    // The reports and withdrawals to send, withdrawals first per team (0054, `key_pending`).
    async fn stop_actions(&self) -> Result<Vec<StopAction>, SyncError> {
        unimplemented("keys.stop_actions")
    }

    async fn stop_action_sent(&self, action: StopAction) -> Result<(), SyncError> {
        let _ = action;
        unimplemented("keys.stop_action_sent")
    }

    async fn resume_withdrawal(&self, team: TeamId) -> Result<(), SyncError> {
        let _ = team;
        unimplemented("keys.resume_withdrawal")
    }
}

// The engine's side: how a key flow stops or locks it and reports to the app. Each returns at once.
pub trait KeyHooks: Send + Sync {
    // Nothing personal syncs; the device keeps its keys and shows why.
    fn lock(&self, cause: LockCause);

    // The scope writes no secret under its key and holds its envelopes in the queue. The cause is the one its
    // `key_versions` row records (0062); a team due a rotation is the engine's own wait, from the scopes body.
    fn stop_scope(&self, scope: ScopeName, cause: StoppedCause);

    fn resume_scope(&self, scope: ScopeName);

    // Nothing clears it: a refused push-back or a fork (`keys.conflict`).
    fn end_scope(&self, scope: ScopeName, epoch: Option<EpochId>);

    fn notice(&self, notice: KeyNotice);

    // A flow wrote something a pass should carry.
    fn pass_soon(&self);

    // An open approval session waits on the other side's step, which only a pull of the personal scope brings.
    fn approval_poll_soon(&self);
}

// A draft, review or other flow step this service holds between two calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DraftId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoticeId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyState {
    // No secret store: team plaintext records only.
    NoDeviceStore,
    // The key kinds have not been read yet.
    Unknown,
    // The server lists no personal scope: the plan includes neither TablePro Sync nor a Team Library seat, and the
    // account has never written one, so it has no keys and can make none (0051, Gates).
    NotIncluded,
    // The sign-in came from a license key, which the server lists no personal scope for and takes no key object from,
    // and this device holds no keys of the account: the account's own sign-in is needed (0051, Interactive sign-in;
    // 0112).
    InteractiveSignInRequired,
    // The account has no `key.account`: genesis is offered.
    NoKeys,
    // The account has keys and this device holds none it can use: approval, recovery or reset is offered.
    NeedsApproval { request: Option<RequestId> },
    Approved { av: Version, key_device: KeyDeviceId },
    Locked { cause: LockCause },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LockCause {
    // 403 `device_removed`.
    DeviceRemoved,
    // A verified certificate at a newer `av` and none for this key device in its change set.
    LeftOutOfRotation,
    // An unendorsed IK on the own account, as after a reset elsewhere.
    OwnAccountReset,
    // A refused push-back of the account's own objects: sign out, then recover or reset.
    AccountEnded,
    // A state file with no anchor handles no secret until approved again or recovered.
    Unanchored,
    // A personal or history catch-up it could not verify (`keys.stale`).
    PersonalStopped,
    // The account's keys moved to a suite this build does not know: only an update clears it (0051, Key suites).
    UpdateNeeded,
}

// R as the person sees it once, and the two of its 14 groups they type back.
#[derive(Debug, Clone)]
pub struct RecoveryKeyDraft {
    pub draft: DraftId,
    pub text: SecretString,
    // Group indexes from 0 to 13, chosen at random.
    pub check: [u8; 2],
}

#[derive(Debug, Clone)]
pub struct TypedBack {
    pub groups: [SecretString; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GenesisOutcome {
    Created,
    // The keys made here are discarded and the device asks for approval.
    AnotherDeviceWon,
    // The push was never answered, so it may have applied: it goes up again on the next pass, never a new one (0102).
    Queued,
}

// A key change the person finished: applied, or queued after a push that was never answered, which may have applied
// and goes up again on the next pass, so it can no longer be taken back (0102).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FinishOutcome {
    Applied,
    Queued,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignOutOutcome {
    Revoked,
    // Offline: erased anyway; the row keeps the old certificate until approved again, left out or removed.
    ErasedOffline,
}

// A held restart: the version, the account that signed it, and the words the person compares before accepting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldRestart {
    pub team: TeamId,
    pub version: Version,
    pub signer: AccountId,
    pub signer_ik: Ed25519Public,
    pub words: Fingerprint,
    // The signer may be on no roster, so their row can't say it.
    pub words_differed: bool,
}

// R' as a draft, with the devices a rotation can keep, ticked by default when they can be kept.
#[derive(Debug, Clone)]
pub struct RotationDraft {
    pub recovery: RecoveryKeyDraft,
    pub devices: Vec<ReviewedDevice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyChange {
    pub account: AccountId,
    pub pinned: Fingerprint,
    pub offered: Fingerprint,
    pub offered_ik: Ed25519Public,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    pub ik: Ed25519Public,
    // Words 0 to 5 of the account's fingerprint.
    pub words: Vec<String>,
    // `TPF1:` and 52 Base32 symbols.
    pub qr: String,
    // What the person last compared this account under here, for the screen that shows its words.
    pub compared_as: Option<ShownAs>,
}

// Someone's name and email as the app showed them. The server says both, so a comparison counts only for what the person
// saw with it (0160).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct ShownAs {
    pub name: Option<String>,
    pub email: Option<String>,
}

impl ShownAs {
    pub fn names_someone(&self) -> bool {
        [&self.name, &self.email]
            .into_iter()
            .flatten()
            .any(|shown| !shown.trim().is_empty())
    }

    pub fn same_person(&self, other: &Self) -> bool {
        let name = |shown: &Self| shown.name.as_deref().map(|name| name.trim().nfc().collect::<String>());
        let email = |shown: &Self| shown.email.as_deref().map(|email| email.trim().to_lowercase());
        name(self) == name(other) && email(self) == email(other)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScannedCode {
    Matches,
    Differs,
    // This account's own.
    Own,
    // Another person's this device pinned.
    Someone(AccountId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Acceptance {
    Compared,
    WithoutComparing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyNotice {
    pub id: NoticeId,
    pub kind: KeyNoticeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyNoticeKind {
    // "Ana replaced her recovery key."
    RecoveryKeyReplaced {
        account: AccountId,
    },
    // An alert in every team the account is in.
    KeysChanged {
        account: AccountId,
    },
    TeamKeyRestarted {
        team: TeamId,
    },
    // "The team key was started over by Ana. Compare her words before using it." (0064)
    RestartHeld {
        team: TeamId,
        signer: AccountId,
    },
    ResetPending {
        reset: ResetId,
    },
    // A kind 3 reset a restore lost, which this device proposes again only after a fresh step-up (0065).
    ResetWaitsForStepUp {
        reset: ResetId,
    },
    // With `replace_recovery_key` the server may have gone back to a backup since the keys before the reset, so a
    // teammate may refuse the new ones until the person replaces the recovery key (0051, Restore).
    ResetEnded {
        reset: ResetId,
        state: ResetState,
        replace_recovery_key: bool,
    },
    DeviceRemoved {
        device: DeviceRowId,
    },
    // A wrap or version addressed to one of this account's superseded `av`s: the member copied its certificate again.
    SupersededWrap {
        team: TeamId,
    },
    // A key object at a held id with other fields, or another record at an anchored version.
    Conflict {
        scope: ScopeName,
    },
    ScopeStopped {
        scope: ScopeName,
        cause: StoppedCause,
    },
    ScopeEnded {
        scope: ScopeName,
    },
    Locked {
        cause: LockCause,
    },
}

// What a pull served for the key layer, in revision order on a delta page; a snapshot's go in as one set once the
// pull is caught up (0056, Rollback).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyArrival {
    pub scope: ScopeName,
    pub records: Vec<PulledRecord>,
    pub order: ArrivalOrder,
    // In order, the version in force at the first record as the engine has it for the page so far: a page can carry
    // several runs of key objects, and the state file holds only the position its last commit left. None in a
    // snapshot, which carries no order.
    pub in_force: Option<Version>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArrivalOrder {
    InOrder,
    Snapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyApplied {
    // The scope key version in force after the last record, which the engine stores with the cursor.
    pub in_force: Option<Version>,
    // Held until the certificate or version record they name arrives, never refused for that.
    pub held: Vec<String>,
    pub refused: Vec<RefusedObject>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedObject {
    pub record_id: String,
    pub error: KeysError,
}

// NK and the PK version it came from.
#[derive(Debug, Clone)]
pub struct RecordIds {
    pub root: Version,
    pub key: std::sync::Arc<RecordIdKey>,
}

impl RecordIds {
    pub fn wire_id(&self, kind: &KindName, local_id: &str) -> Result<String, SyncError> {
        Ok(self.key.wire_id(kind.as_str(), local_id)?)
    }
}

// A sealed record's plaintext body: the record's fields, its move marker included, or a deletion.
#[derive(Debug, Clone, PartialEq)]
pub enum RecordBody {
    Fields(Value),
    Deleted,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordToSeal {
    pub kind: KindName,
    pub wire_id: String,
    pub local_id: String,
    pub rv: Version,
    pub body: RecordBody,
}

// The sealed body that goes in `fields`, and the SHA-256 of the plaintext it seals.
#[derive(Debug, Clone, PartialEq)]
pub struct SealedOut {
    pub fields: Value,
    pub digest: [u8; 32],
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordToOpen {
    pub kind: KindName,
    pub wire_id: String,
    pub fields: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenedRecord {
    pub kv: Version,
    pub rv: Version,
    pub local_id: String,
    pub body: RecordBody,
    pub digest: [u8; 32],
}

#[derive(Debug)]
pub struct OpenedRecords {
    // The newest PK version the device holds as it opened them.
    pub newest: Version,
    pub records: Vec<Result<OpenedRecord, SyncError>>,
}

#[derive(Debug, Clone)]
pub struct OpenedEnvelope {
    pub secret: SecretString,
    // The destination it was sealed for, which the record's current fields must match at use.
    pub dest: Value,
    pub kv: Version,
    // The version this value was first sealed under (0101): a team envelope's `since`, never above `kv`; `kv` for one
    // that carries none, as every personal envelope.
    pub since: Version,
}

// A sealed copy of a team envelope this device holds: the one the server last gave it, or the one its Team Library store
// keeps, which differ while a write of it waits to go up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldEnvelope {
    pub id: EnvelopeId,
    pub fields: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub request: RequestId,
    pub device: Option<DeviceRowId>,
    pub device_name: Option<String>,
    pub platform: Option<String>,
    pub requested_at_us: i64,
    // When the session ends unless chosen, as the server set it, so an app clears its notice then.
    pub expires_at_us: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionRole {
    NewDevice,
    Approver,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionPhase {
    // N's request is written; no approver holds it yet.
    Open,
    // An approver wrote its `nonce` step.
    Chosen,
    // Both sides can show the words.
    Compare { words: Vec<String> },
    // This side's person confirmed; waiting for the other side.
    Confirmed,
    Approved,
    // Another approver holds the session: "being approved on Mac mini".
    TakenElsewhere,
    Cancelled { reason: SessionEnd },
    // N: the approval applied and did not check out, for `code`'s reason. N took it back and keeps its keys as they
    // were (0064, 0102). Both of these last only while the service runs; read after a restart the session is
    // `Cancelled`.
    Refused { code: &'static str },
    // N: its person ended the session after the approval had applied, so N took it back (0102).
    Withdrawn { reason: SessionEnd },
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionEnd {
    User,
    Mismatch,
    Commitment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalSession {
    pub request: RequestId,
    pub role: SessionRole,
    pub phase: SessionPhase,
    pub expires_at_us: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountDevice {
    pub key_device: KeyDeviceId,
    pub device: Option<DeviceRowId>,
    // The row that asked for this key device's approval, as a session this device approved recorded it. The row may
    // hold another key device by now, so it names the key device and never stands for the row that holds it.
    pub requested_by: Option<DeviceRowId>,
    pub name: Option<String>,
    pub platform: Option<String>,
    pub added_at_us: Option<i64>,
    pub this_device: bool,
    // This device compared with it, so a rotation can keep it.
    pub compared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalReview {
    pub review: DraftId,
    pub devices: Vec<ReviewedDevice>,
    // Members this account confirmed under an `av` a lost device held a certificate for.
    pub members: Vec<ReviewedMember>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedDevice {
    pub device: AccountDevice,
    // Ticked by default: every device the person can keep.
    pub keep_by_default: bool,
    // The person can tick it: compared, held by a device row, and not lost. A key device no row holds was removed or
    // signed out, and the rotation leaves it out whatever is ticked. This device stays, so it is never one to tick.
    pub can_keep: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ReviewedMember {
    pub team: TeamId,
    pub account: AccountId,
    pub confirmed_under_av: Version,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResetKind {
    // Kind 2: keeps the scope keys this device holds.
    KeepScopeKeys,
    // Kind 3: starts empty; the server deletes the personal and history records when it activates.
    StartEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResetState {
    Pending,
    Cancelled,
    Superseded,
    Active,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReset {
    pub reset: ResetId,
    pub kind: ResetKind,
    pub state: ResetState,
    // This device proposed it, so it may activate it.
    pub mine: bool,
    pub proposed_by: Option<DeviceRowId>,
    pub taken_at_us: i64,
    pub held_until_us: i64,
}

// A reset that activated, with the teams that have not taken the account's new certificate yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResetActivated {
    pub teams_waiting: Vec<TeamWaiting>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TeamWaiting {
    pub team: TeamId,
    pub error: SyncError,
}

#[derive(Debug, Clone)]
pub enum CancelWith {
    // A device certified at the current `av`.
    ThisDevice,
    // R's IK signature, carried by any device of the account.
    RecoveryKey(SecretString),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamKeys {
    pub team: TeamId,
    pub version: Option<Version>,
    pub state: KeyVersionState,
    pub stopped_cause: Option<StoppedCause>,
    pub rotation_due: bool,
    // This account holds the current version, and this device can open it (0100).
    pub holder: bool,
    // The device read who holds the current version. False while it has the version, as an approval brings it, but not
    // yet the key objects that say who holds it: no holder is left only once that is read (E2E W12).
    pub holders_known: bool,
    // The device read the team's roster in the epoch it syncs the team in. Until then it can tell neither whether the
    // team has a key nor who is on it, and creating, confirming, rotating or restarting its key answers
    // `sync.team_not_read` (E2E O5).
    pub roster_known: bool,
    pub members: Vec<MemberKeys>,
    // The stop reports owners and admins see (0051, A stopped device).
    pub stopped: Vec<StoppedDevice>,
    // A newer key of the team, or of this account, is of a suite this build does not know: what the rest says is of the
    // older key, and no team key action runs before an update (0051, Key suites).
    pub needs_update: bool,
    pub next_waits_for: Option<NextVersionWait>,
}

// Whose changed key the version after the one held waits behind (0152). They may have left the team since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextVersionWait {
    pub account: AccountId,
    // Their words or keys didn't match on one of this account's devices.
    pub words_differ: bool,
}

impl TeamKeys {
    // `me` is the team's only owner or admin while another member holds the current version. After a reset of `me`,
    // no one there could confirm it again, since only an owner or admin confirms, so the apps say to make another
    // holder an admin (0106).
    pub fn sole_confirmer(&self, me: AccountId) -> bool {
        let others = || self.members.iter().filter(move |member| member.account != me);
        self.members
            .iter()
            .any(|member| member.account == me && member.role.manages_keys())
            && !others().any(|member| member.role.manages_keys())
            && others().any(|member| member.holder)
    }

    // Nobody else in it can open what it holds, so it is lost to all of them once this account leaves (0160).
    pub fn only_holder(&self, me: AccountId) -> bool {
        self.holder && !self.members.iter().any(|member| member.account != me && member.holder)
    }
}

// A version of a vault's key with the record it was checked against.
#[derive(Debug)]
pub struct HeldVaultKey {
    pub(crate) record: VersionRecord,
    pub(crate) key: ScopeKey,
}

impl HeldVaultKey {
    // A record nobody verified, for a test outside this crate. No build that ships has it, whatever features it is given:
    // the release profiles have no debug assertions.
    #[cfg(all(feature = "fakes", debug_assertions))]
    pub fn unverified(record: VersionRecord, key: ScopeKey) -> Self {
        Self { record, key }
    }

    pub fn version(&self) -> Version {
        self.record.key.version
    }

    pub fn version_key(&self) -> Result<VersionKey<'_>, KeysError> {
        VersionKey::new(&self.record, &self.key)
    }
}

#[derive(Debug)]
pub enum VaultKeyAt {
    Held(HeldVaultKey),
    NotYet,
    // Its record, or the way to it, is of a suite this build doesn't know. The build can't verify that record, so the
    // session waits as for `NotYet`: a server can make one up, and a batch that counted as empty here alone would split
    // the text.
    NeedsUpdate,
}

// What a vault's row says about its key on this device (0163). `TeamKeys` says the rest once the device holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultKey {
    // The next pass reads the vault's people, its maker and its key objects. Nobody can do anything meanwhile.
    Reading,
    // `by` starts the key: this account with `request_vault_key`, or the person named in their app.
    NoKey { by: AccountId },
    // This device was asked to start the key, and starts it once `wait` ends.
    Starting { wait: VaultKeyWait },
    // There is a key, and none of it is for the keys this account has now.
    Unconfirmed { ends: VaultKeyEnd },
    // This person compares the new words of `account`, who started the vault's key or confirmed this account, or on whom
    // the version after the one this device has hangs. In that last case what this device writes waits here until then.
    // The app never offers to accept the new key without comparing: a server can make one up, and it signs validly.
    KeysChanged { account: AccountId },
    // The same person, whose words or keys didn't match on one of this account's devices.
    WordsDiffer { account: AccountId },
    // Nobody whose key this device can check stands behind the vault's key, so it takes none of it.
    Refused { ends: VaultKeyEnd },
    // With `newcomers_wait`, whoever is added may be refused, until it ends that way. Without it this device knows of
    // nothing that would keep them out.
    Held { newcomers_wait: Option<VaultKeyEnd> },
    // This device's key of the vault stopped or ended. `team_keys` says why.
    Stopped,
}

// What the Owner does when nothing comes of the people an ending names. Those who used the key come first in it. A wrap
// alone doesn't show that someone's app took the key, and the app on a new computer may refuse one it had before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultKeyElse {
    // Adds this person, who may have the key, back as an Admin.
    AddBack { account: AccountId },
    // Nobody else may have it. One of the people named used it, or this account did, maybe on another computer. The
    // Owner deletes the vault only once those apps refused the key too.
    DeleteOnceRefused,
    // Nobody else may have it, and nobody saw the people named use it. The Owner deletes the vault if their apps refuse it,
    // and so do this account's other computers.
    Delete,
}

// What comes next for a key this account can't take, or that someone new might not (0163), as far as this device can
// tell: it reads who holds the key, and not what another device's own person still has to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultKeyEnd {
    // The app of any of these changes the key in a later pass, or asks its own person first.
    Opens {
        people: Vec<AccountId>,
    },
    // The key hangs on `account`, whose keys changed or whose words didn't match here. This person settles that, or
    // takes them out when their words never match. The Owner can't be taken out: see 0163.
    SettleAlert {
        account: AccountId,
    },
    // This device changes the key once this person confirmed these, who may hold it already.
    ConfirmFirst {
        people: Vec<AccountId>,
    },
    // The Owner has no keys. They set them up, then one of `by`, who hold the key and may confirm, confirms them.
    OwnerSetsUpKeys {
        owner: AccountId,
        by: Vec<AccountId>,
    },
    // One of `by`, who hold the key and may confirm, confirms `account`.
    Confirm {
        account: AccountId,
        by: Vec<AccountId>,
    },
    // Only people who may not confirm or sign hold the key: the Owner makes one of them an Admin.
    MakeAdmin {
        people: Vec<AccountId>,
        otherwise: VaultKeyElse,
    },
    // The Owner compares words with this person, who signed the key, and takes it. Then their app changes it for
    // everyone.
    Compare {
        with: AccountId,
    },
    // Nobody in the vault signed the key. The app of one of these, who hold it, signs the next one in a later pass, and
    // then the Owner compares words with them. This account alone means another computer of theirs.
    HolderSigns {
        people: Vec<AccountId>,
        otherwise: VaultKeyElse,
    },
    // Nobody in the vault can go on. The Owner adds this person back as an Admin, or deletes the vault once that account
    // is gone.
    AddBack {
        account: AccountId,
    },
    // Nobody the Owner could add back has it either, so only deleting the vault is left.
    KeyLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultKeyWait {
    // The next pass sends it.
    Pass,
    // This person compares the Owner's six words.
    CompareOwner { owner: AccountId },
    // The Owner's key changed: this person compares the new words.
    OwnerKeysChanged { owner: AccountId },
    // The Owner's words or keys didn't match on one of this account's devices.
    OwnerWordsDiffer { owner: AccountId },
    // The vault hasn't got the Owner's newest certificate. The server or the Owner's app brings it.
    OwnerKeys { owner: AccountId },
    // The server names no Owner, or the app showed one with no name and email. `request_vault_key` with their name goes on.
    OwnerUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppedDevice {
    pub account: AccountId,
    pub device: DeviceRowId,
    pub version: Version,
    // This account held that version, so its rotation confirms the device again; the app offers it only then.
    pub can_reconfirm: bool,
    // This account already did, under the keys it has now, so once more changes nothing. A device that stays stopped
    // after it synced refuses those keys, and takes new ones: this account replaces its recovery key (0051, Restore).
    pub confirmed_again: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberKeys {
    pub account: AccountId,
    pub role: Role,
    pub status: MemberKeyStatus,
    // It holds the current version under no alert, whatever else `status` says: a rotation keeps it, or waits for it.
    pub holder: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemberKeyStatus {
    // "Waiting for this person to set up their keys."
    NoKeys,
    // "Waiting for confirmation."
    AwaitingConfirmation,
    Holder,
    // A key-change alert: nothing is wrapped to it until re-confirmed.
    Alert,
    // Its words didn't match, here or on the device that approved this one, or the two devices pinned other keys for
    // it. No other keys are on offer: the person compares the pinned ones again (0163).
    WordsDiffer,
    // Its newest certificate is of a suite this build does not know (0051, Key suites).
    UpdateNeeded,
}

// A team scope as one scopes body gives it. A device decides on the roster only after its pull of that team is caught
// up, and a roster it could not read is no evidence that a member left (0051, `members`; What cannot go back).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    pub members: Vec<TeamMember>,
    pub role: Option<Role>,
    pub rotation_due: bool,
    // The stop reports, which the server serves to owners and admins only (0051, A stopped device).
    pub stopped: Vec<StopReport>,
    caught_up: bool,
    writable: bool,
    // The epoch of the body it came from, the last of the scope's lineage (0051, Epochs). A roster decides nothing
    // in another epoch than the one the device synced the team in.
    epoch: Option<EpochId>,
    // The vault the roster is of, None for a team's first one.
    vault: Option<VaultMaker>,
}

// Who made a vault, as the server lists its vaults (0163). The server can name anyone; what counts is that person's
// pinned key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VaultMaker {
    #[default]
    Unread,
    // The account is deleted, or the answer names nobody.
    Gone,
    Account(AccountId),
}

impl Roster {
    // `pull` is the catch-up of this team's pull that followed this body. None, or one of another scope, leaves the
    // roster undecided, whatever a stored flag says.
    pub fn of(scope: &ScopeInfo, pull: Option<CaughtUp>) -> Self {
        Self {
            members: scope.members.clone(),
            role: scope.role,
            rotation_due: scope.rotation_due,
            stopped: scope.stopped.clone(),
            caught_up: pull.is_some_and(|pull| pull.scope == scope.scope),
            writable: scope.writable,
            epoch: scope.epochs.last().map(|epoch| epoch.id),
            vault: scope.is_vault().then(VaultMaker::default),
        }
    }

    pub fn made_by(mut self, maker: VaultMaker) -> Self {
        self.vault = self.vault.map(|_| maker);
        self
    }

    pub fn vault(&self) -> Option<VaultMaker> {
        self.vault
    }

    pub fn owner(&self) -> Option<AccountId> {
        self.members
            .iter()
            .find(|member| member.role == Role::Owner)
            .map(|member| member.account)
    }

    // The maker while they manage the vault: one who left, was taken out or got another role founds nothing (0163).
    pub fn creator(&self) -> Option<&TeamMember> {
        let Some(VaultMaker::Account(maker)) = self.vault else {
            return None;
        };
        self.members
            .iter()
            .find(|member| member.account == maker && member.role.manages_keys())
    }

    pub fn caught_up(&self) -> bool {
        self.caught_up
    }

    pub fn writable(&self) -> bool {
        self.writable
    }

    pub fn epoch(&self) -> Option<EpochId> {
        self.epoch
    }
}

// A pull page with no records for one scope: the only thing that lets a roster be decided on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaughtUp {
    scope: ScopeName,
}

impl CaughtUp {
    pub fn from_page(scope: ScopeName, page: &PulledPage) -> Option<Self> {
        (page.caught_up && page.records.is_empty()).then_some(Self { scope })
    }
}

// One change set as one push: only its own key objects, applied whole or not at all, in the epoch the push-back planned
// it for, which its push names.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyChangeSet {
    pub scope: ScopeName,
    pub epoch: EpochId,
    pub changes: Vec<Change>,
    pub proof: DpopKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushBackVerdict {
    Continue,
    // The scope stops until what it waits for is back.
    Wait { scope: ScopeName },
    Ended { scope: ScopeName },
    // The account's own objects were refused: its devices lock.
    AccountEnded,
    // An account set was refused only for kept devices whose rows released them after the plan: nothing applied, and
    // the push-back is planned again without them.
    Replan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StopAction {
    Report { team: TeamId, version: Version },
    Withdraw { team: TeamId },
}

impl StopAction {
    pub const fn pending_flow(self) -> Option<PendingFlow> {
        match self {
            Self::Report { .. } => None,
            Self::Withdraw { team } => Some(PendingFlow::StopWithdrawal { team }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Unfilled;

    impl AccountFlows for Unfilled {}
    impl ApprovalFlows for Unfilled {}
    impl DeviceFlows for Unfilled {}
    impl ResetFlows for Unfilled {}
    impl TeamFlows for Unfilled {}
    impl RestoreFlows for Unfilled {}
    impl StopFlows for Unfilled {}

    fn takes_flows(flows: &impl KeyFlows) -> &impl KeyFlows {
        flows
    }

    #[tokio::test]
    async fn an_unfilled_flow_answers_unimplemented_with_its_name() {
        let flows = takes_flows(&Unfilled);

        let genesis = flows.begin_genesis().await;
        let push_back = flows.push_back(EpochId(Uuid::nil())).await;

        assert_eq!(genesis.unwrap_err(), SyncError::unimplemented("keys.begin_genesis"));
        assert_eq!(push_back.unwrap_err().code(), "sync.unimplemented");
    }
}
