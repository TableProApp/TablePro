// Fingerprints, the QR comparison and key-change alerts (0056, Pins): an alert stays open until the person compares
// or accepts on this device, bound to the IK they were shown.

use tablepro_keys::body::KeyBody;
use tablepro_keys::cert::AccountCertificate;
use tablepro_keys::encoding::AccountId;
use tablepro_keys::fingerprint::{fingerprint, parse_qr};
use tablepro_keys::keys::Ed25519Public;
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::trust::{PinHow, Replaced};

use super::KeyService;
use super::pins::seen_replaced;
use crate::api::error::SyncError;
use crate::api::key_flows::{Acceptance, Fingerprint, KeyChange, KeyNoticeKind, ScannedCode, ShownAs};
use crate::api::state::{ComparedNameRow, KeyPinRow, Row, RowKey, RowRange, StateTxn, Table};

impl KeyService {
    pub(crate) async fn fingerprint_of_account(&self, account: AccountId) -> Result<Fingerprint, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let mut txn = self.begin().await?;
        let pin = self
            .pin(txn.as_mut(), account)
            .await?
            .ok_or(SyncError::Unknown { what: "pin" })?;
        Ok(Fingerprint {
            compared_as: compared_name(txn.as_mut(), account).await?,
            ..self.fingerprint_of(account, &pin.ik)?
        })
    }

    pub(crate) async fn names_compared(&self) -> Result<Vec<(AccountId, ShownAs)>, SyncError> {
        let _serial = self.serialized().await;
        let rows = self.begin().await?.scan(&RowRange::Table(Table::ComparedNames)).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row {
                Row::ComparedName(row) => Some((row.account, row.shown)),
                _ => None,
            })
            .collect())
    }

    // Whether a comparison of the account stands on this device, but not for what the app shows it as now.
    pub(crate) async fn compared_under_another_name(
        &self,
        txn: &mut dyn StateTxn,
        account: AccountId,
        shown_as: &ShownAs,
    ) -> Result<bool, SyncError> {
        let compared = (self.pin(txn, account).await?).is_some_and(|pin| pin.how == PinHow::Compared);
        Ok(compared
            && !compared_name(txn, account)
                .await?
                .is_some_and(|name| name.same_person(shown_as)))
    }

    // A scanned `TPF1:` code against the pinned IK, with the answer kept as words read aloud are. A code of someone else
    // is no answer: the person pointed the camera at the wrong screen.
    pub(crate) async fn compare_scanned(
        &self,
        account: AccountId,
        text: &str,
        shown_as: ShownAs,
    ) -> Result<ScannedCode, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let mut txn = self.begin().await?;
        let pin = self
            .pin(txn.as_mut(), account)
            .await?
            .ok_or(SyncError::Unknown { what: "pin" })?;
        let scanned = parse_qr(text)?;
        if scanned == fingerprint(self.origin(), account, &pin.ik)? {
            if account == self.account() {
                return Ok(ScannedCode::Matches);
            }
            if seen_replaced(&pin.replaced, &pin.ik) {
                return Err(SyncError::Unknown { what: "code shown" });
            }
            if !pin.alert || self.offered_certificate(txn.as_mut(), &pin).await?.is_none() {
                self.trust_compared(txn, pin, shown_as).await?;
            }
            return Ok(ScannedCode::Matches);
        }
        if let Some(owner) = self.owner_of_code(txn.as_mut(), account, &scanned).await? {
            return Ok(if owner == self.account() {
                ScannedCode::Own
            } else {
                ScannedCode::Someone(owner)
            });
        }
        if account != self.account() {
            self.distrust(txn, pin).await?;
        }
        Ok(ScannedCode::Differs)
    }

    // A fingerprint covers its account, so a code names one account and no other. Whether that account is the person its
    // name says is what the server claims.
    async fn owner_of_code(
        &self,
        txn: &mut dyn StateTxn,
        account: AccountId,
        scanned: &[u8; 32],
    ) -> Result<Option<AccountId>, SyncError> {
        for row in txn.scan(&RowRange::Table(Table::KeyPins)).await? {
            if let Row::KeyPin(pin) = row
                && pin.account != account
                && fingerprint(self.origin(), pin.account, &pin.ik)? == *scanned
            {
                return Ok(Some(pin.account));
            }
        }
        Ok(None)
    }

    pub(crate) async fn compare_shown(
        &self,
        account: AccountId,
        shown: Ed25519Public,
        matched: Option<ShownAs>,
    ) -> Result<(), SyncError> {
        if account == self.account() {
            return Err(SyncError::NotAllowed {
                what: "compare this device's own account with itself",
            });
        }
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let mut txn = self.begin().await?;
        let pin = self
            .pin(txn.as_mut(), account)
            .await?
            .filter(|pin| pin.ik == shown)
            .ok_or(SyncError::Unknown { what: "words shown" })?;
        let Some(shown_as) = matched else {
            return self.distrust(txn, pin).await;
        };
        // A merge can leave a retired IK pinned, which no comparison brings back. While other keys are offered, the person
        // answers those (`reconfirm`).
        if seen_replaced(&pin.replaced, &pin.ik)
            || pin.alert && self.offered_certificate(txn.as_mut(), &pin).await?.is_some()
        {
            return Err(SyncError::Unknown { what: "words shown" });
        }
        self.trust_compared(txn, pin, shown_as).await
    }

    // The pinned IK isn't the person's. An alert with no other keys on offer says so, which older apps honor too: they
    // wrap nothing to the account. An endorsed replace keeps it, as whoever holds this IK signs that (0056, Pins).
    async fn distrust(&self, mut txn: Box<dyn StateTxn>, pin: KeyPinRow) -> Result<(), SyncError> {
        txn.delete(&RowKey::ComparedName(pin.account)).await?;
        txn.put(Row::KeyPin(KeyPinRow {
            how: PinHow::FirstUse,
            alert: true,
            ..pin
        }))
        .await?;
        txn.commit().await?;
        Ok(())
    }

    async fn trust_compared(
        &self,
        mut txn: Box<dyn StateTxn>,
        pin: KeyPinRow,
        shown_as: ShownAs,
    ) -> Result<(), SyncError> {
        let account = pin.account;
        txn.put(Row::ComparedName(ComparedNameRow {
            account,
            shown: shown_as,
        }))
        .await?;
        let waited = pin.alert;
        txn.put(Row::KeyPin(KeyPinRow {
            how: PinHow::Compared,
            alert: false,
            ..pin
        }))
        .await?;
        if waited {
            self.judge_after_alert(txn).await?;
            self.dismiss_keys_changed(account);
            return Ok(());
        }
        txn.commit().await?;
        Ok(())
    }

    // What the account signed waited for the alert to end, a restart of a team included: each team is judged again in
    // the same commit, not only once its next object arrives. A stale file judges its teams when its rebuild ends.
    pub(crate) async fn judge_after_alert(&self, mut txn: Box<dyn StateTxn>) -> Result<(), SyncError> {
        let mut judged = Vec::new();
        if !self.is_rebuilding() {
            for team in super::key_teams(txn.as_mut()).await? {
                judged.push(self.judge_team(txn.as_mut(), team).await?);
            }
        }
        txn.commit().await?;
        for judged in &judged {
            self.tell_judged(judged).await?;
        }
        Ok(())
    }

    // An alert with nothing on offer to answer: the words didn't match here or on the approver, or the two devices
    // pinned other keys for the account. The person compares the pinned ones again.
    pub(crate) async fn words_differed(&self, txn: &mut dyn StateTxn, account: AccountId) -> Result<bool, SyncError> {
        Ok(match self.pin(txn, account).await? {
            // A merge can leave a retired IK pinned under an alert, which no comparison ends.
            Some(pin) if pin.alert && !seen_replaced(&pin.replaced, &pin.ik) => {
                self.offered_certificate(txn, &pin).await?.is_none()
            }
            _ => false,
        })
    }

    pub(crate) async fn open_key_change(
        &self,
        txn: &mut dyn StateTxn,
        account: AccountId,
    ) -> Result<Option<KeyChange>, SyncError> {
        let Some(pin) = self.pin(txn, account).await? else {
            return Ok(None);
        };
        if !pin.alert {
            return Ok(None);
        }
        let Some(offered) = self.offered_certificate(txn, &pin).await? else {
            return Ok(None);
        };
        Ok(Some(KeyChange {
            account,
            pinned: Fingerprint {
                compared_as: compared_name(txn, account).await?,
                ..self.fingerprint_of(account, &pin.ik)?
            },
            offered: self.fingerprint_of(account, &offered.ik)?,
            offered_ik: offered.ik,
        }))
    }

    // Re-confirming after an alert. Accepting without comparing is recorded as `first_use`. The IK it replaces joins the
    // replaced list, so the server cannot offer it as the newest again, and objects signed under it still verify.
    pub(crate) async fn reconfirm(
        &self,
        account: AccountId,
        offered: Ed25519Public,
        how: Acceptance,
        shown_as: ShownAs,
    ) -> Result<(), SyncError> {
        if account == self.account() {
            return Err(SyncError::NotAllowed {
                what: "accept a new identity of this device's own account; another device approves it",
            });
        }
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let mut txn = self.begin().await?;
        let pin = self
            .pin(txn.as_mut(), account)
            .await?
            .filter(|pin| pin.alert)
            .ok_or(SyncError::Unknown { what: "key change" })?;
        let certificate = self
            .offered_certificate(txn.as_mut(), &pin)
            .await?
            .filter(|certificate| certificate.ik == offered)
            .ok_or(SyncError::Unknown { what: "key change" })?;
        // No replace certificate retired the old IK, so its point is the first `av` past what this device pinned under
        // it: nothing the old IK signed after that verifies (0066, Replace points; orchestrator ruling).
        let mut replaced = pin.replaced;
        if !seen_replaced(&replaced, &pin.ik) {
            replaced.push(Replaced {
                ik: pin.ik,
                av: pin.av.next()?,
            });
        }
        txn.put(Row::KeyPin(KeyPinRow {
            account,
            ik: certificate.ik,
            av: certificate.av,
            how: match how {
                Acceptance::Compared => PinHow::Compared,
                Acceptance::WithoutComparing => PinHow::FirstUse,
            },
            alert: false,
            replaced,
        }))
        .await?;
        match how {
            Acceptance::Compared => {
                txn.put(Row::ComparedName(ComparedNameRow {
                    account,
                    shown: shown_as,
                }))
                .await?;
            }
            Acceptance::WithoutComparing => txn.delete(&RowKey::ComparedName(account)).await?,
        }
        self.judge_after_alert(txn).await?;
        self.dismiss_keys_changed(account);
        Ok(())
    }

    pub(crate) fn dismiss_keys_changed(&self, account: AccountId) {
        for notice in self.held_notices() {
            if notice.kind == (KeyNoticeKind::KeysChanged { account }) {
                self.dismiss(notice.id);
            }
        }
    }

    // The newest certificate any scope holds for an account under an IK other than its pin's: what an alert offers.
    pub(crate) async fn offered_certificate(
        &self,
        txn: &mut dyn StateTxn,
        pin: &KeyPinRow,
    ) -> Result<Option<AccountCertificate>, SyncError> {
        let prefix = format!("{}/", pin.account.to_wire());
        let mut newest: Option<AccountCertificate> = None;
        for row in txn.scan(&RowRange::Table(Table::KeyObjects)).await? {
            let Row::KeyObject(row) = row else {
                continue;
            };
            if !matches!(row.kind.as_str(), "key.account" | "key.member") || !row.record_id.starts_with(&prefix) {
                continue;
            }
            let Ok(object) =
                tablepro_keys::body::KeyObject::parse(row.kind.as_str(), &row.record_id, row.fields.as_bytes())
            else {
                continue;
            };
            let certificate = match (&object.id, &object.body) {
                (
                    KeyRecordId::Account { av, .. } | KeyRecordId::Member { av, .. },
                    KeyBody::Account(body) | KeyBody::Member(body),
                ) => body.certificate(pin.account, *av),
                _ => continue,
            };
            let offered = certificate.av > pin.av
                && certificate.ik != pin.ik
                && !seen_replaced(&pin.replaced, &certificate.ik)
                && certificate.verify(self.origin()).is_ok();
            if offered && newest.as_ref().is_none_or(|held| held.av < certificate.av) {
                newest = Some(certificate);
            }
        }
        Ok(newest)
    }
}

async fn compared_name(txn: &mut dyn StateTxn, account: AccountId) -> Result<Option<ShownAs>, SyncError> {
    Ok(match txn.get(&RowKey::ComparedName(account)).await? {
        Some(Row::ComparedName(row)) => Some(row.shown),
        _ => None,
    })
}
