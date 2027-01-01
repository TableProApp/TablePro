// One team's key versions as a device sees them (0056, Teams; Rollback, Verifying and advancing): the version records,
// rings and wraps it holds, the version it advanced to with that version's holders, and whether the team stopped or
// ended there. `advance` applies 0056's rules in the order the objects came; it reads certificates and pins through
// `TeamFacts` and writes nothing itself.

use std::collections::{BTreeMap, BTreeSet};

use tablepro_keys::KeysError;
use tablepro_keys::body::{KeyBody, KeyObject};
use tablepro_keys::cert::AccountCertificate;
use tablepro_keys::check::check_signed_under_newest;
use tablepro_keys::encoding::{AccountId, KeyPurpose, Origin, TeamId, Version, WrapPurpose};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::{Ring, Start, VersionRecord};
use tablepro_keys::wrap::{Recipient, Wrap};

use super::chain;
use super::facts::{Alerts, Certificate, PinFacts, Settled, TeamFacts, known_pin};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::RefusedObject;
use crate::api::state::{Holder, KeyVersionRow, KeyVersionState, StoppedCause};

#[derive(Debug, Clone)]
struct Item<T> {
    record_id: String,
    value: T,
    // Arrived in this call, so a refusal or a hold is reported for it; one held from before is judged silently.
    fresh: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TeamEvent {
    // The version this account was confirmed with, taken on first use (0056, Teams, Joining).
    Joined { version: Version },
    Advanced { version: Version },
    // A version with `start` 1 this device's own account signed, taken, with a notice that the team key started over.
    Restarted { version: Version },
    // Another account's restart of a team this device held a version of: held until the person compares the
    // restarting owner's words and accepts it (0064).
    RestartHeld { version: Version, signer: AccountId },
    // A catch-up it could not verify: it keeps `at` and that version's holders, and writes nothing under the key.
    Stopped { at: Version },
    // An owner or admin that held the stopped version confirmed this device again (0056, Teams, A stopped device).
    Cleared { version: Version },
    // A catch-up stop no owner or admin on the roster can clear: the team ends on this device (0056, Teams, A stopped
    // device).
    Ended,
}

#[derive(Debug, Default)]
pub(crate) struct Progress {
    pub(crate) events: Vec<TeamEvent>,
    pub(crate) refused: Vec<RefusedObject>,
    pub(crate) held: BTreeSet<String>,
    // Each catch-up stop this call cleared, which the commit hands to the stop flow, the one writer of a cleared stop.
    pub(crate) cleared: Vec<Clearing>,
}

// A re-confirmation the book took: the row it stopped at, the row it moved to and the wrap to this account that did
// it, with the index of its `Cleared` event.
#[derive(Debug, Clone)]
pub(crate) struct Clearing {
    pub(crate) stopped: KeyVersionRow,
    pub(crate) cleared: KeyVersionRow,
    pub(crate) wrap: Wrap,
    pub(crate) event: usize,
}

impl Progress {
    fn refuse<T>(&mut self, item: &Item<T>, error: KeysError) {
        // A clearing tried after a stop in the same call judges again what the stop refused.
        if item.fresh && !self.refused.iter().any(|refused| refused.record_id == item.record_id) {
            self.refused.push(RefusedObject {
                record_id: item.record_id.clone(),
                error,
            });
        }
    }

    fn hold<T>(&mut self, item: &Item<T>) {
        if item.fresh {
            self.held.insert(item.record_id.clone());
        }
    }
}

enum Check<T> {
    Pass(T),
    // A certificate or pin that has not arrived, or an open alert: decided once it changes.
    Wait,
    Fail(KeysError),
}

enum Founded {
    Unchecked,
    By(BTreeSet<Holder>),
    Waits(Joining),
    No,
}

enum WrapCheck {
    Holder(Holder),
    // Its wrapper is no holder yet; another wrap of the same version may make it one.
    NotYet,
    Wait,
    Fail(KeysError),
}

// A version on the chain a device new to the team reads, with everyone who held it if each signature counts as it did
// when it was made.
struct Link {
    version: Version,
    held: BTreeSet<Holder>,
}

// Whose signature a device new to the team takes a version on (0163).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Founders {
    // A team's first vault, and any team of a server without vaults: whoever a confirmed wrap leads to (0056, Joining).
    #[default]
    Anyone,
    // A vault whose maker or roster the device has not read yet.
    Unread,
    Named {
        creator: Option<AccountId>,
        owner: AccountId,
        people: BTreeSet<AccountId>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Newcomers {
    Open,
    // The version hangs on this account, whose open alert the person has to settle first.
    Alert(AccountId),
    Closed,
}

// Where a device that holds no version of the team stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Joining {
    // No version is wrapped to this account.
    Unwrapped,
    // A certificate, a pin or the vault's maker has not arrived.
    Waits,
    // An alert is open on this account, whose signature the version hangs on.
    Alert(AccountId),
    // No version here goes back to one of its founders.
    Unfounded,
    // The version, and its first holders.
    Takes(Version, BTreeSet<Holder>),
}

pub(crate) struct TeamBook {
    origin: Origin,
    team: TeamId,
    me: AccountId,
    row: Option<KeyVersionRow>,
    versions: BTreeMap<Version, Item<VersionRecord>>,
    wraps: BTreeMap<Version, Vec<Item<Wrap>>>,
    rings: BTreeMap<Version, Ring>,
    // Who may hold the version in force besides its holders: the accounts a device with no version of the team counts
    // there only by a signature made under account keys since replaced (0108). Never wrapped to.
    unproven: BTreeSet<Holder>,
    founders: Founders,
}

impl TeamBook {
    pub(crate) fn new(origin: Origin, team: TeamId, me: AccountId, row: Option<KeyVersionRow>) -> Self {
        Self {
            origin,
            team,
            me,
            row,
            versions: BTreeMap::new(),
            wraps: BTreeMap::new(),
            rings: BTreeMap::new(),
            unproven: BTreeSet::new(),
            founders: Founders::Anyone,
        }
    }

    pub(crate) fn founded_by(mut self, founders: Founders) -> Self {
        self.founders = founders;
        self
    }

    pub(crate) fn await_founders(&mut self) {
        if matches!(self.founders, Founders::Named { .. }) {
            self.founders = Founders::Unread;
        }
    }

    pub(crate) fn with_unproven(mut self, unproven: &[Holder]) -> Self {
        self.unproven = unproven.iter().copied().collect();
        self
    }

    pub(crate) fn unproven(&self) -> Vec<Holder> {
        self.unproven.iter().copied().collect()
    }

    pub(crate) fn origin(&self) -> &Origin {
        &self.origin
    }

    pub(crate) fn me(&self) -> AccountId {
        self.me
    }

    pub(crate) fn row(&self) -> Option<&KeyVersionRow> {
        self.row.as_ref()
    }

    pub(crate) fn into_row(self) -> Option<KeyVersionRow> {
        self.row
    }

    pub(crate) fn scope(&self) -> ScopeName {
        ScopeName::Team(self.team)
    }

    pub(crate) fn version_record(&self, version: Version) -> Option<&VersionRecord> {
        self.versions.get(&version).map(|item| &item.value)
    }

    pub(crate) fn ring(&self, version: Version) -> Option<&Ring> {
        self.rings.get(&version)
    }

    // Where the walk down the rings from the version in force ends at a restart this account signed.
    pub(crate) fn restarted_at(&self) -> Option<Version> {
        let mut at = self.row.as_ref()?.version;
        while self.rings.contains_key(&at) {
            at = at.previous()?;
        }
        self.version_record(at)
            .filter(|record| record.start == Start::Over && record.signer == self.me && at > Version::FIRST)
            .map(|record| record.key.version)
    }

    pub(crate) fn wraps_of(&self, version: Version) -> impl Iterator<Item = &Wrap> {
        self.wraps.get(&version).into_iter().flatten().map(|item| &item.value)
    }

    pub(crate) fn versions(&self) -> impl Iterator<Item = &VersionRecord> {
        self.versions.values().map(|item| &item.value)
    }

    // A team's `key.version`, `key.ring` or scope-key `key.wrap`; `key.member` goes to the pins instead. An object of
    // another scope or purpose is `keys.encoding`, and the device keeps none of it.
    pub(crate) fn check_shape(&self, object: &KeyObject) -> Result<(), KeysError> {
        let fits = match (&object.id, &object.body) {
            (KeyRecordId::Version(key), KeyBody::Version(_)) | (KeyRecordId::Ring(key), KeyBody::Ring(_)) => {
                self.is_team_key(key.owner, key.purpose)
            }
            (KeyRecordId::Wrap(target), KeyBody::Wrap(_)) => {
                target.owner == self.team.0
                    && target.purpose == WrapPurpose::Key(KeyPurpose::Team)
                    && matches!(target.recipient, Recipient::Account(_))
            }
            (KeyRecordId::Member { .. }, KeyBody::Member(_)) => true,
            _ => false,
        };
        if fits {
            Ok(())
        } else {
            Err(KeysError::Encoding {
                what: "not a key object of this team",
            })
        }
    }

    pub(crate) fn insert(&mut self, object: &KeyObject, fresh: bool) -> Result<(), KeysError> {
        self.check_shape(object)?;
        let record_id = object.id.to_wire();
        match (&object.id, &object.body) {
            (KeyRecordId::Version(key), KeyBody::Version(_)) => {
                let value = object
                    .version_record()
                    .ok_or(KeysError::Encoding { what: "version record" })?;
                self.versions.insert(
                    key.version,
                    Item {
                        record_id,
                        value,
                        fresh,
                    },
                );
            }
            (KeyRecordId::Ring(key), KeyBody::Ring(ring)) => {
                self.rings.insert(key.version, ring.clone());
            }
            (KeyRecordId::Wrap(target), KeyBody::Wrap(_)) => {
                let value = object.wrap().ok_or(KeysError::Encoding { what: "wrap" })?;
                let held = self.wraps.entry(target.version).or_default();
                match held.iter_mut().find(|item| item.record_id == record_id) {
                    Some(item) => item.fresh |= fresh,
                    None => held.push(Item {
                        record_id,
                        value,
                        fresh,
                    }),
                }
            }
            _ => {
                return Err(KeysError::Encoding {
                    what: "a certificate is no version, ring or wrap",
                });
            }
        }
        Ok(())
    }

    fn is_team_key(&self, owner: uuid::Uuid, purpose: KeyPurpose) -> bool {
        owner == self.team.0 && purpose == KeyPurpose::Team
    }

    pub(crate) async fn advance(&mut self, facts: &mut dyn TeamFacts) -> Result<Progress, SyncError> {
        let mut progress = Progress::default();
        if self.row.is_none() {
            self.join(facts, &mut progress).await?;
        }
        while let Some(row) = self.row.clone() {
            let stopped = is_catch_up_stop(&row);
            if row.state != KeyVersionState::Ended
                && let Some(item) = self.versions.get(&row.version).cloned()
                && item.value.digest(&self.origin)? != row.record
            {
                // At the version held only the anchored record counts (0056, Rollback, Per scope key). Another is an
                // alarm, and the device moves no further on it; ending the team is the restore flow's, for a fork it
                // can prove, since an account the server invents can sign a record of its own.
                progress.refuse(&item, KeysError::Conflict);
                break;
            }
            let moved = match (row.state, row.stopped_cause) {
                (KeyVersionState::Ended, _) => false,
                // A restore stop clears in the restore flow once the server holds what it waits for. A catch-up
                // failure met meanwhile still counts, and makes the stop one only re-confirmation clears (0062).
                (KeyVersionState::Stopped, Some(StoppedCause::RestoreWait)) => {
                    self.step(facts, &mut progress, false, true).await?;
                    false
                }
                // Only the person's comparison clears a held restart (0064).
                (KeyVersionState::Stopped, Some(StoppedCause::RestartHeld)) => {
                    self.judge_held_restart(facts, &mut progress).await?;
                    false
                }
                (KeyVersionState::Stopped, _) => self.clear_stop(facts, &mut progress).await?,
                (KeyVersionState::Ok, _) => {
                    let waiting = self.grow(facts, &mut progress).await?;
                    match self.climb(facts, &mut progress).await? {
                        Some(moved) => moved,
                        None => self.step(facts, &mut progress, true, waiting).await?,
                    }
                }
            };
            // A catch-up stop met on the way is tried at once against the versions already held, so a re-confirmation
            // the same pull brought clears it (0056, Teams, A stopped device; 0108).
            let stopped_now = !stopped && self.row.as_ref().is_some_and(is_catch_up_stop);
            if !moved && !stopped_now {
                break;
            }
        }
        self.hold_what_lies_ahead(&mut progress);
        Ok(progress)
    }

    // The accounts that held `version` by the rules a device advances by: its signer, then each recipient of a wrap a
    // holder made, until no wrap adds one. None when it cannot be decided yet: the record, a certificate or a pin has not
    // arrived, or the record does not verify.
    pub(crate) async fn holders_at(
        &self,
        version: Version,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<BTreeSet<AccountId>>, SyncError> {
        Ok(self
            .holder_set(version, facts)
            .await?
            .map(|holders| holders.into_iter().map(|holder| holder.account).collect()))
    }

    // The signer of the version held, its holders, whoever they gave it to, and the unproven. What the server only placed
    // here names nobody: the record counts when it is the one the row anchors, a wrap when a holder signed it. None when
    // a version an approval brought has no record yet, so nobody knows who signed it.
    pub(crate) async fn vouchers(&self, facts: &mut dyn TeamFacts) -> Result<Option<BTreeSet<AccountId>>, SyncError> {
        let Some(row) = &self.row else {
            return Ok(Some(BTreeSet::new()));
        };
        let mut holders: BTreeSet<Holder> = row.holders.iter().copied().collect();
        let mut accounts = BTreeSet::new();
        if let Some(record) = self.version_record(row.version)
            && record.digest(&self.origin)? == row.record
        {
            accounts.insert(record.signer);
            if holders.is_empty()
                && let Check::Pass(signer) = recipient_certificate(facts, record.signer, record.signer_av).await?
            {
                holders.insert(Holder {
                    account: signer.account,
                    ik: signer.ik,
                });
            }
        }
        if accounts.is_empty() && holders.is_empty() {
            return Ok(None);
        }
        let (holders, _) = self.wrapped(row.version, holders, facts).await?;
        accounts.extend(holders.iter().chain(&self.unproven).map(|holder| holder.account));
        Ok(Some(accounts))
    }

    // The holders of `version`, and the wraps of it to `recipient` at `av` or later that a holder signed. Each such
    // wrap is checked in full: a recipient already counted under an older `av` lets its other wraps count unchecked,
    // so the fields of a wrap the server made up would pass.
    pub(crate) async fn holders_with_wraps_since(
        &self,
        version: Version,
        recipient: AccountId,
        av: Version,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<(BTreeSet<AccountId>, Vec<Wrap>)>, SyncError> {
        let Some(holders) = self.holder_set(version, facts).await? else {
            return Ok(None);
        };
        // The copy an account makes for its own new keys while its rotation waits is no rotation (0108).
        let own_version = self
            .version_record(version)
            .is_some_and(|record| record.signer == recipient && record.signer_av >= av);
        let mut signed = Vec::new();
        for wrap in self.wraps_of(version).filter(|wrap| {
            wrap.target.recipient == Recipient::Account(recipient)
                && wrap.target.recipient_version >= av
                && (own_version || wrap.wrapper.account != recipient)
        }) {
            if let WrapCheck::Holder(_) = wrap_check(&self.origin, facts, &holders, wrap, false).await? {
                signed.push(wrap.clone());
            }
        }
        Ok(Some((
            holders.into_iter().map(|holder| holder.account).collect(),
            signed,
        )))
    }

    // Whether a holder wrapped `version` to `recipient` below `av`: whoever has the keys it left opens that version. The
    // wrapper may have changed keys since.
    pub(crate) async fn wrapped_before(
        &self,
        version: Version,
        recipient: AccountId,
        av: Version,
        facts: &mut dyn TeamFacts,
    ) -> Result<bool, SyncError> {
        let Some(holders) = self.holder_set(version, facts).await? else {
            return Ok(false);
        };
        for wrap in self
            .wraps_of(version)
            .filter(|wrap| wrap.target.recipient == Recipient::Account(recipient) && wrap.target.recipient_version < av)
        {
            let Check::Pass(to) = recipient_certificate(facts, recipient, wrap.target.recipient_version).await? else {
                continue;
            };
            let Check::Pass((wrapper, _)) = signer_check(facts, wrap.wrapper.account, wrap.wrapper.av, true).await?
            else {
                continue;
            };
            if wrap.verify(&self.origin, &to.aek, &wrapper.ask).is_ok()
                && holds_set(&self.origin, facts, &holders, &wrapper).await?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn holder_set(
        &self,
        version: Version,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<BTreeSet<Holder>>, SyncError> {
        let Some(item) = self.versions.get(&version) else {
            return Ok(None);
        };
        let Check::Pass(signer) = recipient_certificate(facts, item.value.signer, item.value.signer_av).await? else {
            return Ok(None);
        };
        if item.value.verify(&self.origin, &signer.ask).is_err() {
            return Ok(None);
        }
        let signer = Holder {
            account: signer.account,
            ik: signer.ik,
        };
        let (holders, waiting) = self.wrapped_holders(version, signer, facts).await?;
        Ok((!waiting).then_some(holders))
    }

    // `version`'s signer, then each recipient of a wrap a holder signed under its newest `av`, until no wrap adds one,
    // and whether a wrap waits for a certificate, which adds no one yet.
    async fn wrapped_holders(
        &self,
        version: Version,
        signer: Holder,
        facts: &mut dyn TeamFacts,
    ) -> Result<(BTreeSet<Holder>, bool), SyncError> {
        self.wrapped(version, BTreeSet::from([signer]), facts).await
    }

    async fn wrapped(
        &self,
        version: Version,
        mut holders: BTreeSet<Holder>,
        facts: &mut dyn TeamFacts,
    ) -> Result<(BTreeSet<Holder>, bool), SyncError> {
        let mut waiting = false;
        let wraps = self.wraps.get(&version).cloned().unwrap_or_default();
        let mut open: Vec<&Item<Wrap>> = wraps.iter().collect();
        loop {
            let mut added = false;
            let mut still = Vec::new();
            for item in open {
                match wrap_check(&self.origin, facts, &holders, &item.value, true).await? {
                    WrapCheck::Holder(holder) => added |= holders.insert(holder),
                    WrapCheck::NotYet => still.push(item),
                    WrapCheck::Wait => waiting = true,
                    WrapCheck::Fail(_) => {}
                }
            }
            open = still;
            if !added {
                break;
            }
        }
        Ok((holders, waiting))
    }

    // A held restart is judged again on every call, as any version on the way is: once its signer's newer `av` or
    // replaced key makes it stale, the team stops as a catch-up, which is reported, instead of waiting on words the
    // person can no longer accept (0056, Advancing).
    async fn judge_held_restart(
        &mut self,
        facts: &mut dyn TeamFacts,
        progress: &mut Progress,
    ) -> Result<(), SyncError> {
        let Some(next) = self.row.as_ref().and_then(|row| row.version.next().ok()) else {
            return Ok(());
        };
        let Some(item) = self.versions.get(&next).cloned() else {
            return Ok(());
        };
        let failure = match usable_signer(facts, item.value.signer, item.value.signer_av).await? {
            Check::Pass((_, pin)) => check_signed_under_newest(item.value.signer_av, pin.av).err(),
            Check::Wait => None,
            Check::Fail(error) => Some(error),
        };
        if let Some(error) = failure {
            self.stop(&item.record_id, error, progress);
        }
        Ok(())
    }

    // Whose open alert has `step` hold the next version, and how that one starts: its signer's, or that of someone who
    // confirmed them on the way. The row stays as it is. The person is told this, and nothing goes up under the version
    // held or in place of the next one meanwhile (`check_next_not_held`). Nobody is named when `step` would refuse the
    // version whichever alerts are settled. Two still name its signer, and stop the team here once that key is accepted:
    // one they wrote before they changed their key, and a restart over a version this account holds.
    pub(crate) async fn held_behind_key_change(
        &self,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<(AccountId, Start)>, SyncError> {
        let Some(row) = self.row.as_ref().filter(|row| row.state == KeyVersionState::Ok) else {
            return Ok(None);
        };
        let Some(item) = row.version.next().ok().and_then(|next| self.versions.get(&next)) else {
            return Ok(None);
        };
        let record = &item.value;
        let Some(Certificate::Alerted(signer) | Certificate::Usable(signer)) =
            facts.certificate(record.signer, record.signer_av).await?
        else {
            return Ok(None);
        };
        if record.verify(&self.origin, &signer.ask).is_err() {
            return Ok(None);
        }
        if record.start == Start::Over {
            let alert = facts.pin(record.signer).await?.is_some_and(|pin| pin.alert);
            return Ok(alert.then_some((record.signer, record.start)));
        }
        if self.signed_by_a_holder(row, record, facts).await? {
            return Ok(None);
        }
        if let Some(account) = self.kept_out_by_alert(row, record, true, facts).await? {
            return Ok(Some((account, record.start)));
        }
        // The signer was let in under a key its person reset since. Accepting the new key doesn't bring this version, but
        // until then the device can't refuse it either.
        let account = self.kept_out_by_alert(row, record, false, facts).await?;
        Ok(account.map(|account| (account, record.start)))
    }

    // For whatever goes to the server under the version held, or as the one after it.
    pub(crate) async fn check_next_not_held(&self, facts: &mut dyn TeamFacts) -> Result<(), SyncError> {
        match self.held_behind_key_change(facts).await? {
            Some((_, Start::Over)) => Err(KeysError::RestartHeld.into()),
            Some((_, Start::Next)) => Err(SyncError::NotAllowed {
                what: "use a team key before the words of whoever changed it are compared",
            }),
            None => Ok(()),
        }
    }

    // Whose open alert keeps the signer of `record` from counting as a holder, if settling the alerts would change that: in
    // favor of the keys `offered`, or of the pinned ones.
    async fn kept_out_by_alert(
        &self,
        row: &KeyVersionRow,
        record: &VersionRecord,
        offered: bool,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<AccountId>, SyncError> {
        let mut settled = Settled::only(facts, Alerts::All, offered);
        if !self.signed_by_a_holder(row, record, &mut settled).await? {
            return Ok(None);
        }
        let alerts = settled.alerts;
        for account in &alerts {
            let mut settled = Settled::only(facts, Alerts::Only(*account), offered);
            if self.signed_by_a_holder(row, record, &mut settled).await? {
                return Ok(Some(*account));
            }
        }
        for account in &alerts {
            let mut settled = Settled::only(facts, Alerts::But(*account), offered);
            if !self.signed_by_a_holder(row, record, &mut settled).await? {
                return Ok(Some(*account));
            }
        }
        Ok(alerts.first().copied())
    }

    // Whether `record` comes from someone who holds the version of `row`, as `climb`, `grow` and `step` judge it.
    async fn signed_by_a_holder(
        &self,
        row: &KeyVersionRow,
        record: &VersionRecord,
        facts: &mut dyn TeamFacts,
    ) -> Result<bool, SyncError> {
        let Check::Pass((signer, _)) = usable_signer(facts, record.signer, record.signer_av).await? else {
            return Ok(false);
        };
        let held = row.holders.iter().copied().chain(self.unproven()).collect();
        let (held, _) = self.wrapped(row.version, held, facts).await?;
        holds_set(&self.origin, facts, &held, &signer).await
    }

    // A flow that uses the version the device holds checks first that the record it holds there is the anchored one.
    pub(crate) fn check_anchor(&self) -> Result<(), SyncError> {
        if let Some(row) = &self.row
            && let Some(item) = self.versions.get(&row.version)
            && item.value.digest(&self.origin)? != row.record
        {
            return Err(KeysError::Conflict.into());
        }
        Ok(())
    }

    pub(crate) async fn own_holds(&self, facts: &mut dyn TeamFacts) -> Result<bool, SyncError> {
        let Some(row) = &self.row else { return Ok(false) };
        account_holds(&self.origin, facts, &row.holders, self.me).await
    }

    fn stop(&mut self, record_id: &str, error: KeysError, progress: &mut Progress) {
        if let Some(row) = &mut self.row {
            row.stop(StoppedCause::CatchUp);
            progress.refused.push(RefusedObject {
                record_id: record_id.to_owned(),
                error,
            });
            progress.events.push(TeamEvent::Stopped { at: row.version });
        }
    }

    fn take(&mut self, version: Version, digest: [u8; 32], holders: BTreeSet<Holder>) {
        self.row = Some(KeyVersionRow {
            scope: ScopeName::Team(self.team),
            purpose: KeyPurpose::Team,
            version,
            record: digest,
            holders: holders.into_iter().collect(),
            state: KeyVersionState::Ok,
            stopped_cause: None,
            epoch: None,
        });
        self.unproven.clear();
    }

    // Joining (0056, Teams, Joining; 0108). The lowest version with a wrap to this account is taken on first use, as
    // before; then the device goes up the chain above it by the holder rule and takes the newest version there that
    // Advancing takes. The versions it passes are historical: a signature counts as it did when it was made, so a
    // signer's later `av` never stops a device on the team's history. Whoever only such a signature names at the version
    // taken stays unproven.
    pub(crate) async fn join(&mut self, facts: &mut dyn TeamFacts, progress: &mut Progress) -> Result<(), SyncError> {
        let Joining::Takes(first, holders) = self.first_use(facts, progress).await? else {
            return Ok(());
        };
        let chain = self.chain_from(first, holders.clone(), facts).await?;
        let (step, holders) = match self.newest_taken(&chain, true, facts).await? {
            Some(newest) => newest,
            None => (0, holders),
        };
        let Some(Link { version, held }) = chain.into_iter().nth(step) else {
            return Ok(());
        };
        let Some(item) = self.versions.get(&version) else {
            return Ok(());
        };
        let digest = item.value.digest(&self.origin)?;
        self.take(version, digest, holders);
        self.leave_unproven(held, facts).await?;
        progress.events.push(TeamEvent::Joined { version });
        Ok(())
    }

    // The rest of `held`, as long as this account holds the version itself: one that reset proves nothing it signed
    // before (0056, Reset).
    async fn leave_unproven(&mut self, held: BTreeSet<Holder>, facts: &mut dyn TeamFacts) -> Result<(), SyncError> {
        if self.own_holds(facts).await?
            && let Some(row) = &self.row
        {
            self.unproven = held
                .into_iter()
                .filter(|holder| !row.holders.contains(holder))
                .collect();
        }
        Ok(())
    }

    // A device that joined where it could not prove every holder goes up from there as it joined (0108): a teammate
    // may write one meanwhile, and what their device counted holds there. Only who was unproven when it
    // joined counts, and nothing under an `av` this account left. None leaves the version above to Advancing.
    async fn climb(&mut self, facts: &mut dyn TeamFacts, progress: &mut Progress) -> Result<Option<bool>, SyncError> {
        let Some(row) = self.row.clone().filter(|_| !self.unproven.is_empty()) else {
            return Ok(None);
        };
        if !self.continues_above(row.version) {
            return Ok(None);
        }
        let mut used = BTreeMap::new();
        if let Some(pin) = known_pin(facts, self.me).await? {
            note(&mut used, self.me, pin.av);
        }
        if let Some(item) = self.versions.get(&row.version) {
            note(&mut used, item.value.signer, item.value.signer_av);
        }
        let held = row.holders.iter().copied().chain(self.unproven()).collect();
        let chain = self.chain_above(row.version, held, used, facts).await?;
        for link in chain.iter().rev() {
            if let Some(holders) = self.signed_now(link.version, false, facts).await?
                && let Some(item) = self.versions.get(&link.version)
            {
                let digest = item.value.digest(&self.origin)?;
                self.take(link.version, digest, holders);
                progress.events.push(TeamEvent::Advanced { version: link.version });
                return Ok(Some(true));
            }
        }
        Ok((!self.starts_over_above(row.version)).then_some(false))
    }

    fn continues_above(&self, version: Version) -> bool {
        version
            .next()
            .ok()
            .and_then(|next| self.versions.get(&next))
            .is_some_and(|item| item.value.start == Start::Next)
    }

    fn starts_over_above(&self, version: Version) -> bool {
        self.versions
            .iter()
            .any(|(above, item)| *above > version && item.value.start == Start::Over)
    }

    // A device that opens nothing of the version it holds goes up from it as one new to the team (0100): the wraps its
    // account signed there under the keys it left would no longer count, and the version an owner or admin wrote to let
    // it back in would stop it. Until the chain has one to take it waits. None leaves the team to Advancing, as with
    // no next version, one above it that starts over, or another record in the place of the one held.
    pub(crate) async fn rejoin(&mut self, facts: &mut dyn TeamFacts) -> Result<Option<Progress>, SyncError> {
        let Some(row) = self.row.clone() else { return Ok(None) };
        if !self.continues_above(row.version) || self.check_anchor().is_err() {
            return Ok(None);
        }
        let mut holders: BTreeSet<Holder> = row.holders.iter().copied().collect();
        if holders.is_empty() {
            let Some((signer, av)) = self
                .versions
                .get(&row.version)
                .map(|item| (item.value.signer, item.value.signer_av))
            else {
                return Ok(None);
            };
            let Check::Pass((signer, _)) = signer_check(facts, signer, av, true).await? else {
                return Ok(None);
            };
            holders.insert(Holder {
                account: signer.account,
                ik: signer.ik,
            });
        }
        let chain = self.chain_from(row.version, holders, facts).await?;
        let newest = self.newest_taken(&chain, false, facts).await?;
        if newest.is_none() && self.starts_over_above(row.version) {
            return Ok(None);
        }
        let mut progress = Progress::default();
        if let Some((step, holders)) = newest
            && let Some(Link { version, held }) = chain.into_iter().nth(step)
            && let Some(item) = self.versions.get(&version)
        {
            let digest = item.value.digest(&self.origin)?;
            self.take(version, digest, holders);
            self.leave_unproven(held, facts).await?;
            progress.events.push(TeamEvent::Advanced { version });
        }
        self.hold_what_lies_ahead(&mut progress);
        Ok(Some(progress))
    }

    // The newest version above the first of `chain` that this account may take, by its place there, with the holders
    // proven in it. `own` also takes one this account signed under an `av` it left: a device that recovers has no
    // record of its own rotation, and nobody else signs that version again.
    async fn newest_taken(
        &self,
        chain: &[Link],
        own: bool,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<(usize, BTreeSet<Holder>)>, SyncError> {
        for (step, link) in chain.iter().enumerate().skip(1).rev() {
            let Some(holders) = self.signed_now(link.version, own, facts).await? else {
                continue;
            };
            let listed: Vec<Holder> = holders.iter().copied().collect();
            if account_holds(&self.origin, facts, &listed, self.me).await? {
                return Ok(Some((step, holders)));
            }
        }
        Ok(None)
    }

    async fn held_at(
        &self,
        version: Version,
        holders: BTreeSet<Holder>,
        facts: &mut dyn TeamFacts,
    ) -> Result<(BTreeSet<Holder>, BTreeMap<AccountId, Version>), SyncError> {
        let mut used = BTreeMap::new();
        if let Some(item) = self.versions.get(&version) {
            note(&mut used, item.value.signer, item.value.signer_av);
        }
        let held = self.held_by_wraps(version, holders, &mut used, facts).await?;
        Ok((held, used))
    }

    // `first` with whoever its wraps name, then the versions above it a device new to the team reads.
    async fn chain_from(
        &self,
        first: Version,
        holders: BTreeSet<Holder>,
        facts: &mut dyn TeamFacts,
    ) -> Result<Vec<Link>, SyncError> {
        let (held, used) = self.held_at(first, holders, facts).await?;
        let mut chain = vec![Link {
            version: first,
            held: held.clone(),
        }];
        chain.extend(self.chain_above(first, held, used, facts).await?);
        Ok(chain)
    }

    // The versions above `first` a device new to the team reads by the holder rule alone: each a `start` 0 record one
    // of the holders of the version before it signed, under no `av` older than one its signer used below it. The walk
    // ends at a gap, a restart, or a version that does not chain, which Advancing then judges from below.
    async fn chain_above(
        &self,
        first: Version,
        mut holders: BTreeSet<Holder>,
        mut used: BTreeMap<AccountId, Version>,
        facts: &mut dyn TeamFacts,
    ) -> Result<Vec<Link>, SyncError> {
        let mut chain = Vec::new();
        let mut at = first;
        while let Ok(next) = at.next() {
            let Some(item) = self.versions.get(&next) else { break };
            let record = &item.value;
            if record.start != Start::Next {
                break;
            }
            let Check::Pass((signer, _)) = signer_check(facts, record.signer, record.signer_av, true).await? else {
                break;
            };
            if record.verify(&self.origin, &signer.ask).is_err()
                || !holds_set(&self.origin, facts, &holders, &signer).await?
                || went_back(&used, record.signer, record.signer_av)
            {
                break;
            }
            note(&mut used, record.signer, record.signer_av);
            let signed = BTreeSet::from([Holder {
                account: signer.account,
                ik: signer.ik,
            }]);
            holders = self.held_by_wraps(next, signed, &mut used, facts).await?;
            chain.push(Link {
                version: next,
                held: holders.clone(),
            });
            at = next;
        }
        Ok(chain)
    }

    // `holders` and the recipients of `version`'s wraps a holder signed, until no wrap adds one, each counted as it was
    // when signed: under a certificate that verifies, a replaced IK's older ones included. Every wrap of the version
    // that verifies names an `av` its accounts had reached while the version was current, so one signed under an older
    // `av` than the chain names for its wrapper up to here comes from a key its account had left, and adds no one.
    async fn held_by_wraps(
        &self,
        version: Version,
        mut holders: BTreeSet<Holder>,
        used: &mut BTreeMap<AccountId, Version>,
        facts: &mut dyn TeamFacts,
    ) -> Result<BTreeSet<Holder>, SyncError> {
        let mut signed = Vec::new();
        for item in self.wraps.get(&version).into_iter().flatten() {
            let wrap = &item.value;
            if let Some(recipient) = verified_wrap(&self.origin, facts, wrap).await? {
                // An account's copy for its own new keys says nothing of when it signed the others (0108).
                if wrap.wrapper.account != recipient.account {
                    note(used, wrap.wrapper.account, wrap.wrapper.av);
                    note(used, recipient.account, wrap.target.recipient_version);
                }
                signed.push((wrap.wrapper.account, wrap.wrapper.av, recipient));
            }
        }
        let mut open = Vec::new();
        for (account, av, recipient) in signed {
            if went_back(used, account, av) {
                continue;
            }
            if let Check::Pass((wrapper, _)) = signer_check(facts, account, av, true).await? {
                open.push((wrapper, recipient));
            }
        }
        loop {
            let mut added = false;
            let mut still = Vec::new();
            for (wrapper, recipient) in open {
                if holds_set(&self.origin, facts, &holders, &wrapper).await? {
                    added |= holders.insert(recipient);
                } else {
                    still.push((wrapper, recipient));
                }
            }
            open = still;
            if !added {
                break;
            }
        }
        Ok(holders)
    }

    // The holders of `version` proven now: its signer and whoever a holder wrapped it to under its newest `av`. None
    // unless the record too is signed under its signer's newest `av`, or by this account when `own`.
    async fn signed_now(
        &self,
        version: Version,
        own: bool,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<BTreeSet<Holder>>, SyncError> {
        let Some(item) = self.versions.get(&version) else {
            return Ok(None);
        };
        let record = &item.value;
        let own = own && record.signer == self.me;
        let Check::Pass((signer, pin)) = signer_check(facts, record.signer, record.signer_av, own).await? else {
            return Ok(None);
        };
        if record.verify(&self.origin, &signer.ask).is_err()
            || !own && check_signed_under_newest(record.signer_av, pin.av).is_err()
        {
            return Ok(None);
        }
        let signer = Holder {
            account: signer.account,
            ik: signer.ik,
        };
        Ok(Some(self.wrapped_holders(version, signer, facts).await?.0))
    }

    // The lowest version with a wrap to this account whose wrapper and record verify. Its signer and this account are
    // its first holders. In a vault the version also goes back to its founders, and one that doesn't is passed over for
    // a later one that does (0163).
    async fn first_use(&self, facts: &mut dyn TeamFacts, progress: &mut Progress) -> Result<Joining, SyncError> {
        let mut joining = Joining::Unwrapped;
        let mut given = None;
        for (version, item) in &self.versions {
            let wraps: Vec<Item<Wrap>> = self
                .wraps
                .get(version)
                .into_iter()
                .flatten()
                .filter(|item| item.value.target.recipient == Recipient::Account(self.me))
                .cloned()
                .collect();
            if wraps.is_empty() {
                continue;
            }
            let said = self.join_at(item, &wraps, facts, progress).await?;
            if matches!(said, Joining::Takes(..)) {
                return Ok(said);
            }
            if self.for_keys_now(&wraps, facts).await? {
                joining = said;
                given = Some(*version);
            }
        }
        // A version that came later left this account out, so nobody who changes the key again brings it in.
        if joining == Joining::Unfounded && given < self.versions.keys().last().copied() {
            return Ok(Joining::Unwrapped);
        }
        Ok(joining)
    }

    // Whether one of these wraps to this account is for the identity key it has now. One from before a reset opens
    // nothing, whoever signed it, so it says nothing of what the account waits for.
    async fn for_keys_now(&self, wraps: &[Item<Wrap>], facts: &mut dyn TeamFacts) -> Result<bool, SyncError> {
        let Some(pin) = facts.pin(self.me).await? else {
            return Ok(true);
        };
        for wrap in wraps {
            let certificate = facts.certificate(self.me, wrap.value.target.recipient_version).await?;
            if certificate
                .as_ref()
                .is_none_or(|known| known.verifying().is_some_and(|known| known.ik == pin.ik))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn join_at(
        &self,
        item: &Item<VersionRecord>,
        wraps: &[Item<Wrap>],
        facts: &mut dyn TeamFacts,
        progress: &mut Progress,
    ) -> Result<Joining, SyncError> {
        let version = item.value.key.version;
        let signer = match signer_check(facts, item.value.signer, item.value.signer_av, true).await? {
            Check::Pass((certificate, _)) => certificate,
            Check::Wait => {
                progress.hold(item);
                return waits_for(facts, item.value.signer).await;
            }
            Check::Fail(error) => {
                progress.refuse(item, error);
                return Ok(Joining::Unfounded);
            }
        };
        if let Err(error) = item.value.verify(&self.origin, &signer.ask) {
            progress.refuse(item, error);
            return Ok(Joining::Unfounded);
        }
        let held = match self.founded(version, false, facts).await? {
            Founded::Unchecked => None,
            Founded::By(held) => Some(held),
            Founded::Waits(wait) => {
                progress.hold(item);
                return Ok(wait);
            }
            Founded::No => {
                progress.refuse(item, KeysError::NotHolder);
                return Ok(Joining::Unfounded);
            }
        };
        let mut joining = Joining::Unwrapped;
        for wrap in wraps {
            if let Some(held) = &held
                && let Check::Pass((wrapper, _)) =
                    signer_check(facts, wrap.value.wrapper.account, wrap.value.wrapper.av, true).await?
                && !holds_set(&self.origin, facts, held, &wrapper).await?
            {
                joining = Joining::Unfounded;
                progress.refuse(wrap, KeysError::NotHolder);
                continue;
            }
            match self.first_use_wrap(facts, &wrap.value).await? {
                Check::Pass(own) => {
                    let holders = BTreeSet::from([
                        Holder {
                            account: signer.account,
                            ik: signer.ik,
                        },
                        own,
                    ]);
                    return Ok(Joining::Takes(version, holders));
                }
                Check::Wait => {
                    joining = waits_for(facts, wrap.value.wrapper.account).await?;
                    progress.hold(wrap);
                }
                Check::Fail(error) => {
                    joining = Joining::Unfounded;
                    progress.refuse(wrap, error);
                }
            }
        }
        Ok(joining)
    }

    pub(crate) async fn joining(&self, facts: &mut dyn TeamFacts) -> Result<Joining, SyncError> {
        self.first_use(facts, &mut Progress::default()).await
    }

    // Whether `version` goes back to one a founder signed, and who held `version` on the way (0163): the vault's creator
    // or Owner, and on this device its own account too. The Owner may add whoever they compared. `for_anyone` asks it for someone new, who has only the first two. What only an open alert keeps
    // from it waits for the person to settle that one.
    async fn founded(
        &self,
        version: Version,
        for_anyone: bool,
        facts: &mut dyn TeamFacts,
    ) -> Result<Founded, SyncError> {
        let found = self.founded_as_told(version, for_anyone, facts).await?;
        if !matches!(found, Founded::No) {
            return Ok(found);
        }
        let mut settled = Settled::all(facts);
        if !matches!(
            self.founded_as_told(version, for_anyone, &mut settled).await?,
            Founded::By(_)
        ) {
            return Ok(Founded::No);
        }
        let alerts = settled.alerts;
        for account in &alerts {
            let mut settled = Settled::but(facts, *account);
            if !matches!(
                self.founded_as_told(version, for_anyone, &mut settled).await?,
                Founded::By(_)
            ) {
                return Ok(Founded::Waits(Joining::Alert(*account)));
            }
        }
        Ok(alerts
            .first()
            .map_or(Founded::No, |account| Founded::Waits(Joining::Alert(*account))))
    }

    async fn founded_as_told(
        &self,
        version: Version,
        for_anyone: bool,
        facts: &mut dyn TeamFacts,
    ) -> Result<Founded, SyncError> {
        let (creator, owner, people) = match &self.founders {
            Founders::Anyone => return Ok(Founded::Unchecked),
            Founders::Unread => return Ok(Founded::Waits(Joining::Waits)),
            Founders::Named { creator, owner, people } => (*creator, *owner, people),
        };
        let may_compare = !for_anyone && self.me == owner;
        let mut waits = None;
        for (from, item) in self.versions.range(..=version).rev() {
            let signer = item.value.signer;
            let known = facts.pin(signer).await?;
            let alert = known.is_some_and(|pin| pin.alert);
            let compared = may_compare && people.contains(&signer) && known.is_some_and(|pin| pin.compared);
            let founds = signer == owner || Some(signer) == creator;
            let founds_here = !for_anyone && !alert && (signer == self.me || compared);
            if !founds && !founds_here {
                continue;
            }
            match self.rooted(*from, version, facts).await? {
                Check::Pass(held) => return Ok(Founded::By(held)),
                Check::Wait => waits = Some(waits_for(facts, signer).await?),
                Check::Fail(_) => {}
            }
        }
        Ok(waits.map_or(Founded::No, Founded::Waits))
    }

    // Who held `version`, when it follows from `from` through holders alone and `from` is signed under the IK pinned for
    // its signer. An older IK doesn't count: at first use a server picks what comes before the pinned one, and an
    // endorsement says who comes after a key, never who came before it.
    async fn rooted(
        &self,
        from: Version,
        version: Version,
        facts: &mut dyn TeamFacts,
    ) -> Result<Check<BTreeSet<Holder>>, SyncError> {
        let no = || Check::Fail(KeysError::NotHolder);
        let Some(record) = self.version_record(from) else {
            return Ok(no());
        };
        let signer = match signer_check(facts, record.signer, record.signer_av, true).await? {
            Check::Pass((certificate, pin)) if certificate.ik == pin.ik => certificate,
            Check::Pass(_) => return Ok(no()),
            Check::Wait => return Ok(Check::Wait),
            Check::Fail(error) => return Ok(Check::Fail(error)),
        };
        if let Err(error) = record.verify(&self.origin, &signer.ask) {
            return Ok(Check::Fail(error));
        }
        let first = BTreeSet::from([Holder {
            account: signer.account,
            ik: signer.ik,
        }]);
        let chain = self.chain_from(from, first, facts).await?;
        Ok(chain
            .into_iter()
            .find(|link| link.version == version)
            .map_or_else(no, |link| Check::Pass(link.held)))
    }

    // Everyone who may have the newest version under the key pinned for them now: whoever signed it, wrapped it or was
    // given it, also by someone who replaced their key since. Someone who reset theirs has it no more, and an open alert
    // changes nothing. No signature is checked, so this only says whom to ask, never who holds a key. None while a
    // certificate is missing.
    pub(crate) async fn may_have_newest(
        &self,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<BTreeSet<AccountId>>, SyncError> {
        let mut facts = Settled::all(facts);
        let Some((newest, item)) = self.versions.last_key_value() else {
            return Ok(Some(BTreeSet::new()));
        };
        let mut named = BTreeSet::from([(item.value.signer, item.value.signer_av)]);
        for wrap in self.wraps.get(newest).into_iter().flatten() {
            named.insert((wrap.value.wrapper.account, wrap.value.wrapper.av));
            if let Recipient::Account(account) = wrap.value.target.recipient {
                named.insert((account, wrap.value.target.recipient_version));
            }
        }
        let mut holders = Vec::new();
        for (account, av) in named {
            match recipient_certificate(&mut facts, account, av).await? {
                Check::Pass(certificate) => holders.push(Holder {
                    account,
                    ik: certificate.ik,
                }),
                Check::Wait => return Ok(None),
                Check::Fail(_) => {}
            }
        }
        let mut accounts = BTreeSet::new();
        for holder in &holders {
            if self.may_hold(&mut facts, &holders, holder.account).await? {
                accounts.insert(holder.account);
            }
        }
        Ok(Some(accounts))
    }

    // `account_holds`, or the key an open alert offers is among `holders`: it may be theirs too.
    async fn may_hold(
        &self,
        facts: &mut Settled<'_>,
        holders: &[Holder],
        account: AccountId,
    ) -> Result<bool, SyncError> {
        if account_holds(&self.origin, facts, holders, account).await? {
            return Ok(true);
        }
        if !facts.alerts.contains(&account) {
            return Ok(false);
        }
        let offered = facts.chain(account).await?.last().map(|certificate| certificate.ik);
        Ok(holders
            .iter()
            .any(|holder| holder.account == account && Some(holder.ik) == offered))
    }

    // Whose signature the vault's Owner can check by comparing words: one of `among`, who signed the newest version, or
    // one it follows from, under the key pinned for them. An open alert doesn't hide them: comparing settles it.
    pub(crate) async fn comparable(
        &self,
        among: impl Fn(&AccountId) -> bool + Send,
        facts: &mut dyn TeamFacts,
    ) -> Result<Option<AccountId>, SyncError> {
        let mut facts = Settled::all(facts);
        let Some(newest) = self.versions.keys().last().copied() else {
            return Ok(None);
        };
        for (from, item) in self.versions.iter().rev() {
            if among(&item.value.signer)
                && let Check::Pass(_) = self.rooted(*from, newest, &mut facts).await?
            {
                return Ok(Some(item.value.signer));
            }
        }
        Ok(None)
    }

    // Whether `account` signed a version or a wrap with the key pinned for it now, or one that key replaced. Its app had
    // the key then, and one on a new computer may refuse it since. A wrap to it says less: its app may never have taken
    // that one.
    pub(crate) async fn has_used(&self, account: AccountId, facts: &mut dyn TeamFacts) -> Result<bool, SyncError> {
        let mut facts = Settled::all(facts);
        let signed = self
            .versions
            .values()
            .map(|item| (item.value.signer, item.value.signer_av));
        let wrapped = self
            .wraps
            .values()
            .flatten()
            .map(|item| (item.value.wrapper.account, item.value.wrapper.av));
        let used: BTreeSet<Version> = signed
            .chain(wrapped)
            .filter(|(by, _)| *by == account)
            .map(|(_, av)| av)
            .collect();
        let mut holders = Vec::new();
        for av in used {
            if let Check::Pass(certificate) = recipient_certificate(&mut facts, account, av).await? {
                holders.push(Holder {
                    account,
                    ik: certificate.ik,
                });
            }
        }
        self.may_hold(&mut facts, &holders, account).await
    }

    // Whether someone new to the vault could take the version in force, as far as this device can tell.
    pub(crate) async fn newcomers(&self, facts: &mut dyn TeamFacts) -> Result<Newcomers, SyncError> {
        let Some(version) = self.row.as_ref().map(|row| row.version) else {
            return Ok(Newcomers::Open);
        };
        if self.version_record(version).is_none() {
            return Ok(Newcomers::Open);
        }
        Ok(match self.founded(version, true, facts).await? {
            Founded::No => Newcomers::Closed,
            Founded::Waits(Joining::Alert(account)) => Newcomers::Alert(account),
            _ => Newcomers::Open,
        })
    }

    // The wrap a person confirmed, taken on first use: its wrapper's certificate and signature, under no holder rule.
    async fn first_use_wrap(&self, facts: &mut dyn TeamFacts, wrap: &Wrap) -> Result<Check<Holder>, SyncError> {
        let wrapper = match signer_check(facts, wrap.wrapper.account, wrap.wrapper.av, true).await? {
            Check::Pass((certificate, _)) => certificate,
            Check::Wait => return Ok(Check::Wait),
            Check::Fail(error) => return Ok(Check::Fail(error)),
        };
        let recipient = match recipient_certificate(facts, self.me, wrap.target.recipient_version).await? {
            Check::Pass(certificate) => certificate,
            Check::Wait => return Ok(Check::Wait),
            Check::Fail(error) => return Ok(Check::Fail(error)),
        };
        Ok(match wrap.verify(&self.origin, &recipient.aek, &wrapper.ask) {
            Ok(()) => Check::Pass(Holder {
                account: self.me,
                ik: recipient.ik,
            }),
            Err(error) => Check::Fail(error),
        })
    }

    // The version after the one held. A version that would advance and fails a check stops the device there, since
    // versions step by one and nothing above it can count until an owner or admin confirms it again.
    // `take` is false while a restore stop waits: the version is judged, and a failure stops the team as a catch-up,
    // but a version that passes waits for the restore flow.
    // `waiting` is true while the evidence for the held version's holders is incomplete: a version above whose signer
    // is no holder yet is then held rather than refused, as an object waiting on a certificate is (0056, Rollback).
    async fn step(
        &mut self,
        facts: &mut dyn TeamFacts,
        progress: &mut Progress,
        take: bool,
        waiting: bool,
    ) -> Result<bool, SyncError> {
        let Some(row) = self.row.clone() else { return Ok(false) };
        let Ok(next) = row.version.next() else { return Ok(false) };
        let Some(item) = self.versions.get(&next).cloned() else {
            return Ok(false);
        };
        let record = &item.value;
        let (signer, pin) = match usable_signer(facts, record.signer, record.signer_av).await? {
            Check::Pass(found) => found,
            Check::Wait => {
                progress.hold(&item);
                return Ok(false);
            }
            Check::Fail(error) => {
                self.stop(&item.record_id, error, progress);
                return Ok(false);
            }
        };
        let refusal = match record.verify(&self.origin, &signer.ask) {
            Err(error) => Some(error),
            Ok(()) => match record.start {
                Start::Next => {
                    if holds(&self.origin, facts, &row.holders, &signer).await? {
                        check_signed_under_newest(record.signer_av, pin.av).err()
                    } else if waiting || row.holders.is_empty() {
                        progress.hold(&item);
                        return Ok(false);
                    } else {
                        Some(KeysError::NotHolder)
                    }
                }
                // A restart replaces a key a member holds, so a holder never takes one (0056, Teams, No holder left).
                Start::Over => {
                    if account_holds(&self.origin, facts, &row.holders, self.me).await? {
                        Some(KeysError::NotHolder)
                    } else {
                        check_signed_under_newest(record.signer_av, pin.av).err()
                    }
                }
            },
        };
        if let Some(error) = refusal {
            self.stop(&item.record_id, error, progress);
            return Ok(false);
        }
        if !take {
            return Ok(false);
        }
        // A device that held a version never takes another account's restart on first use: a server could withhold its
        // wrap and serve a version of an account it made up. It waits for the person to compare words (0064). A
        // restore wait meets the restart only once it cleared, so the push-back it waits for is not dropped.
        if record.start == Start::Over && record.signer != self.me {
            if let Some(row) = &mut self.row {
                row.stop(StoppedCause::RestartHeld);
            }
            progress.hold(&item);
            progress.events.push(TeamEvent::RestartHeld {
                version: next,
                signer: record.signer,
            });
            return Ok(false);
        }
        let event = match record.start {
            Start::Next => TeamEvent::Advanced { version: next },
            Start::Over => TeamEvent::Restarted { version: next },
        };
        let holders = BTreeSet::from([Holder {
            account: signer.account,
            ik: signer.ik,
        }]);
        let digest = record.digest(&self.origin)?;
        self.take(next, digest, holders);
        progress.events.push(event);
        Ok(true)
    }

    // The holders of the version held: its signer, then each recipient of a wrap a holder signed under its newest
    // `av`, until no wrap adds one. While the team is stopped nothing here runs, so its holders stay as they were.
    // True when some of the evidence still waits for a certificate, so a version above is not judged on it yet.
    async fn grow(&mut self, facts: &mut dyn TeamFacts, progress: &mut Progress) -> Result<bool, SyncError> {
        let Some(row) = self.row.clone() else { return Ok(false) };
        let mut holders: BTreeSet<Holder> = row.holders.iter().copied().collect();
        let imported = holders.is_empty();
        if imported {
            // A version an approval imported, with its record and no holders yet (0056, Approving a device, step 7).
            let Some(item) = self.versions.get(&row.version).cloned() else {
                return Ok(true);
            };
            match recipient_certificate(facts, item.value.signer, item.value.signer_av).await? {
                Check::Pass(signer) => {
                    holders.insert(Holder {
                        account: signer.account,
                        ik: signer.ik,
                    });
                }
                Check::Wait => {
                    progress.hold(&item);
                    return Ok(true);
                }
                Check::Fail(error) => {
                    progress.refuse(&item, error);
                    return Ok(true);
                }
            }
        }
        let wraps = self.wraps.get(&row.version).cloned().unwrap_or_default();
        let mut open: Vec<&Item<Wrap>> = wraps.iter().collect();
        let mut waiting = false;
        loop {
            let mut added = false;
            let mut still = Vec::new();
            for item in open {
                match wrap_check(&self.origin, facts, &holders, &item.value, true).await? {
                    WrapCheck::Holder(holder) => added |= holders.insert(holder),
                    WrapCheck::NotYet => still.push(item),
                    WrapCheck::Wait => {
                        waiting = true;
                        progress.hold(item);
                    }
                    WrapCheck::Fail(error) => progress.refuse(item, error),
                }
            }
            open = still;
            if !added {
                break;
            }
        }
        // A wrap held for a missing certificate may be the one that makes a wrapper a holder, so its wrapper's wraps
        // wait with it rather than being refused (0056, Rollback).
        for item in open {
            if waiting {
                progress.hold(item);
            } else {
                progress.refuse(item, KeysError::NotHolder);
            }
        }
        if imported {
            let (held, _) = self.held_at(row.version, holders.clone(), facts).await?;
            self.row = Some(row_with(&row, &holders));
            self.leave_unproven(held, facts).await?;
        } else {
            self.row = Some(row_with(&row, &holders));
        }
        self.grow_unproven(&holders, facts).await?;
        Ok(waiting)
    }

    // Whoever the unproven confirm under their newest `av` is as unproven as they are, until a holder's wrap proves one.
    async fn grow_unproven(&mut self, holders: &BTreeSet<Holder>, facts: &mut dyn TeamFacts) -> Result<(), SyncError> {
        let Some(version) = self.row.as_ref().map(|row| row.version) else {
            return Ok(());
        };
        if self.unproven.is_empty() {
            return Ok(());
        }
        let may_hold: BTreeSet<Holder> = holders.union(&self.unproven).copied().collect();
        let (may_hold, _) = self.wrapped(version, may_hold, facts).await?;
        self.unproven = may_hold.difference(holders).copied().collect();
        Ok(())
    }

    // A stopped device takes a later version only from an owner's or admin's re-confirming rotation: the version and
    // its wrap to this account both signed, under their signers' newest `av`, by holders it had accepted for the
    // version it stopped at. A wrap of that version it first sees now never makes a holder (S5-M2).
    async fn clear_stop(&mut self, facts: &mut dyn TeamFacts, progress: &mut Progress) -> Result<bool, SyncError> {
        let Some(row) = self.row.clone() else { return Ok(false) };
        let Ok(above) = row.version.next() else {
            return Ok(false);
        };
        let frozen: BTreeSet<Holder> = row.holders.iter().copied().collect();
        let candidates: Vec<Item<VersionRecord>> = self.versions.range(above..).map(|(_, item)| item.clone()).collect();
        for item in candidates {
            let record = &item.value;
            let (signer, pin) = match usable_signer(facts, record.signer, record.signer_av).await? {
                Check::Pass(found) => found,
                Check::Wait => {
                    progress.hold(&item);
                    continue;
                }
                Check::Fail(error) => {
                    progress.refuse(&item, error);
                    continue;
                }
            };
            if let Err(error) = record.verify(&self.origin, &signer.ask) {
                progress.refuse(&item, error);
                continue;
            }
            if !holds(&self.origin, facts, &row.holders, &signer).await? {
                progress.refuse(&item, KeysError::NotHolder);
                continue;
            }
            if let Err(error) = check_signed_under_newest(record.signer_av, pin.av) {
                progress.refuse(&item, error);
                continue;
            }
            // A restart replaces a key a member holds, so it never clears the stop of a device whose account held
            // the stopped version (0056, Teams, No holder left).
            if record.start == Start::Over && account_holds(&self.origin, facts, &row.holders, self.me).await? {
                progress.refuse(&item, KeysError::NotHolder);
                continue;
            }
            // Another account's restart is taken only after the person compares its signer's words, never as a
            // re-confirmation (0064).
            if record.start == Start::Over && record.signer != self.me {
                progress.hold(&item);
                continue;
            }
            let own_wraps: Vec<Item<Wrap>> = self
                .wraps
                .get(&record.key.version)
                .into_iter()
                .flatten()
                .filter(|wrap| wrap.value.target.recipient == Recipient::Account(self.me))
                .cloned()
                .collect();
            for wrap in &own_wraps {
                match wrap_check(&self.origin, facts, &frozen, &wrap.value, false).await? {
                    WrapCheck::Holder(own) => {
                        let holders = BTreeSet::from([
                            Holder {
                                account: signer.account,
                                ik: signer.ik,
                            },
                            own,
                        ]);
                        let version = record.key.version;
                        let digest = record.digest(&self.origin)?;
                        self.take(version, digest, holders);
                        if let Some(cleared) = self.row.clone() {
                            progress.cleared.push(Clearing {
                                stopped: row.clone(),
                                cleared,
                                wrap: wrap.value.clone(),
                                event: progress.events.len(),
                            });
                        }
                        progress.events.push(TeamEvent::Cleared { version });
                        return Ok(true);
                    }
                    WrapCheck::NotYet => progress.refuse(wrap, KeysError::NotHolder),
                    WrapCheck::Wait => progress.hold(wrap),
                    WrapCheck::Fail(error) => progress.refuse(wrap, error),
                }
            }
        }
        Ok(false)
    }

    // What arrived above the version the device ends on waits for the versions below it. A team this account was
    // never confirmed in holds nothing back: it has no version to wait from.
    fn hold_what_lies_ahead(&self, progress: &mut Progress) {
        let Some(row) = &self.row else { return };
        if row.state != KeyVersionState::Ok {
            return;
        }
        let Ok(above) = row.version.next() else { return };
        for (_, item) in self.versions.range(above..) {
            if !progress
                .refused
                .iter()
                .any(|refused| refused.record_id == item.record_id)
            {
                progress.hold(item);
            }
        }
        for (_, wraps) in self.wraps.range(above..) {
            for item in wraps {
                progress.hold(item);
            }
        }
    }
}

fn row_with(row: &KeyVersionRow, holders: &BTreeSet<Holder>) -> KeyVersionRow {
    KeyVersionRow {
        holders: holders.iter().copied().collect(),
        ..row.clone()
    }
}

// The newest `av` the chain named for each account so far, so a signature under an older one reads as a key its account
// had left.
fn note(used: &mut BTreeMap<AccountId, Version>, account: AccountId, av: Version) {
    let held = used.entry(account).or_insert(av);
    *held = (*held).max(av);
}

fn went_back(used: &BTreeMap<AccountId, Version>, account: AccountId, av: Version) -> bool {
    used.get(&account).is_some_and(|newest| av < *newest)
}

// A wrap to an account whose signature verifies under its wrapper's certificate at the `av` it names, whatever has
// happened to that account since, with the recipient it names.
pub(crate) async fn verified_wrap(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    wrap: &Wrap,
) -> Result<Option<Holder>, SyncError> {
    let Recipient::Account(recipient) = wrap.target.recipient else {
        return Ok(None);
    };
    let Check::Pass(recipient) = recipient_certificate(facts, recipient, wrap.target.recipient_version).await? else {
        return Ok(None);
    };
    let Some(wrapper) = facts
        .certificate(wrap.wrapper.account, wrap.wrapper.av)
        .await?
        .as_ref()
        .and_then(Certificate::verifying)
        .cloned()
    else {
        return Ok(None);
    };
    Ok(wrap
        .verify(origin, &recipient.aek, &wrapper.ask)
        .is_ok()
        .then_some(Holder {
            account: recipient.account,
            ik: recipient.ik,
        }))
}

fn is_catch_up_stop(row: &KeyVersionRow) -> bool {
    row.state == KeyVersionState::Stopped && row.stopped_cause == Some(StoppedCause::CatchUp)
}

// For what advances: a certificate missing or under an alert waits.
async fn usable_signer(
    facts: &mut dyn TeamFacts,
    account: AccountId,
    av: Version,
) -> Result<Check<(AccountCertificate, PinFacts)>, SyncError> {
    signer_check(facts, account, av, false).await
}

async fn waits_for(facts: &mut dyn TeamFacts, account: AccountId) -> Result<Joining, SyncError> {
    let alert = facts.pin(account).await?.is_some_and(|pin| pin.alert);
    Ok(if alert { Joining::Alert(account) } else { Joining::Waits })
}

// `historical` takes a certificate under a replaced IK when its `av` is below the newest known, for a wrap a person
// confirmed before its wrapper replaced its key, which still verifies (0056, Pins, Replace). Anything that advances
// never takes one: below the newest it is `keys.stale`, at or above it `keys.retired_ik`.
async fn signer_check(
    facts: &mut dyn TeamFacts,
    account: AccountId,
    av: Version,
    historical: bool,
) -> Result<Check<(AccountCertificate, PinFacts)>, SyncError> {
    let (certificate, retired) = match facts.certificate(account, av).await? {
        None | Some(Certificate::Alerted(_)) => return Ok(Check::Wait),
        Some(Certificate::Invalid(error)) => return Ok(Check::Fail(error)),
        Some(Certificate::Usable(certificate)) => (certificate, false),
        Some(Certificate::Retired(certificate)) => (certificate, true),
    };
    let Some(pin) = known_pin(facts, account).await? else {
        return Ok(Check::Wait);
    };
    if pin.alert {
        return Ok(Check::Wait);
    }
    if retired {
        if certificate.av >= pin.av {
            return Ok(Check::Fail(KeysError::RetiredIk));
        }
        if !historical {
            return Ok(Check::Fail(KeysError::Stale {
                held: pin.av.get(),
                offered: certificate.av.get(),
            }));
        }
    }
    Ok(Check::Pass((certificate, pin)))
}

// A recipient's certificate, for the AEK a wrap names and the IK its holder pair records. A recipient under an alert
// still becomes a holder: a holder wrapped to that key, and the alert keeps its own objects from counting.
async fn recipient_certificate(
    facts: &mut dyn TeamFacts,
    account: AccountId,
    av: Version,
) -> Result<Check<AccountCertificate>, SyncError> {
    Ok(match facts.certificate(account, av).await? {
        None => Check::Wait,
        Some(Certificate::Invalid(error)) => Check::Fail(error),
        Some(Certificate::Usable(certificate) | Certificate::Alerted(certificate)) => Check::Pass(certificate),
        // Under a replaced IK, only an `av` from before the replace is a real recipient.
        Some(Certificate::Retired(certificate)) => match known_pin(facts, account).await? {
            Some(pin) if certificate.av < pin.av => Check::Pass(certificate),
            _ => Check::Fail(KeysError::RetiredIk),
        },
    })
}

// `holders` are the ones the wrapper must be among. In `grow` they are the wrapped version's own, so a recipient already
// counted needs no second check; a stopped device's are another version's, so every wrap is checked in full.
async fn wrap_check(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    holders: &BTreeSet<Holder>,
    wrap: &Wrap,
    counted: bool,
) -> Result<WrapCheck, SyncError> {
    let Recipient::Account(recipient) = wrap.target.recipient else {
        return Ok(WrapCheck::Fail(KeysError::Encoding {
            what: "a team wrap to a device",
        }));
    };
    let recipient = match recipient_certificate(facts, recipient, wrap.target.recipient_version).await? {
        Check::Pass(certificate) => certificate,
        Check::Wait => return Ok(WrapCheck::Wait),
        Check::Fail(error) => return Ok(WrapCheck::Fail(error)),
    };
    let holder = Holder {
        account: recipient.account,
        ik: recipient.ik,
    };
    if counted && holders.contains(&holder) {
        return Ok(WrapCheck::Holder(holder));
    }
    let (wrapper, pin) = match usable_signer(facts, wrap.wrapper.account, wrap.wrapper.av).await? {
        Check::Pass(found) => found,
        Check::Wait => return Ok(WrapCheck::Wait),
        Check::Fail(error) => return Ok(WrapCheck::Fail(error)),
    };
    if !holds_set(origin, facts, holders, &wrapper).await? {
        return Ok(WrapCheck::NotYet);
    }
    if let Err(error) = check_signed_under_newest(wrap.wrapper.av, pin.av) {
        return Ok(WrapCheck::Fail(error));
    }
    Ok(match wrap.verify(origin, &recipient.aek, &wrapper.ask) {
        Ok(()) => WrapCheck::Holder(holder),
        Err(error) => WrapCheck::Fail(error),
    })
}

pub(crate) async fn holds(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    holders: &[Holder],
    signer: &AccountCertificate,
) -> Result<bool, SyncError> {
    let pairs: Vec<Holder> = holders
        .iter()
        .filter(|holder| holder.account == signer.account)
        .copied()
        .collect();
    if pairs.is_empty() {
        return Ok(false);
    }
    if pairs.iter().any(|holder| holder.ik == signer.ik) {
        return Ok(true);
    }
    let certificates = facts.chain(signer.account).await?;
    Ok(pairs
        .iter()
        .any(|holder| chain::matches(origin, holder, signer, &certificates)))
}

async fn holds_set(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    holders: &BTreeSet<Holder>,
    signer: &AccountCertificate,
) -> Result<bool, SyncError> {
    let holders: Vec<Holder> = holders.iter().copied().collect();
    holds(origin, facts, &holders, signer).await
}

// An account holds a version under its current IK: the one its pin follows, through its certificate at the pin's
// `av` when the IK changed by endorsed replaces since it became a holder.
pub(crate) async fn account_holds(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    holders: &[Holder],
    account: AccountId,
) -> Result<bool, SyncError> {
    let Some(pin) = known_pin(facts, account).await? else {
        return Ok(false);
    };
    if holders
        .iter()
        .any(|holder| holder.account == account && holder.ik == pin.ik)
    {
        return Ok(true);
    }
    match facts.certificate(account, pin.av).await? {
        Some(Certificate::Usable(current)) if current.ik == pin.ik => holds(origin, facts, holders, &current).await,
        _ => Ok(false),
    }
}

// Verifying only: a certificate under a replaced IK or an open alert still verifies what it signed.
pub(crate) async fn record_signed(
    origin: &Origin,
    facts: &mut dyn TeamFacts,
    record: &VersionRecord,
) -> Result<bool, SyncError> {
    Ok(facts
        .certificate(record.signer, record.signer_av)
        .await?
        .as_ref()
        .and_then(Certificate::verifying)
        .is_some_and(|signer| record.verify(origin, &signer.ask).is_ok()))
}
