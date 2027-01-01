// `TeamFlows` (0056, Teams; 0051, Teams): members' certificates in the team, the holders of each team key version, who
// may sign the next one, confirmation, rotation and restart as change sets, `rotation_due`, the stop a catch-up it
// cannot verify leaves, team envelopes, and what the device decides on the `members` roster.

mod apply;
mod book;
mod build;
mod chain;
mod envelopes;
mod facts;
mod introduced;
mod live;
mod records;
mod restart;
mod roster;
mod secrets;
mod service_facts;
mod status;
#[cfg(test)]
mod tests;
mod unproven;
mod vault;
mod write;

use async_trait::async_trait;
use secrecy::SecretString;
use serde_json::Value;
use tablepro_keys::body::KeyObject;
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version};
use tablepro_keys::envelope::EnvelopeId;
use tablepro_keys::keys::Ed25519Public;
use tablepro_keys::record_id::{KeyKind, KeyRecordId};
use tablepro_keys::scope_key::{KeyRef, Start};

pub(crate) use self::apply::{RefusedRotation, TeamJudged};
use self::book::TeamBook;
use self::write::Confirmed;
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{
    HeldEnvelope, HeldRestart, HeldVaultKey, KeyApplied, KeyArrival, OpenedEnvelope, OpenedRecords, RecordToOpen,
    RecordToSeal, Roster, SealedOut, ShownAs, TeamFlows, TeamKeys, VaultKey, VaultKeyAt,
};
use crate::api::state::{
    KeyPendingRow, KeyVersionRow, KeyVersionState, PendingFlow, Row, RowKey, RowRange, ScopeRow, StateTxn,
    StoppedCause, Table,
};
use crate::api::team_library::TeamLibraryError;
use crate::keys::KeyService;

#[async_trait]
impl TeamFlows for KeyService {
    async fn team_keys(&self, team: TeamId) -> Result<TeamKeys, SyncError> {
        let _serial = self.serialized().await;
        self.team_status(team).await
    }

    async fn create_team_keys(&self, team: TeamId) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        self.create_team(team).await
    }

    async fn request_vault_key(&self, vault: TeamId, owner: Option<ShownAs>) -> Result<VaultKey, SyncError> {
        let _serial = self.serialized().await;
        self.request_key(vault, owner).await
    }

    async fn starts_vault_key(&self, vault: TeamId) -> Result<bool, SyncError> {
        let _serial = self.serialized().await;
        self.key_requested(vault).await
    }

    async fn wants_vault_maker(&self, vault: TeamId) -> Result<bool, SyncError> {
        let _serial = self.serialized().await;
        self.needs_maker(vault).await
    }

    async fn confirm_once_read(&self, vault: TeamId, account: AccountId, shown_as: ShownAs) -> Result<bool, SyncError> {
        let _serial = self.serialized().await;
        self.note_added(vault, account, &shown_as).await
    }

    async fn people_to_confirm(&self) -> Vec<(TeamId, AccountId)> {
        self.added().iter().copied().collect()
    }

    async fn confirm_no_more(&self, vault: TeamId, account: AccountId) {
        let _serial = self.serialized().await;
        self.added().remove(&(vault, account));
    }

    async fn rotate_without(&self, vault: TeamId, account: AccountId) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        self.rotate_after_removal(vault, account).await
    }

    async fn vault_key(&self, vault: TeamId) -> Result<Option<VaultKey>, SyncError> {
        let _serial = self.serialized().await;
        self.vault_status(vault).await
    }

    async fn publish_member_certificate(&self, team: TeamId) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        self.publish_certificates(team, false).await
    }

    async fn confirm_member(&self, team: TeamId, account: AccountId, shown_as: ShownAs) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        self.check_by_hand(team).await?;
        let mut txn = self.begin().await?;
        if self
            .compared_under_another_name(txn.as_mut(), account, &shown_as)
            .await?
        {
            return Err(SyncError::NameChanged);
        }
        drop(txn);
        let confirmed = self.confirm(team, account).await?;
        if confirmed == Confirmed::Stays {
            return Ok(());
        }
        let Err(error) = self.rotate(team, &self.owed_marks(team).await?).await else {
            return Ok(());
        };
        tracing::debug!(
            code = error.code(),
            "the rotation the last confirmation ended the wait for goes up again next pass"
        );
        self.hooks().pass_soon();
        if confirmed == Confirmed::Owed {
            Err(error)
        } else {
            Ok(())
        }
    }

    // A removal's marks this device still owes the team are left out too, so a rotation by hand never gives them the
    // next version (0100).
    async fn rotate_team(&self, team: TeamId, remove: Vec<AccountId>) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        self.check_by_hand(team).await?;
        let mut remove = remove;
        for account in self.owed_marks(team).await? {
            if !remove.contains(&account) {
                remove.push(account);
            }
        }
        self.rotate(team, &remove).await
    }

    async fn restart_team(&self, team: TeamId, confirm: Vec<AccountId>) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        self.check_by_hand(team).await?;
        self.restart(team, &confirm).await
    }

    async fn held_restart(&self, team: TeamId) -> Result<Option<HeldRestart>, SyncError> {
        let _serial = self.serialized().await;
        self.held_team_restart(team).await
    }

    async fn version_behind_key_change(&self, team: TeamId) -> Result<Option<Start>, SyncError> {
        let _serial = self.serialized().await;
        self.held_behind_key_change(team).await
    }

    async fn accept_restart(&self, team: TeamId, signer_ik: Ed25519Public) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        self.accept_held_restart(team, signer_ik).await
    }

    async fn credentials_to_rotate(
        &self,
        scope: ScopeName,
        held: Vec<HeldEnvelope>,
    ) -> Result<Vec<EnvelopeId>, SyncError> {
        let _serial = self.serialized().await;
        self.readable_by_removed(scope, &held).await
    }

    async fn roster_read(&self, team: TeamId, roster: Roster) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        self.decide_on_roster(team, roster).await
    }

    async fn apply_team_objects(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let _serial = self.serialized().await;
        self.apply_team(arrival).await
    }

    async fn team_replay(&self, team: TeamId, from: Option<Version>) -> Result<Option<Version>, SyncError> {
        let _serial = self.serialized().await;
        self.replay_served(team, from).await
    }

    async fn team_writing_version(&self, team: TeamId) -> Result<Version, SyncError> {
        let _serial = self.serialized().await;
        self.team_sealing_version(team).await
    }

    async fn team_holding_version(&self, team: TeamId) -> Result<Version, SyncError> {
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        Ok(self.holding_book(&mut *txn, team).await?.1)
    }

    async fn seal_team_envelope(
        &self,
        team: TeamId,
        envelope: EnvelopeId,
        secret: SecretString,
        dest: Value,
        since: Option<Version>,
    ) -> Result<Value, SyncError> {
        let _serial = self.serialized().await;
        self.seal_team(team, &envelope, &secret, &dest, since).await
    }

    async fn open_team_envelope(
        &self,
        team: TeamId,
        envelope: EnvelopeId,
        fields: Value,
        in_force: Option<Version>,
    ) -> Result<OpenedEnvelope, SyncError> {
        let _serial = self.serialized().await;
        self.open_team(team, &envelope, &fields, in_force).await
    }

    async fn open_held_team_envelope(
        &self,
        team: TeamId,
        envelope: EnvelopeId,
        fields: Value,
    ) -> Result<OpenedEnvelope, SyncError> {
        let _serial = self.serialized().await;
        self.open_team_held(team, &envelope, &fields).await
    }

    async fn seal_team_records(
        &self,
        team: TeamId,
        kv: Version,
        records: Vec<RecordToSeal>,
    ) -> Result<Vec<SealedOut>, SyncError> {
        let _serial = self.serialized().await;
        self.seal_items(team, kv, &records).await
    }

    async fn team_restarted_at(&self, team: TeamId) -> Result<Option<Version>, SyncError> {
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        Ok(self.load_team(&mut *txn, team).await?.restarted_at())
    }

    async fn vault_key_at(&self, vault: TeamId, version: Version) -> Result<VaultKeyAt, SyncError> {
        let _serial = self.serialized().await;
        self.key_at(vault, version).await
    }

    async fn vault_sealing_key(&self, vault: TeamId) -> Result<HeldVaultKey, SyncError> {
        let _serial = self.serialized().await;
        self.live_sealing_key(vault).await
    }

    async fn team_opens(&self, team: TeamId) -> Result<bool, SyncError> {
        let _serial = self.serialized().await;
        self.holds_newest(team).await
    }

    async fn team_needs_update(&self, team: TeamId) -> Result<bool, SyncError> {
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        self.needs_newer_suite(&mut *txn, team).await
    }

    async fn team_rotation_blocked(&self, team: TeamId) -> Result<bool, SyncError> {
        let _serial = self.serialized().await;
        let mut txn = self.begin().await?;
        Ok(self.rotation_needs_update(&mut *txn, team).await? || self.waits_or_owes(&mut *txn, team).await?)
    }

    async fn open_team_records(&self, team: TeamId, records: Vec<RecordToOpen>) -> Result<OpenedRecords, SyncError> {
        let _serial = self.serialized().await;
        self.open_items(team, &records).await
    }
}

impl KeyService {
    // The team's version row and every version record, ring and wrap the key tables hold for it.
    // `held_team` refuses too. The person is told where to see what the key waits for.
    async fn check_by_hand(&self, team: TeamId) -> Result<(), SyncError> {
        match self.held_behind_key_change(team).await? {
            Some(Start::Next) => Err(TeamLibraryError::KeyStopped.into()),
            Some(Start::Over) | None => Ok(()),
        }
    }

    pub(crate) async fn load_team(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<TeamBook, SyncError> {
        let scope = ScopeName::Team(team);
        let row = match txn.get(&RowKey::KeyVersion(scope, KeyPurpose::Team)).await? {
            Some(Row::KeyVersion(row)) => Some(row),
            _ => None,
        };
        let version = row.as_ref().map(|row| row.version);
        let founders = self.founders_of(txn, team).await?;
        let mut book = TeamBook::new(self.origin().clone(), team, self.account(), row).founded_by(founders);
        if let Some(Row::TeamJoin(join)) = txn.get(&RowKey::TeamJoin(team)).await?
            && Some(join.version) == version
        {
            book = book.with_unproven(&join.unproven);
        }
        for kind in [KeyKind::Version, KeyKind::Ring, KeyKind::Wrap] {
            for held in self.held_objects(txn, scope, kind).await? {
                // An object of another team or purpose was refused when it came and is never one of this team's.
                let _ = book.insert(&held.object, false);
            }
        }
        Ok(book)
    }

    // The accounts whose word the version held of a team rests on; None while its signer can't be named.
    pub(crate) async fn team_vouchers(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
    ) -> Result<Option<std::collections::BTreeSet<AccountId>>, SyncError> {
        let book = self.load_team(txn, team).await?;
        let mut cache = service_facts::FactsCache::default();
        let mut facts = service_facts::ServiceFacts {
            service: self,
            txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        book.vouchers(&mut facts).await
    }

    // The accounts that held a team's `version`, by the holder rules; None while that cannot be decided.
    pub(crate) async fn team_holders_at(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
        version: Version,
    ) -> Result<Option<std::collections::BTreeSet<AccountId>>, SyncError> {
        let book = self.load_team(txn, team).await?;
        let mut cache = service_facts::FactsCache::default();
        let mut facts = service_facts::ServiceFacts {
            service: self,
            txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        book.holders_at(version, &mut facts).await
    }

    // The accounts that held a team's `version`, and whether a holder wrapped it to this account at `av` or later, by
    // a wrap that verifies and opens to the key the version's record names, and none before `av`; None while the holders
    // cannot be decided.
    pub(crate) async fn team_holders_since(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
        version: Version,
        av: Version,
    ) -> Result<Option<(std::collections::BTreeSet<AccountId>, bool)>, SyncError> {
        let book = self.load_team(txn, team).await?;
        let mut cache = service_facts::FactsCache::default();
        let mut facts = service_facts::ServiceFacts {
            service: self,
            txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        let Some((holders, signed)) = book
            .holders_with_wraps_since(version, self.account(), av, &mut facts)
            .await?
        else {
            return Ok(None);
        };
        if book.wrapped_before(version, self.account(), av, &mut facts).await? {
            return Ok(Some((holders, false)));
        }
        let mut wrapped = false;
        for wrap in &signed {
            if secrets::own_wrap_opens(self, &book, &mut facts, version, wrap).await? {
                wrapped = true;
                break;
            }
        }
        Ok(Some((holders, wrapped)))
    }

    // Whether `fields` are a version record at `key` that its signer's certificate in the team verifies. Beside the
    // record this device holds there, that is a fork a restore ends the team on; bytes no certificate signs are none.
    pub(crate) async fn signed_team_version(
        &self,
        txn: &mut dyn StateTxn,
        key: KeyRef,
        fields: &Value,
    ) -> Result<bool, SyncError> {
        let id = KeyRecordId::Version(key);
        let Ok(text) = serde_json::to_vec(fields) else {
            return Ok(false);
        };
        let Some(record) = KeyObject::parse(id.kind().name(), &id.to_wire(), &text)
            .ok()
            .and_then(|object| object.version_record())
            .filter(|record| record.key == key && key.purpose == KeyPurpose::Team)
        else {
            return Ok(false);
        };
        let mut cache = service_facts::FactsCache::default();
        let mut facts = service_facts::ServiceFacts {
            service: self,
            txn,
            scope: ScopeName::Team(TeamId(key.owner)),
            cache: &mut cache,
        };
        book::record_signed(self.origin(), &mut facts, &record).await
    }

    // Whether the rotation an account rotation to `av` owes the team is written: the version in force is one this
    // account signed at `av` or later, and no member that rotation's review marked holds it. Another device of the
    // account, or a rotation by hand, may have written one that kept them (0100).
    pub(crate) async fn owed_rotation_met(
        &self,
        team: TeamId,
        av: Version,
        marked: &[AccountId],
    ) -> Result<bool, SyncError> {
        let _serial = self.serialized().await;
        self.rotation_met(team, av, marked).await
    }

    // The team rotation an account rotation to `av` owes, unless one is written already. The check and the write
    // share one hold of the serial lock, so two resumes of one flow that both found the team owed rotate it once. The
    // marks every flow of this device owes the team are read there too: a later removal may have marked more since
    // this flow read its own.
    pub(crate) async fn rotate_team_owed(
        &self,
        team: TeamId,
        av: Version,
        remove: &[AccountId],
    ) -> Result<(), SyncError> {
        let _serial = self.serialized().await;
        let mut remove = remove.to_vec();
        for account in self.owed_marks(team).await? {
            if !remove.contains(&account) {
                remove.push(account);
            }
        }
        if self.rotation_met(team, av, &remove).await? {
            return Ok(());
        }
        self.rotate(team, &remove).await
    }

    async fn rotation_met(&self, team: TeamId, av: Version, marked: &[AccountId]) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, team).await?;
        let Some((version, held_by)) = book.row().and_then(|row| {
            book.version_record(row.version)
                .filter(|record| record.signer == self.account() && record.signer_av >= av)
                .map(|record| (record.key.version, roster::holder_accounts(&row.holders)))
        }) else {
            return Ok(false);
        };
        if marked.is_empty() {
            return Ok(true);
        }
        // The holders the device counted when it took the version stand, whatever a judgement against a newer `av`
        // makes of their wraps now; holders that cannot be decided may include a marked member.
        if marked.iter().any(|account| held_by.contains(account)) {
            return Ok(false);
        }
        Ok(self
            .team_holders_at(&mut *txn, team, version)
            .await?
            .is_some_and(|holders| !marked.iter().any(|account| holders.contains(account))))
    }

    // The members the removal reviews of this device's flows marked in `team` that their steps have not written yet.
    async fn owed_marks(&self, team: TeamId) -> Result<Vec<AccountId>, SyncError> {
        let mut txn = self.begin().await?;
        let mut marked = Vec::new();
        for row in txn.scan(&RowRange::Table(Table::KeyPending)).await? {
            let Row::KeyPending(KeyPendingRow {
                flow: PendingFlow::AccountRotation { .. } | PendingFlow::OwedTeamSteps { .. },
                state,
            }) = row
            else {
                continue;
            };
            for account in crate::keys::rotation::marks_owed(&state, team) {
                if !marked.contains(&account) {
                    marked.push(account);
                }
            }
        }
        Ok(marked)
    }

    async fn scope_row(&self, txn: &mut dyn StateTxn, scope: ScopeName) -> Result<ScopeRow, SyncError> {
        Ok(match txn.get(&RowKey::Scope(scope)).await? {
            Some(Row::Scope(row)) => row,
            _ => ScopeRow::new(scope),
        })
    }

    // A file with no anchor, or one rebuilding from the server, handles no secret (0054, On open).
    fn may_handle_secrets(&self) -> Result<(), SyncError> {
        if self.is_unanchored() || self.is_rebuilding() {
            return Err(SyncError::NotAllowed {
                what: "handle a team secret before the key tables are verified",
            });
        }
        Ok(())
    }

    // Whether this device cannot open the team key this account holds (0100). A Sign Out under way hides every key and
    // says nothing.
    pub(crate) async fn team_key_out_of_reach(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<bool, SyncError> {
        if self.signing_out().await?.is_some() {
            return Ok(false);
        }
        let book = self.load_team(&mut *txn, team).await?;
        let mut cache = service_facts::FactsCache::default();
        let mut facts = service_facts::ServiceFacts {
            service: self,
            txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        secrets::out_of_reach(self, &book, &mut facts).await
    }

    // Moves the team's row and, when what this device reported of it clears or ends, queues the report's withdrawal in
    // the same commit, which the stop flow sends until the server answers (0054, `key_pending`).
    async fn put_team_row(
        &self,
        txn: &mut dyn StateTxn,
        before: Option<&KeyVersionRow>,
        row: &KeyVersionRow,
    ) -> Result<(), SyncError> {
        if before == Some(row) {
            return Ok(());
        }
        let ScopeName::Team(team) = row.scope else {
            return Err(SyncError::NotAllowed {
                what: "keep a team row outside a team",
            });
        };
        // Only a catch-up stop and a version out of this device's reach are reported (0062, 0100). A withdrawal of a
        // report that never went is harmless, so one this device cannot tell now goes too.
        let still_reported = row.state == KeyVersionState::Stopped && row.stopped_cause == Some(StoppedCause::CatchUp);
        let reported = match before {
            Some(before) if before.state == KeyVersionState::Stopped => {
                before.stopped_cause == Some(StoppedCause::CatchUp)
            }
            Some(before) if before.state == KeyVersionState::Ok => {
                !still_reported
                    && (row.version != before.version || row.state != KeyVersionState::Ok)
                    && self.team_key_out_of_reach(&mut *txn, team).await.unwrap_or(true)
            }
            _ => false,
        };
        let moved = before.is_none_or(|before| before.version != row.version);
        let waited = moved && self.end_wait(&mut *txn, team).await?;
        if (reported || waited) && !still_reported {
            txn.put(Row::KeyPending(KeyPendingRow {
                flow: PendingFlow::StopWithdrawal { team },
                state: Vec::new(),
            }))
            .await?;
        }
        txn.put(Row::KeyVersion(row.clone())).await?;
        Ok(())
    }
}
