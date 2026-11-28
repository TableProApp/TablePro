// Sign Out (0056, Account flows; 0051, Sign Out): the revoke for this row when online, under each DSK the row may
// hold, the one in force and the one an approval in flight brings, and under the DSK of a reset it proposed, so the
// row holds no key device and that reset ends. Then every key item and the key tables go. Nothing rotates (D7). What
// it erases is written down first, so a Sign Out cut off finishes at the next call.

use std::collections::BTreeSet;
use std::sync::Arc;

use tablepro_keys::encoding::{ResetId, Version};
use tablepro_keys::keys::Ed25519Seed;
use tablepro_keys::record_id::{KeyKind, KeyRecordId};

use super::KeyService;
use super::account::SigningOut;
use crate::api::device_store::DeviceStoreError;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::SignOutOutcome;
use crate::api::state::{PendingFlow, Row, RowRange, ScopeRow, Table};
use crate::api::transport::{DpopKey, TransportError};

impl KeyService {
    pub(crate) async fn erase_on_sign_out(&self) -> Result<SignOutOutcome, SyncError> {
        let _serial = self.serialized().await;
        match self.record_sign_out().await? {
            Some(signing_out) => self.finish_signing_out(&signing_out).await,
            None => Ok(SignOutOutcome::Revoked),
        }
    }

    // The keys of a row the server replaced, as a sign-in on the account's new row finds them (0081): Sign Out's
    // erase with no revoke, since that sign-in proves only its own row. A cut-off run finishes the same way.
    pub async fn erase_replaced_row(&self) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        match self.record_sign_out().await? {
            Some(signing_out) => self.erase_signed_out(&signing_out).await,
            None => Ok(()),
        }
    }

    // What the erase takes, written down before anything goes. None for a device with no store, which holds no keys;
    // one whose store is only away this session still holds them there, and is not told they are gone.
    async fn record_sign_out(&self) -> Result<Option<SigningOut>, SyncError> {
        match self.signing_out().await {
            Ok(Some(signing_out)) => Ok(Some(signing_out)),
            Ok(None) => {
                let signing_out = self.what_sign_out_erases().await?;
                self.start_signing_out(&signing_out).await?;
                Ok(Some(signing_out))
            }
            Err(SyncError::DeviceStore(DeviceStoreError::Unavailable { detail })) => {
                if self.holds_key_state().await? {
                    return Err(DeviceStoreError::Unavailable { detail }.into());
                }
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    // A Sign Out a crash cut off finishes before anything else reads the device's keys.
    pub(crate) async fn finish_cut_off_sign_out(&self) -> Result<(), SyncError> {
        match self.signing_out().await {
            Ok(Some(signing_out)) => {
                self.finish_signing_out(&signing_out).await?;
            }
            Ok(None) | Err(SyncError::DeviceStore(DeviceStoreError::Unavailable { .. })) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    async fn what_sign_out_erases(&self) -> Result<SigningOut, SyncError> {
        let keys = self.device_keys().await?;
        let mut txn = self.begin().await?;
        let resets: Vec<ResetId> = txn
            .scan(&RowRange::Table(Table::KeyPending))
            .await?
            .iter()
            .filter_map(|row| match row {
                Row::KeyPending(pending) => match pending.flow {
                    PendingFlow::ResetProposal { reset } => Some(reset),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        Ok(SigningOut { keys, resets })
    }

    // The `av`s whose account keys this device may hold: each from 1 to its own pin's, each own certificate the key
    // tables hold, applied or a candidate, and the one after each, since a rotation stores its new keys before it holds
    // its candidate. Every `av` up to the pin's counts, since older keys stay while a scope key is wrapped to them and a
    // file repaired from its checkpoint keeps the pin but no certificate (0081). The pin's `av` is one the device
    // verified; an `av` a held object names, which someone may have planted, costs one delete, never a count up to
    // it. The key tables go only after the erasing, so a Sign Out cut off reads the same ones again.
    async fn account_key_avs(&self) -> Result<BTreeSet<Version>, SyncError> {
        let mut txn = self.begin().await?;
        let mut named = BTreeSet::from([Version::FIRST]);
        if let Some(pin) = self.pin(txn.as_mut(), self.account()).await? {
            for av in 1..=pin.av.get() {
                named.insert(Version::new(av)?);
            }
        }
        for held in self
            .held_objects(txn.as_mut(), ScopeName::Personal, KeyKind::Account)
            .await?
        {
            if let KeyRecordId::Account { account, av } = held.object.id
                && account == self.account()
            {
                named.insert(av);
            }
        }
        let after: Vec<Version> = named.iter().filter_map(|av| av.next().ok()).collect();
        named.extend(after);
        Ok(named)
    }

    async fn finish_signing_out(&self, signing_out: &SigningOut) -> Result<SignOutOutcome, SyncError> {
        let outcome = self.revoke_signed_out(signing_out).await?;
        self.erase_signed_out(signing_out).await?;
        Ok(outcome)
    }

    async fn revoke_signed_out(&self, signing_out: &SigningOut) -> Result<SignOutOutcome, SyncError> {
        let mut proofs: Vec<Ed25519Seed> = Vec::new();
        let mut held = [&signing_out.keys.current, &signing_out.keys.pending]
            .into_iter()
            .flatten()
            .map(|device| device.dsk.clone())
            .collect::<Vec<_>>();
        for reset in &signing_out.resets {
            if let Some(keys) = self.load_reset_keys(*reset).await? {
                held.push(keys.device.dsk.clone());
            }
        }
        for dsk in held {
            let public = dsk.public()?;
            let mut sent = false;
            for proof in &proofs {
                sent |= proof.public()? == public;
            }
            if !sent {
                proofs.push(dsk);
            }
        }
        let mut outcome = SignOutOutcome::Revoked;
        for dsk in proofs {
            match self.transport().revoke_key_device(DpopKey(Arc::new(dsk))).await {
                Ok(()) | Err(TransportError::DeviceRemoved) => {}
                Err(_) => {
                    outcome = SignOutOutcome::ErasedOffline;
                    break;
                }
            }
        }
        Ok(outcome)
    }

    async fn erase_signed_out(&self, signing_out: &SigningOut) -> Result<(), SyncError> {
        for av in self.account_key_avs().await? {
            self.erase_account_keys(av).await?;
        }
        for reset in &signing_out.resets {
            self.erase_reset_keys(*reset).await?;
        }
        self.clear_key_state().await?;
        // Last, since it holds the record of what this Sign Out erases.
        self.erase_device_keys().await?;
        Ok(())
    }

    async fn holds_key_state(&self) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        for table in Table::KEY {
            if !txn.scan(&RowRange::Table(table)).await?.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn clear_key_state(&self) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        txn.clear_key_tables().await?;
        // The device joins again as a new one does, so the next pull of every scope, a team's included, starts from
        // a snapshot that serves the key objects the tables no longer hold.
        for row in txn.scan(&RowRange::Table(Table::Scopes)).await? {
            if let Row::Scope(row) = row {
                txn.put(Row::Scope(ScopeRow {
                    cursor: None,
                    key_version: None,
                    caught_up: false,
                    ..row
                }))
                .await?;
            }
        }
        txn.commit().await?;
        self.drafts().clear();
        self.clear_notices();
        Ok(())
    }
}
