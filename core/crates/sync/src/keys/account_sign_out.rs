// Sign Out (0056, Account flows; 0051, Sign Out): the revoke for this row when online, under each DSK the row may
// hold, the one in force and the one an approval in flight brings, and under the DSK of a reset it proposed, so the
// row holds no key device and that reset ends. Then every key item and the key tables go. Nothing rotates (D7). What
// it erases is written down first, so a Sign Out cut off finishes at the next call.

use std::sync::Arc;

use tablepro_keys::encoding::ResetId;
use tablepro_keys::keys::Ed25519Seed;

use super::KeyService;
use super::account::SigningOut;
use super::newer_suite::forget_held_keys;
use crate::api::device_store::{DeviceItem, DeviceStoreError};
use crate::api::error::SyncError;
use crate::api::key_flows::SignOutOutcome;
use crate::api::state::{KeyPendingRow, PendingFlow, Row, RowRange, ScopeRow, Table};
use crate::api::transport::{DpopKey, TransportError};

impl KeyService {
    pub(crate) async fn erase_on_sign_out(&self) -> Result<SignOutOutcome, SyncError> {
        let _serial = self.serialized().await;
        match self.record_sign_out(true).await? {
            Some(signing_out) => self.finish_signing_out(&signing_out).await,
            None => Ok(SignOutOutcome::Revoked),
        }
    }

    // The keys of a row the server replaced, as a sign-in on the account's new row finds them (0081): Sign Out's
    // erase with no revoke, since that sign-in proves only its own row. A cut-off run finishes the same way.
    pub async fn erase_replaced_row(&self) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        match self.record_sign_out(false).await? {
            Some(signing_out) => self.erase_signed_out(&signing_out).await,
            None => Ok(()),
        }
    }

    // What the erase takes, written down before anything goes. None for a device with no store, which holds no keys;
    // one whose store is only away this session still holds them there, and is not told they are gone. `by_person` takes
    // the live draft key too: the app asked about typing that never went out before it called (0164).
    async fn record_sign_out(&self, by_person: bool) -> Result<Option<SigningOut>, SyncError> {
        match self.signing_out().await {
            Ok(Some(mut signing_out)) => {
                if by_person && !signing_out.drafts && self.holds_draft_key().await? {
                    signing_out.drafts = true;
                    self.start_signing_out(&signing_out).await?;
                }
                Ok(Some(signing_out))
            }
            Ok(None) => {
                let mut signing_out = self.what_sign_out_erases().await?;
                signing_out.drafts = by_person && self.holds_draft_key().await?;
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

    // The resets `key_pending` names, and any whose keys the store lists without one: a file put back from an older
    // copy lost its row, and its DSK still proves the revoke that ends it (0087).
    async fn what_sign_out_erases(&self) -> Result<SigningOut, SyncError> {
        let keys = self.device_keys().await?;
        let mut txn = self.begin().await?;
        let mut resets: Vec<ResetId> = txn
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
        drop(txn);
        for item in self.account_items().await? {
            if let DeviceItem::ResetKeys { reset, .. } = item
                && !resets.contains(&reset)
            {
                resets.push(reset);
            }
        }
        Ok(SigningOut {
            keys,
            resets,
            drafts: false,
        })
    }

    async fn holds_draft_key(&self) -> Result<bool, SyncError> {
        let items = self.account_items().await?;
        Ok(items.iter().any(|item| matches!(item, DeviceItem::LiveDraftKey { .. })))
    }

    // The key items the store lists for this origin and account. It lists them by their names, so it finds keys no
    // key table names any more: an `av` above the pin a repaired file kept, a reset whose row it lost (0087).
    async fn account_items(&self) -> Result<Vec<DeviceItem>, SyncError> {
        let items = self.device_store().account_items(self.origin(), self.account()).await?;
        Ok(items
            .into_iter()
            .filter(|item| item.owner() == Some((self.origin(), self.account())))
            .collect())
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

    // Every account key and reset key the store lists for the account goes, whatever the key tables still name; the
    // device keys of another row of the account are that row's to erase. The key tables go only after the erasing, so
    // a Sign Out cut off finds the same ones again.
    async fn erase_signed_out(&self, signing_out: &SigningOut) -> Result<(), SyncError> {
        for item in self.account_items().await? {
            match item {
                DeviceItem::AccountKeys { av, .. } => self.erase_account_keys(av).await?,
                DeviceItem::ResetKeys { reset, .. } => self.erase_reset_keys(reset).await?,
                DeviceItem::LiveDraftKey { .. } if signing_out.drafts => self.device_store().delete(item).await?,
                DeviceItem::DeviceKeys { .. }
                | DeviceItem::LiveDraftKey { .. }
                | DeviceItem::StateMacKey { .. }
                | DeviceItem::AnchorRoot { .. }
                | DeviceItem::AnchorCheckpoint { .. } => {}
            }
        }
        for reset in &signing_out.resets {
            self.erase_reset_keys(*reset).await?;
        }
        self.clear_key_state().await?;
        // Last, since it holds the record of what this Sign Out erases.
        self.erase_device_keys().await?;
        Ok(())
    }

    // Team steps a Sign Out kept name no key.
    async fn holds_key_state(&self) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        for table in Table::KEY {
            let held = txn.scan(&RowRange::Table(table)).await?.into_iter().any(|row| {
                !matches!(
                    row,
                    Row::KeyPending(KeyPendingRow {
                        flow: PendingFlow::OwedTeamSteps { .. },
                        ..
                    })
                )
            });
            if held {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // What the account's rotations still owe their teams outlives the keys: the members a removal marked and the
    // teams the account held, which the next device approved on this file rotates (0100). Nothing else of a flow stays.
    async fn clear_key_state(&self) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        let owed = self.owed_team_steps(txn.as_mut()).await?;
        txn.clear_key_tables().await?;
        forget_held_keys(txn.as_mut(), |_| true).await?;
        for row in owed {
            txn.put(Row::KeyPending(row)).await?;
        }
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
