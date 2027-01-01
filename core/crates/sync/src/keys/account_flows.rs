// `AccountFlows` (0056, Keys, The recovery key, Pins, Genesis, Sign Out, Replace, Envelopes and history, Rollback).

use std::sync::Arc;

use async_trait::async_trait;
use secrecy::SecretString;
use serde_json::Value;
use tablepro_keys::encoding::{AccountId, HistoryId, KeyDeviceId, Version};
use tablepro_keys::envelope::EnvelopeId;
use tablepro_keys::keys::Ed25519Public;

use super::KeyService;
use crate::api::device_store::DeviceStoreError;
use crate::api::error::SyncError;
use crate::api::key_flows::{
    Acceptance, AccountFlows, DraftId, Fingerprint, FinishOutcome, GenesisOutcome, KeyApplied, KeyArrival, KeyChange,
    KeyNotice, KeyState, NoticeId, OpenedEnvelope, OpenedRecords, RecordIds, RecordToOpen, RecordToSeal,
    RecoveryKeyDraft, RotationDraft, ScannedCode, SealedOut, ShownAs, SignOutOutcome, TypedBack,
};
use crate::api::scopes::SignInMethod;
use crate::api::transport::DpopKey;

#[async_trait]
impl AccountFlows for KeyService {
    async fn key_state(&self) -> Result<KeyState, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let mut txn = self.begin().await?;
        self.state_of_keys(txn.as_mut()).await
    }

    fn saw_personal_scope(&self, listed: bool, served_to: Option<SignInMethod>) {
        self.personal_unlisted
            .store(!listed, std::sync::atomic::Ordering::SeqCst);
        self.license_key_sign_in.store(
            served_to == Some(SignInMethod::LicenseKey),
            std::sync::atomic::Ordering::SeqCst,
        );
    }

    fn license_key_sign_in(&self) -> bool {
        self.served_license_key()
    }

    async fn begin_genesis(&self) -> Result<RecoveryKeyDraft, SyncError> {
        self.start_genesis().await
    }

    async fn finish_genesis(&self, draft: DraftId, typed: TypedBack) -> Result<GenesisOutcome, SyncError> {
        self.complete_genesis(draft, &typed).await
    }

    async fn resume_genesis(&self) -> Result<(), SyncError> {
        self.send_queued_genesis().await
    }

    async fn settle_held(&self) -> Result<(), SyncError> {
        self.settle_held_account().await
    }

    async fn sign_out(&self) -> Result<SignOutOutcome, SyncError> {
        self.erase_on_sign_out().await
    }

    async fn begin_replace(&self, recovery_key: SecretString) -> Result<RotationDraft, SyncError> {
        self.start_replace(&recovery_key).await
    }

    async fn finish_replace(
        &self,
        draft: DraftId,
        typed: TypedBack,
        keep: Vec<KeyDeviceId>,
    ) -> Result<FinishOutcome, SyncError> {
        self.complete_replace(draft, &typed, &keep).await
    }

    async fn own_fingerprint(&self) -> Result<Fingerprint, SyncError> {
        self.fingerprint_of_account(self.account()).await
    }

    async fn fingerprint(&self, account: AccountId) -> Result<Fingerprint, SyncError> {
        self.fingerprint_of_account(account).await
    }

    async fn compared_names(&self) -> Result<Vec<(AccountId, ShownAs)>, SyncError> {
        self.names_compared().await
    }

    async fn compare_qr(&self, account: AccountId, text: String, shown_as: ShownAs) -> Result<ScannedCode, SyncError> {
        self.compare_scanned(account, &text, shown_as).await
    }

    async fn account_words_differ(&self, account: AccountId, shown: Ed25519Public) -> Result<(), SyncError> {
        self.compare_shown(account, shown, None).await
    }

    async fn words_compared(
        &self,
        account: AccountId,
        shown: Ed25519Public,
        shown_as: ShownAs,
    ) -> Result<(), SyncError> {
        self.compare_shown(account, shown, Some(shown_as)).await
    }

    async fn key_change(&self, account: AccountId) -> Result<Option<KeyChange>, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let mut txn = self.begin().await?;
        self.open_key_change(txn.as_mut(), account).await
    }

    async fn accept_key_change(
        &self,
        account: AccountId,
        offered: Ed25519Public,
        how: Acceptance,
        shown_as: ShownAs,
    ) -> Result<(), SyncError> {
        self.reconfirm(account, offered, how, shown_as).await
    }

    async fn notices(&self) -> Result<Vec<KeyNotice>, SyncError> {
        Ok(self.held_notices())
    }

    async fn dismiss_notice(&self, notice: NoticeId) -> Result<(), SyncError> {
        if self.dismiss(notice) {
            Ok(())
        } else {
            Err(SyncError::Unknown { what: "notice" })
        }
    }

    async fn apply_account_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        self.apply_personal_arrival(&arrival).await
    }

    async fn seal_personal_envelope(
        &self,
        envelope: EnvelopeId,
        secret: SecretString,
        dest: Value,
    ) -> Result<Value, SyncError> {
        self.seal_personal(&envelope, &secret, &dest).await
    }

    async fn open_personal_envelope(
        &self,
        envelope: EnvelopeId,
        fields: Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        self.open_personal(&envelope, &fields, in_force).await
    }

    async fn personal_envelope_version(&self) -> Result<Option<Version>, SyncError> {
        self.personal_writing_version().await
    }

    async fn record_ids(&self) -> Result<Option<RecordIds>, SyncError> {
        KeyService::record_ids(self).await
    }

    async fn seal_personal_records(
        &self,
        kv: Version,
        records: Vec<RecordToSeal>,
    ) -> Result<Vec<SealedOut>, SyncError> {
        self.seal_records(kv, records).await
    }

    async fn open_personal_records(&self, records: Vec<RecordToOpen>) -> Result<OpenedRecords, SyncError> {
        self.open_records(records).await
    }

    async fn seal_history_entry(&self, entry: HistoryId, plaintext: Value) -> Result<Value, SyncError> {
        self.seal_history(entry, &plaintext).await
    }

    async fn open_history_entry(&self, entry: HistoryId, fields: Value) -> Result<Value, SyncError> {
        self.open_history(entry, &fields).await
    }

    // The device keys are made on the first call, since a device proves even its first pull and its genesis or first
    // request certifies them (0056, Approving a device, step 1). A Sign Out a crash cut off finishes first, as before
    // any other read of the keys. With no device store there is no key to prove with, and only team plaintext syncs.
    async fn dpop_key(&self) -> Result<Option<DpopKey>, SyncError> {
        let _serial = self.serialized().await;
        let made = match self.finish_cut_off_sign_out().await {
            Ok(()) => self.ensure_device_keys().await,
            Err(error) => Err(error),
        };
        match made {
            Ok(device) => Ok(Some(DpopKey(Arc::new(device.dsk)))),
            Err(SyncError::DeviceStore(DeviceStoreError::Unavailable { .. })) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn rebuilding(&self) -> bool {
        self.is_rebuilding()
    }
}
