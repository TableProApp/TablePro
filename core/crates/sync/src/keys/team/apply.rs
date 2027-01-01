// What a pull brings into a team (0056, Rollback, In order and Snapshots) and what the device decides on its roster.

use std::collections::BTreeMap;

use tablepro_keys::KeysError;
use tablepro_keys::body::{KeyBody, KeyObject};
use tablepro_keys::cert::AccountCertificate;
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version, WrapPurpose};
use tablepro_keys::record_id::{KeyKind, KeyRecordId};
use tablepro_keys::wrap::{Recipient, device_target};

use super::book::{Progress, TeamBook, TeamEvent, record_signed};
use super::service_facts::{FactsCache, ServiceFacts};
use super::{roster, secrets};
use crate::api::error::SyncError;
use crate::api::ids::{EpochId, ScopeName};
use crate::api::key_flows::{ArrivalOrder, KeyApplied, KeyArrival, KeyNoticeKind, RefusedObject, Roster, VaultMaker};
use crate::api::state::{
    KeyVersionRow, KeyVersionState, PendingFlow, Row, RowKey, RowRange, StateTxn, StoppedCause, Table,
};
use crate::api::transport::{PulledRecord, RejectedCode};
use crate::engine::Backoff;
use crate::keys::KeyService;

// What the commit of one call changed, told to the engine and the app once it landed.
#[derive(Default)]
struct Outcome {
    events: Vec<TeamEvent>,
    conflict: bool,
    superseded: bool,
    epoch: Option<EpochId>,
}

// A rotation a roster read made that the server refused: the version in force then, and the back-off before a roster
// read tries again at that version.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RefusedRotation {
    version: Option<Version>,
    backoff: Backoff,
    until_us: i64,
}

// What judging a team again inside another flow's commit changed.
pub(crate) struct TeamJudged {
    team: TeamId,
    events: Vec<TeamEvent>,
    epoch: Option<EpochId>,
}

impl TeamJudged {
    pub(super) fn joined(&self) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, TeamEvent::Joined { .. }))
    }
}

fn parse(record: &PulledRecord) -> Result<KeyObject, KeysError> {
    let fields = record.fields_json.as_deref().ok_or(KeysError::Encoding {
        what: "a key object with no fields",
    })?;
    KeyObject::parse(record.kind.as_str(), &record.record_id, fields.as_bytes())
}

// The records a call takes, each parsed. A snapshot carries no order: its certificates go to the pins first, each
// account's in ascending `av` so an endorsement is held before the replace it follows, then its versions are judged
// as one set.
fn arrival_order(arrival: &KeyArrival) -> Vec<(&PulledRecord, Result<KeyObject, KeysError>)> {
    let mut parsed: Vec<(&PulledRecord, Result<KeyObject, KeysError>)> = arrival
        .records
        .iter()
        .filter(|record| record.deleted.is_none())
        .map(|record| (record, parse(record)))
        .collect();
    if arrival.order == ArrivalOrder::Snapshot {
        parsed.sort_by_key(|(_, object)| match object {
            Ok(KeyObject {
                id: KeyRecordId::Member { account, av },
                ..
            }) => (0, Some((*account, *av))),
            _ => (1, None),
        });
    }
    parsed
}

fn brings_a_key(records: &[(&PulledRecord, Result<KeyObject, KeysError>)]) -> bool {
    records
        .iter()
        .filter_map(|(_, object)| object.as_ref().ok())
        .any(|object| matches!(object.id, KeyRecordId::Version(_) | KeyRecordId::Wrap(_)))
}

// The certificates at the head of `records`, up to the first object of another kind.
fn certificates_from(records: &[(&PulledRecord, Result<KeyObject, KeysError>)]) -> Vec<AccountCertificate> {
    records
        .iter()
        .filter_map(|(_, object)| object.as_ref().ok())
        .map_while(|object| match (&object.id, &object.body) {
            (KeyRecordId::Member { account, av }, KeyBody::Member(body)) => Some(body.certificate(*account, *av)),
            _ => None,
        })
        .collect()
}

fn merge(into: &mut Progress, from: Progress) {
    let offset = into.events.len();
    into.cleared.extend(from.cleared.into_iter().map(|mut clearing| {
        clearing.event += offset;
        clearing
    }));
    into.events.extend(from.events);
    for refused in from.refused {
        if !into.refused.iter().any(|held| held.record_id == refused.record_id) {
            into.refused.push(refused);
        }
    }
    into.held = from.held;
}

impl KeyService {
    pub(super) async fn apply_team(&self, arrival: KeyArrival) -> Result<KeyApplied, SyncError> {
        let ScopeName::Team(team) = arrival.scope else {
            return Err(SyncError::NotAllowed {
                what: "apply team objects outside a team",
            });
        };
        // A stale file keeps what the server serves, so its rebuild sees the anchored versions, but takes no wrap until
        // the server showed every anchored pin and version (0054, A stale file). The commit that ends the rebuild
        // judges each team on what it kept meanwhile.
        let rebuilding = self.is_rebuilding();
        let mut txn = self.begin().await?;
        let mut book = self.load_team(&mut *txn, team).await?;
        let before = book.row().cloned();
        // A vault is joined once the roster read after these objects says who made it, not on an earlier one (0163).
        if before.is_none() {
            book.await_founders();
        }
        // The replay position: the newest version record the server served at or before each place, which the
        // honest server writes by, apart from the version this device verified. Only a pull moves it, from where the
        // engine says the page stands, never back from the one stored (0056, Rollback, In order; 0054, `scopes`).
        let stored = self.scope_row(&mut *txn, arrival.scope).await?.key_version;
        let mut in_force = arrival.in_force.max(stored);
        let mut own_member_av = self.own_member_av(&mut *txn, arrival.scope).await?;
        let mut served: BTreeMap<Version, KeyObject> = BTreeMap::new();
        let mut cache = FactsCache::default();
        let mut progress = Progress::default();
        let mut outcome = Outcome::default();
        // Versions, rings or wraps taken since the last advance. In order, a certificate or the next version record
        // is judged only after what came before it.
        let mut pending = false;
        let ordered = arrival_order(&arrival);
        // A pull that ends before its roster read leaves no older answer for an alert or an approval to join on.
        if before.is_none() && brings_a_key(&ordered) {
            self.rosters().forget_maker(team);
        }
        let mut in_run = false;
        for (at, (record, object)) in ordered.iter().enumerate() {
            let object = match object {
                Ok(object) => object,
                Err(error) => {
                    refuse(&mut progress, &record.record_id, error.clone());
                    continue;
                }
            };
            let boundary = matches!(object.id, KeyRecordId::Member { .. } | KeyRecordId::Version(_));
            if arrival.order == ArrivalOrder::InOrder && boundary && pending && !rebuilding {
                let step = self.advance_team(&mut *txn, &mut book, &mut cache).await?;
                merge(&mut progress, step);
                pending = false;
            }
            // The certificates that come one after the other are met together: the server copies all a person has when
            // they join, and only the newest is theirs now (0163).
            let certificate = matches!(object.id, KeyRecordId::Member { .. });
            if certificate && !in_run {
                self.pin_first_met(&mut *txn, arrival.scope, certificates_from(&ordered[at..]))
                    .await?;
            }
            in_run = certificate;
            self.take_object(&mut *txn, &mut book, &mut cache, object, &mut progress, &mut outcome)
                .await?;
            let kept = !progress
                .refused
                .iter()
                .any(|refused| refused.record_id == record.record_id);
            if kept {
                self.note_served(&mut *txn, arrival.scope, object, record).await?;
            }
            match object.id {
                KeyRecordId::Member { account, av } => {
                    if kept && account == self.account() {
                        own_member_av = own_member_av.max(Some(av));
                    }
                }
                KeyRecordId::Version(key) => {
                    pending = true;
                    if kept {
                        served.insert(key.version, object.clone());
                        if arrival.order == ArrivalOrder::InOrder {
                            in_force = self
                                .replay(&mut *txn, &mut cache, arrival.scope, in_force, &served)
                                .await?;
                        }
                    }
                }
                KeyRecordId::Wrap(target) => {
                    pending = true;
                    if arrival.order == ArrivalOrder::InOrder
                        && target.recipient == Recipient::Account(self.account())
                        && own_member_av.is_some_and(|newest| target.recipient_version < newest)
                        && in_force.is_none_or(|version| target.version >= version)
                    {
                        // A wrap of the version in force to an `av` this account had left when the team showed its
                        // newer certificate: a teammate was kept on the old view (0056, Teams, A member checks what
                        // reaches it).
                        outcome.superseded = true;
                    }
                }
                _ => pending = true,
            }
        }
        if !rebuilding {
            let step = self.advance_team(&mut *txn, &mut book, &mut cache).await?;
            merge(&mut progress, step);
        }
        if arrival.order == ArrivalOrder::Snapshot {
            in_force = self
                .replay_past_refused(&mut *txn, &mut cache, arrival.scope, in_force, &served, book.row())
                .await?;
        }
        let mut applied = self
            .commit_team(txn, team, before.as_ref(), book, &mut outcome, progress)
            .await?;
        applied.in_force = in_force;
        Ok(applied)
    }

    // The replay over every version record of the team the server served this device, as a pull replays those its pages
    // serve. A record this device wrote counts only once a pull served it back at its place.
    pub(super) async fn replay_served(
        &self,
        team: TeamId,
        from: Option<Version>,
    ) -> Result<Option<Version>, SyncError> {
        let scope = ScopeName::Team(team);
        let mut txn = self.begin().await?;
        let served: BTreeMap<Version, KeyObject> = self
            .held_objects(&mut *txn, scope, KeyKind::Version)
            .await?
            .into_iter()
            .filter(|held| held.applied && held.served.is_some())
            .filter_map(|held| match held.object.id {
                KeyRecordId::Version(key) => Some((key.version, held.object)),
                _ => None,
            })
            .collect();
        let book = self.load_team(&mut *txn, team).await?;
        let mut cache = FactsCache::default();
        self.replay_past_refused(&mut *txn, &mut cache, scope, from, &served, book.row())
            .await
    }

    // As `replay`, and past a version this device refuses for good, as one signed under another certificate after a
    // restore: up to the version it holds as current, where the server served the very record it verified, and on from
    // there. Only for a set, which is read as a snapshot: in a page's order a jump would leave what the page served
    // before it held apart (0119).
    async fn replay_past_refused(
        &self,
        txn: &mut dyn StateTxn,
        cache: &mut FactsCache,
        scope: ScopeName,
        in_force: Option<Version>,
        served: &BTreeMap<Version, KeyObject>,
        current: Option<&KeyVersionRow>,
    ) -> Result<Option<Version>, SyncError> {
        let in_force = self.replay(&mut *txn, &mut *cache, scope, in_force, served).await?;
        let Some(current) = current.filter(|row| Some(row.version) > in_force) else {
            return Ok(in_force);
        };
        let Some(record) = served.get(&current.version).and_then(KeyObject::version_record) else {
            return Ok(in_force);
        };
        if record.digest(self.origin())? != current.record {
            return Ok(in_force);
        }
        self.replay(txn, cache, scope, Some(current.version), served).await
    }

    // The replay position moves one version at a time, to each next version record served that verifies under its
    // signer's certificate, as the honest server writes them; a record far above or one no certificate signs leaves
    // it where it is.
    async fn replay(
        &self,
        txn: &mut dyn StateTxn,
        cache: &mut FactsCache,
        scope: ScopeName,
        mut in_force: Option<Version>,
        served: &BTreeMap<Version, KeyObject>,
    ) -> Result<Option<Version>, SyncError> {
        let mut facts = ServiceFacts {
            service: self,
            txn,
            scope,
            cache,
        };
        loop {
            let next = match in_force {
                Some(version) => version.next()?,
                None => Version::FIRST,
            };
            let Some(record) = served.get(&next).and_then(KeyObject::version_record) else {
                return Ok(in_force);
            };
            if !record_signed(self.origin(), &mut facts, &record).await? {
                return Ok(in_force);
            }
            in_force = Some(next);
        }
    }

    async fn own_member_av(&self, txn: &mut dyn StateTxn, scope: ScopeName) -> Result<Option<Version>, SyncError> {
        Ok(self
            .held_objects(txn, scope, KeyKind::Member)
            .await?
            .iter()
            .filter_map(|held| match held.object.id {
                KeyRecordId::Member { account, av } if account == self.account() => Some(av),
                _ => None,
            })
            .max())
    }

    // A restore wait that cleared in `txn`: the versions held above the one the team waited at are judged now, as a
    // pull judges them, so a restart that passed during the wait is held for the person's words and a next version
    // that passed is taken, instead of the row reading as current under the older key until another key object
    // arrives (0062, 0064). The events are told once `txn` committed.
    pub(crate) async fn judge_resumed_team(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
    ) -> Result<TeamJudged, SyncError> {
        // A stale file takes no wrap while it rebuilds, as `apply_team`; the commit that ends the rebuild judges the team.
        if self.is_rebuilding() {
            return Ok(TeamJudged {
                team,
                events: Vec::new(),
                epoch: None,
            });
        }
        let mut book = self.load_team(txn, team).await?;
        let before = book.row().cloned();
        let mut cache = FactsCache::default();
        let progress = self.advance_team(txn, &mut book, &mut cache).await?;
        let unproven = book.unproven();
        if let Some(row) = book.into_row() {
            self.put_team_row(txn, before.as_ref(), &row).await?;
            self.keep_unproven(txn, team, &row, unproven).await?;
        }
        Ok(TeamJudged {
            team,
            events: progress.events,
            epoch: None,
        })
    }

    // The team judged in `txn` on what it holds, as an arrival with nothing new would judge it: after a stale file's
    // rebuild, which took no wrap meanwhile, or once the person accepted a member's new key, which objects signed under
    // it waited for. The events are told once `txn` committed.
    pub(crate) async fn judge_team(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<TeamJudged, SyncError> {
        let mut book = self.load_team(txn, team).await?;
        let before = book.row().cloned();
        let mut cache = FactsCache::default();
        let progress = self.advance_team(txn, &mut book, &mut cache).await?;
        let mut outcome = Outcome::default();
        let progress = self
            .settle_team(txn, team, before.as_ref(), book, &mut outcome, progress)
            .await?;
        Ok(TeamJudged {
            team,
            events: progress.events,
            epoch: outcome.epoch,
        })
    }

    pub(crate) async fn tell_judged(&self, judged: &TeamJudged) -> Result<(), SyncError> {
        let outcome = Outcome {
            events: judged.events.clone(),
            epoch: judged.epoch,
            ..Outcome::default()
        };
        self.tell(judged.team, &outcome).await
    }

    async fn advance_team(
        &self,
        txn: &mut dyn StateTxn,
        book: &mut TeamBook,
        cache: &mut FactsCache,
    ) -> Result<Progress, SyncError> {
        let scope = book.scope();
        let mut facts = ServiceFacts {
            service: self,
            txn,
            scope,
            cache,
        };
        let mut progress = Progress::default();
        if book.row().is_none() {
            book.join(&mut facts, &mut progress).await?;
        }
        // One it joined can be out of reach too, and a version above that one start over, which Advancing judges.
        while secrets::out_of_reach(self, book, &mut facts).await? {
            let held = book.row().map(|row| row.version);
            let Some(rejoined) = book.rejoin(&mut facts).await? else {
                break;
            };
            merge(&mut progress, rejoined);
            if book.row().map(|row| row.version) == held {
                return Ok(progress);
            }
        }
        let step = book.advance(&mut facts).await?;
        merge(&mut progress, step);
        Ok(progress)
    }

    async fn take_object(
        &self,
        txn: &mut dyn StateTxn,
        book: &mut TeamBook,
        cache: &mut FactsCache,
        object: &KeyObject,
        progress: &mut Progress,
        outcome: &mut Outcome,
    ) -> Result<(), SyncError> {
        let scope = book.scope();
        let record_id = object.id.to_wire();
        // An object that is no key object of this team, or a certificate its own IK does not sign, is never kept, so
        // it can neither take an id a real object needs nor be pushed back after a restore.
        if let Err(error) = book.check_shape(object) {
            refuse(progress, &record_id, error);
            return Ok(());
        }
        if let (KeyRecordId::Member { account, av }, KeyBody::Member(body)) = (&object.id, &object.body)
            && let Err(error) = body.certificate(*account, *av).verify(self.origin())
        {
            refuse(progress, &record_id, error);
            return Ok(());
        }
        // At the version held only the anchored record counts, so another is never kept where it would take the
        // anchored record's id (0056, Rollback, Per scope key).
        if let (Some(row), Some(record)) = (book.row(), object.version_record())
            && record.key.version == row.version
            && record.digest(self.origin())? != row.record
        {
            refuse(progress, &record_id, KeysError::Conflict);
            outcome.conflict = true;
            return Ok(());
        }
        match self.hold_object(txn, scope, object, true).await {
            Ok(()) => {}
            Err(SyncError::Keys(KeysError::Conflict)) => {
                refuse(progress, &record_id, KeysError::Conflict);
                outcome.conflict = true;
                return Ok(());
            }
            Err(other) => return Err(other),
        }
        match (&object.id, &object.body) {
            (KeyRecordId::Member { account, av }, KeyBody::Member(body)) => {
                let certificate = body.certificate(*account, *av);
                match self.offer_certificate(txn, scope, &certificate).await {
                    Ok(_) => {}
                    Err(SyncError::Keys(error)) => refuse(progress, &record_id, error),
                    Err(other) => return Err(other),
                }
                cache.learn(&certificate);
            }
            _ => {
                if let Err(error) = book.insert(object, true) {
                    refuse(progress, &record_id, error);
                }
            }
        }
        Ok(())
    }

    async fn commit_team(
        &self,
        mut txn: Box<dyn StateTxn>,
        team: TeamId,
        before: Option<&KeyVersionRow>,
        book: TeamBook,
        outcome: &mut Outcome,
        progress: Progress,
    ) -> Result<KeyApplied, SyncError> {
        let progress = self
            .settle_team(&mut *txn, team, before, book, outcome, progress)
            .await?;
        txn.commit().await?;
        outcome.events.extend(progress.events);
        self.tell(team, outcome).await?;
        Ok(KeyApplied {
            in_force: None,
            held: progress.held.into_iter().collect(),
            refused: progress.refused,
        })
    }

    // The team's row as the book left it, in `txn`.
    async fn settle_team(
        &self,
        txn: &mut dyn StateTxn,
        team: TeamId,
        before: Option<&KeyVersionRow>,
        book: TeamBook,
        outcome: &mut Outcome,
        progress: Progress,
    ) -> Result<Progress, SyncError> {
        let scope = ScopeName::Team(team);
        let mut unproven = book.unproven();
        let mut after = book.into_row();
        let mut progress = progress;
        let mut prior = before.cloned();
        // A cleared catch-up stop moves only through the stop flow's check and write, which queues the withdrawal of
        // its report in this commit. One it does not take leaves the team where it stopped, with nothing after it.
        for clearing in std::mem::take(&mut progress.cleared) {
            match self
                .clear_catch_up_stop(&mut *txn, &clearing.stopped, clearing.cleared.clone(), &clearing.wrap)
                .await
            {
                Ok(()) => prior = Some(clearing.cleared),
                Err(SyncError::Keys(_) | SyncError::NotAllowed { .. }) => {
                    tracing::debug!(%scope, "a re-confirmation the stop check did not take");
                    progress.events.truncate(clearing.event);
                    after = Some(clearing.stopped);
                    unproven.clear();
                    break;
                }
                Err(other) => return Err(other),
            }
        }
        if let Some(row) = &mut after {
            if row.state == KeyVersionState::Ended && row.epoch.is_none() {
                row.epoch = self.scope_row(&mut *txn, scope).await?.epoch;
            }
            self.put_team_row(&mut *txn, prior.as_ref(), row).await?;
            self.keep_unproven(&mut *txn, team, row, unproven).await?;
            outcome.epoch = row.epoch;
        }
        Ok(progress)
    }

    // Once the commit landed: the engine's hooks, the notices, and the certificate copied in again after a superseded
    // wrap.
    async fn tell(&self, team: TeamId, outcome: &Outcome) -> Result<(), SyncError> {
        let scope = ScopeName::Team(team);
        for event in &outcome.events {
            match event {
                TeamEvent::Stopped { .. } => {
                    self.hooks().stop_scope(scope, StoppedCause::CatchUp);
                    self.raise_notice(KeyNoticeKind::ScopeStopped {
                        scope,
                        cause: StoppedCause::CatchUp,
                    })?;
                }
                TeamEvent::Cleared { .. } => self.hooks().resume_scope(scope),
                TeamEvent::Ended => {
                    self.hooks().end_scope(scope, outcome.epoch);
                    self.raise_notice(KeyNoticeKind::ScopeEnded { scope })?;
                }
                TeamEvent::Restarted { .. } => {
                    self.raise_notice(KeyNoticeKind::TeamKeyRestarted { team })?;
                }
                TeamEvent::RestartHeld { signer, .. } => {
                    self.hooks().stop_scope(scope, StoppedCause::RestartHeld);
                    self.raise_notice(KeyNoticeKind::RestartHeld { team, signer: *signer })?;
                }
                TeamEvent::Joined { .. } | TeamEvent::Advanced { .. } => {}
            }
        }
        if outcome.conflict {
            self.raise_notice(KeyNoticeKind::Conflict { scope })?;
        }
        if outcome.superseded {
            self.raise_notice(KeyNoticeKind::SupersededWrap { team })?;
            // The alarm reports the split; copying the certificate in again is what the member can add, and a failed
            // copy is retried when the roster is next read.
            let _ = self.publish_certificates(team, true).await;
        }
        Ok(())
    }

    pub(super) async fn decide_on_roster(&self, team: TeamId, mut roster: Roster) -> Result<(), SyncError> {
        // A roster read before the team's pull caught up is no evidence of anything (0051, `members`).
        if !roster.caught_up() {
            return Ok(());
        }
        self.judge_unread(team).await?;
        // The engine reads a team's roster again from the body the pass started with, as after a push conflict. A body
        // whose horizon is below this device's own rotation, in the epoch it was pushed in, was read before that
        // rotation met the mark, so its mark no longer stands. Revisions of another epoch say nothing (0051, Epochs).
        let met = self.met_rotations().get(&team).copied();
        let scope = {
            let mut txn = self.begin().await?;
            let mut scope = self.scope_row(&mut *txn, ScopeName::Team(team)).await?;
            let before_met = met.is_some_and(|met| {
                scope.epoch == Some(met.epoch) && scope.horizon.is_some_and(|horizon| horizon < met.revision)
            });
            if roster.rotation_due && before_met {
                roster.rotation_due = false;
                if scope.rotation_due {
                    scope.rotation_due = false;
                    txn.put(Row::Scope(scope.clone())).await?;
                    txn.commit().await?;
                }
            }
            scope
        };
        // Only for the row of a vault this device holds a version of. A join waits for an answer of its own pass.
        if roster.vault() == Some(VaultMaker::Unread)
            && self.team_version(team).await?.is_some()
            && let Some(maker) = self
                .rosters()
                .get(team)
                .filter(|before| before.epoch() == roster.epoch())
                .and_then(|before| before.vault())
        {
            roster = roster.made_by(maker);
        }
        self.rosters().put(team, roster.clone());
        if !crate::keys::roster_in_epoch(&roster, &scope) {
            return Ok(());
        }
        self.judge_unjoined(team).await?;
        self.end_unconfirmable_stop(team, &roster).await?;
        {
            let mut txn = self.begin().await?;
            if self.second_change_waits(&mut *txn).await? {
                return Ok(());
            }
        }
        if self.own_account_in_team_missing(team).await? {
            self.publish_certificates(team, false).await?;
        }
        self.start_requested(team).await?;
        self.confirm_added(team, &roster).await?;
        let owed = {
            let mut txn = self.begin().await?;
            self.owes_rotation(&mut *txn, team).await?
        };
        let anew = self.founds_anew(team, &roster).await?;
        let due = owed || roster.rotation_due || anew;
        if due && self.may_rotate_unprompted(team, &roster, anew).await? {
            let version = self.team_version(team).await?;
            if self.rotation_backs_off(team, version) {
                return Ok(());
            }
            let written = if self.awaits_proof(team, &[]).await? {
                self.copy_to_new_keys(team).await
            } else {
                let left_out = if anew {
                    self.left_out_anew(team, &roster).await?
                } else {
                    Vec::new()
                };
                self.rotate(team, &left_out).await
            };
            match written {
                // Another holder's rotation landed first and met the mark.
                Ok(())
                | Err(SyncError::Rejected {
                    code: RejectedCode::CreateOnly,
                }) => {
                    self.refused_rotations().remove(&team);
                }
                Err(error @ SyncError::Rejected { .. }) => {
                    self.refuse_rotation(team, version);
                    return Err(error);
                }
                Err(other) => return Err(other),
            }
        }
        Ok(())
    }

    // One try: after a failure the next pass changes the key once the server says it is due.
    pub(super) async fn rotate_after_removal(&self, team: TeamId, account: AccountId) -> Result<(), SyncError> {
        let mut roster = {
            let mut txn = self.begin().await?;
            match self.current_roster(&mut *txn, team).await? {
                Some(roster) => roster,
                None => return Ok(()),
            }
        };
        roster.members.retain(|member| member.account != account);
        let anew = self.founds_anew(team, &roster).await?;
        if !self.may_rotate_unprompted(team, &roster, anew).await? || self.awaits_proof(team, &[account]).await? {
            return Ok(());
        }
        let mut left_out = if anew {
            self.left_out_anew(team, &roster).await?
        } else {
            Vec::new()
        };
        left_out.push(account);
        self.rotate(team, &left_out).await
    }

    // A version whose holders were never read, as an approval left one before its merge judged the teams (E2E W12), is
    // judged on the key objects the device holds, since the team may send none for a long time. A stale file judges its
    // teams when its rebuild ends.
    async fn judge_unread(&self, team: TeamId) -> Result<(), SyncError> {
        if self.is_rebuilding() {
            return Ok(());
        }
        let mut txn = self.begin().await?;
        let unread = matches!(
            txn.get(&RowKey::KeyVersion(ScopeName::Team(team), KeyPurpose::Team)).await?,
            Some(Row::KeyVersion(row)) if row.state == KeyVersionState::Ok && row.holders.is_empty()
        );
        if !unread {
            return Ok(());
        }
        let judged = self.judge_team(&mut *txn, team).await?;
        txn.commit().await?;
        self.tell_judged(&judged).await
    }

    pub(super) async fn team_version(&self, team: TeamId) -> Result<Option<Version>, SyncError> {
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, team).await?;
        Ok(book.row().map(|row| row.version))
    }

    // A refusal at this version waits out its back-off; a version that moved since is a new try.
    fn rotation_backs_off(&self, team: TeamId, version: Option<Version>) -> bool {
        let now = self.now_us();
        let mut refused = self.refused_rotations();
        match refused.get(&team) {
            Some(held) if held.version == version => now < held.until_us,
            Some(_) => {
                refused.remove(&team);
                false
            }
            None => false,
        }
    }

    fn refuse_rotation(&self, team: TeamId, version: Option<Version>) {
        let now = self.now_us();
        let mut refused = self.refused_rotations();
        let held = refused
            .entry(team)
            .and_modify(|held| {
                if held.version != version {
                    *held = RefusedRotation {
                        version,
                        backoff: Backoff::STANDARD,
                        until_us: now,
                    };
                }
            })
            .or_insert(RefusedRotation {
                version,
                backoff: Backoff::STANDARD,
                until_us: now,
            });
        let wait_us = i64::try_from(held.backoff.failed(None))
            .unwrap_or(i64::MAX)
            .saturating_mul(1_000);
        held.until_us = now.saturating_add(wait_us);
    }

    // A stopped team whose version no owner or admin on the roster held ends on the device, which withdraws its report
    // (0056, Teams, A stopped device).
    pub(crate) async fn end_unconfirmable_stop(&self, team: TeamId, roster: &Roster) -> Result<(), SyncError> {
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, team).await?;
        let Some(row) = book.row().cloned() else { return Ok(()) };
        // Only a catch-up stop waits on an owner's or admin's re-confirmation; a restore wait or a held restart
        // clears by its own event, whoever is on the roster (0062, 0064).
        if row.state != KeyVersionState::Stopped || row.stopped_cause != Some(StoppedCause::CatchUp) {
            return Ok(());
        }
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        if roster::someone_can_reconfirm(self.origin(), &mut facts, roster, &row.holders).await? {
            return Ok(());
        }
        let mut ended = row.clone();
        ended.state = KeyVersionState::Ended;
        ended.stopped_cause = None;
        ended.epoch = self.scope_row(&mut *txn, ScopeName::Team(team)).await?.epoch;
        self.put_team_row(&mut *txn, Some(&row), &ended).await?;
        txn.commit().await?;
        let outcome = Outcome {
            events: vec![TeamEvent::Ended],
            epoch: ended.epoch,
            ..Outcome::default()
        };
        self.tell(team, &outcome).await
    }

    async fn own_account_in_team_missing(&self, team: TeamId) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        let Some(own) = self.own_account(&mut *txn).await? else {
            return Ok(false);
        };
        let id = KeyRecordId::Member {
            account: self.account(),
            av: own.av,
        }
        .to_wire();
        Ok(self
            .held_object(&mut *txn, ScopeName::Team(team), KeyKind::Member, &id)
            .await?
            .is_none())
    }

    // Any holder rotates while the team is due, unless a removal review still has to choose whom the rotation leaves
    // out: this device's own account rotation that has not written this team yet, or another member's, which that
    // member's app writes. A team the flow already wrote waits for nothing, whatever other team keeps the flow open.
    // The device that rotated its own account and has no flow left for the team knows of no review, so it rotates. So
    // does one that waited for the person at this version, whom only they could tell that nobody is left (0108). One
    // that cannot open the version in force leaves the team to an owner or admin, who reads its report (0100).
    // `anew` is for a version nobody new can check (0163): the new device of a member who recovered refuses it too, so
    // their rotation never comes. It waits for nobody, and leaves out whom nothing vouches for any more.
    async fn may_rotate_unprompted(&self, team: TeamId, roster: &Roster, anew: bool) -> Result<bool, SyncError> {
        let mut txn = self.begin().await?;
        let pending = txn.scan(&RowRange::Table(Table::KeyPending)).await?;
        if pending.iter().any(|row| {
            matches!(
                row,
                Row::KeyPending(pending) if matches!(pending.flow, PendingFlow::AccountRotation { .. } | PendingFlow::OwedTeamSteps { .. })
                    && crate::keys::rotation::rotation_still_rotates(&pending.state, team)
            )
        }) {
            return Ok(false);
        }
        let book = self.load_team(&mut *txn, team).await?;
        let Some(row) = book.row().filter(|row| row.state == KeyVersionState::Ok) else {
            return Ok(false);
        };
        let waited = self.waited_here(&mut *txn, team, row.version).await?.is_some();
        let mut others = roster.clone();
        if waited || self.rotated_here(&mut *txn).await? {
            others.members.retain(|member| member.account != self.account());
        }
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        if !anew && roster::rotation_left_to_a_member(&book, &mut facts, &others).await? {
            return Ok(false);
        }
        // The next version is there and waits for the person.
        if book.held_behind_key_change(&mut facts).await?.is_some() {
            return Ok(false);
        }
        Ok(book.own_holds(&mut facts).await? && !secrets::out_of_reach(self, &book, &mut facts).await?)
    }

    // The device that rotated the account wrapped the new keys to itself, under its own DSK. Every other device has that
    // wrap from the one that rotated or approved it, so a certificate a server hides changes nothing here.
    pub(crate) async fn rotated_here(&self, txn: &mut dyn StateTxn) -> Result<bool, SyncError> {
        let (Some(own), Some(device)) = (self.own_account(txn).await?, self.device_keys().await?.current) else {
            return Ok(false);
        };
        let target = device_target(self.account(), WrapPurpose::Account, own.av, device.key_device);
        let id = KeyRecordId::Wrap(target).to_wire();
        let wrap = self
            .applied_object(txn, ScopeName::Personal, KeyKind::Wrap, &id)
            .await?
            .and_then(|object| object.wrap());
        let (dek, dsk) = (device.dek.public()?, device.dsk.public()?);
        Ok(wrap.is_some_and(|wrap| {
            wrap.wrapper.key_device == device.key_device && wrap.verify(self.origin(), &dek, &dsk).is_ok()
        }))
    }

    pub(super) async fn roster_of(&self, txn: &mut dyn StateTxn, team: TeamId) -> Result<Roster, SyncError> {
        self.current_roster(txn, team)
            .await?
            .ok_or(SyncError::TeamNotRead { what: "roster" })
    }
}

fn refuse(progress: &mut Progress, record_id: &str, error: KeysError) {
    if !progress.refused.iter().any(|held| held.record_id == record_id) {
        progress.refused.push(RefusedObject {
            record_id: record_id.to_owned(),
            error,
        });
    }
}
