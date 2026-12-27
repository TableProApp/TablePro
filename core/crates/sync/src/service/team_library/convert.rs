// The conversion of a team's library while the server says `sealing` (0152, Conversion): the owner's device reads the rows
// itself, seals the ones it may without asking, lists the rest for Keep or Remove, and stops when the server asks for the
// same item twice. The rows on the server are the progress, so nothing of a conversion is kept past this run.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::Kind;
use tablepro_records::secret_key::first_secret_key;

use super::super::library_seal::{CAPABILITY, TeamPush, has_copy, is_marker, is_sealed_body, is_team_data};
use super::super::push::{asks_again, next_rv};
use super::super::sealed;
use super::super::transfers::cut_off;
use super::super::{PassCtx, ServiceSync, begin};
use super::send::{Opened, Outgoing, Rows, SEND_ITEMS, Sent, envelopes_of, row_key};
use super::shown;
use super::{colliding_ids, library_kind};
use crate::adapters::approval;
use crate::adapters::fields::{Rule, get, members, set};
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{EpochId, RecordKey, ScopeName};
use crate::api::key_flows::RecordBody;
use crate::api::scopes::{LibraryState, LineageEpoch, Role, ScopeInfo, ServerLimits};
use crate::api::state::{BaseRow, FloorCopy, Row, RowKey, StateTxn};
use crate::api::team_encryption::{TeamConversion, TeamConversionPhase, TeamUndecidedItem, TeamUndecidedReason};
use crate::api::team_library::TeamLibraryError;
use crate::api::transport::{ChangeOutcome, LibraryReadiness, PulledRecord, RejectedCode, TransportError};
use crate::engine::retryable;

// What one pass sends before the rest of it goes on, so an edit made meanwhile waits for no whole library.
const PUSHES: usize = 5;
// How often a row may meet someone else's write, or the server may name rows it does not serve, before the job stops.
const TRIES: u32 = 3;

pub(super) struct Job {
    pub(super) phase: TeamConversionPhase,
    done: u32,
    left: u32,
    pub(super) undecided: Vec<TeamUndecidedItem>,
    // Keep or Remove, by the digest of the copy the owner saw.
    pub(super) answers: HashMap<String, bool>,
    applied: HashSet<RecordKey>,
    tries: HashMap<RecordKey, u32>,
    idle: u32,
    // Each copy the server or a limit refused once sealed, by its digest, and why.
    refused: HashMap<RecordKey, (String, String)>,
    // The epoch, `sealed_from` and count the list in `undecided` was read at.
    looked: Option<(EpochId, u64, u64)>,
    epoch: Option<EpochId>,
    restores: u32,
}

impl Job {
    pub(super) fn paused() -> Self {
        Self {
            phase: TeamConversionPhase::Paused,
            done: 0,
            left: 0,
            undecided: Vec::new(),
            answers: HashMap::new(),
            applied: HashSet::new(),
            tries: HashMap::new(),
            idle: 0,
            epoch: None,
            restores: 0,
            refused: HashMap::new(),
            looked: None,
        }
    }

    pub(super) fn view(&self) -> TeamConversion {
        TeamConversion {
            phase: self.phase.clone(),
            done: self.done,
            total: self.done.saturating_add(self.left),
            undecided: self.undecided.clone(),
        }
    }

    // Only the person starts it again after it stalled, so a server that asks without end gets no more than one more
    // copy of each row for each time they do.
    pub(super) fn resume(&mut self) {
        self.applied.clear();
        // What refused an item may have passed, as a full quota.
        self.refused.clear();
        self.tries.clear();
        self.restores = 0;
        self.idle = 0;
        self.look_again();
        self.phase = TeamConversionPhase::Converting;
    }

    pub(super) fn look_again(&mut self) {
        self.looked = None;
    }

    pub(super) fn finish(&mut self) {
        self.phase = TeamConversionPhase::Done;
        self.left = 0;
        self.undecided.clear();
        self.answers.clear();
    }

    // Pause stands whatever a pass already running makes of its rows.
    fn turn(&mut self, phase: TeamConversionPhase) {
        if self.phase != TeamConversionPhase::Paused {
            self.phase = phase;
        }
    }

    fn fail(&mut self, code: &str) {
        self.turn(TeamConversionPhase::Failed { code: code.to_owned() });
    }

    fn stall(&mut self) {
        self.fail(TeamLibraryError::ConversionStalled.code());
    }

    // A restored server holds rows in the clear that this run sent sealed, and lost them honestly. One that restores
    // without end stalls as one that asks without end.
    fn met(&mut self, epoch: EpochId) {
        let before = self.epoch.replace(epoch);
        if before.is_some() && before != self.epoch && self.restores < TRIES {
            self.restores += 1;
            self.applied.clear();
            self.tries.clear();
            self.done = 0;
            self.look_again();
        }
    }

    fn stalled(&self) -> bool {
        self.failed_as(&TeamLibraryError::ConversionStalled)
    }

    fn failed_as(&self, error: &TeamLibraryError) -> bool {
        matches!(&self.phase, TeamConversionPhase::Failed { code } if code == error.code())
    }

    // Whether the row may be tried once more.
    fn try_again(&mut self, key: &RecordKey) -> bool {
        let tries = self.tries.entry(key.clone()).or_default();
        *tries += 1;
        *tries < TRIES
    }

    // Whether the pass may go on to its next push.
    fn answered(&mut self, item: &ToSend, outcome: &ChangeOutcome) -> bool {
        let key = &item.write.key;
        match outcome {
            ChangeOutcome::Applied { .. } => {
                self.applied.insert(key.clone());
                self.done = self.done.saturating_add(1);
                self.left = self.left.saturating_sub(1);
                true
            }
            ChangeOutcome::Rejected {
                code: RejectedCode::RotationDue,
            } => {
                self.fail(TeamLibraryError::RotationDue.code());
                false
            }
            ChangeOutcome::Rejected { code } if *code != RejectedCode::Role && !asks_again(code) => {
                let code = code.as_str().to_owned();
                self.answers.remove(&item.digest);
                self.refused.insert(key.clone(), (item.digest.clone(), code.clone()));
                if self.phase != TeamConversionPhase::Paused {
                    let fields = match &item.write.body {
                        RecordBody::Fields(fields) => Some(fields),
                        RecordBody::Deleted => None,
                    };
                    let reason = TeamUndecidedReason::Refused { code };
                    self.undecided.push(shown::undecided(
                        key,
                        item.digest.clone(),
                        fields,
                        item.elsewhere,
                        reason,
                    ));
                }
                true
            }
            // The row, the team or its keys moved on, which the next pass reads first.
            _ => {
                let goes_on = self.try_again(key);
                if !goes_on {
                    self.stall();
                }
                goes_on
            }
        }
    }
}

#[derive(Default)]
pub(in crate::service) struct Conversions(Mutex<HashMap<TeamId, Job>>);

#[derive(Debug, Clone, PartialEq)]
struct ToSend {
    write: Outgoing,
    digest: String,
    elsewhere: bool,
}

#[derive(Debug, PartialEq)]
enum Step {
    Send(ToSend),
    Ask(TeamUndecidedItem),
    // The server has a newer copy than the floor's, which the next pull takes first.
    Later,
}

// One row with what this device knows of it.
struct Known<'a> {
    key: RecordKey,
    record: &'a PulledRecord,
    opened: Option<&'a Opened>,
    floor: Option<FloorCopy>,
    base: Option<BaseRow>,
    // What the owner's store lists under the id.
    stored: Option<&'a Value>,
    // Whether the owner refused a value of it; None when the review never asked, or they approved it all.
    refused: Option<bool>,
    // Another live item has the id in other case.
    twin: bool,
    epochs: &'a [LineageEpoch],
}

// Taken by an ordinary pull before the pin, served now as it was then, and in the owner's library with exactly those
// fields. The tag alone proves nothing: the server makes it. Nor does the base: a pull leaves one for an item it holds
// back, and for a value the owner refused.
fn as_seen(known: &Known<'_>) -> bool {
    let fields = known.record.fields.as_ref();
    known.floor.is_none()
        && !fields.is_some_and(is_sealed_body)
        && known.refused.is_none()
        && matches!((known.stored, fields), (Some(stored), Some(served)) if lists(&known.key, stored, served))
        && known.base.as_ref().is_some_and(|base| {
            base.deleted.is_none() && base.tag == known.record.tag && base.fields.as_ref() == fields
        })
}

// Whether the owner's copy shows everything the served one sets. A member a team drops, as startup commands, never goes up
// from the owner's own copy, so there it may stand alone; one that is served is asked about. `localOnly` may be served:
// Macs up to 0.92 publish it, every device drops it, and it only says how the writer's own computer keeps the connection.
pub(super) fn lists(key: &RecordKey, stored: &Value, served: &Value) -> bool {
    if stored == served {
        return true;
    }
    let Some(kind @ Kind::LibraryConnection) = key.kind.known() else {
        return false;
    };
    let (mut here, mut there) = (stored.clone(), served.clone());
    if there.get("localOnly").is_some_and(Value::is_boolean) {
        set(&mut there, "/localOnly", None);
        set(&mut here, "/localOnly", None);
    }
    for member in members(kind, key.scope, Some(stored), Some(served)) {
        if member.rule == Rule::Stays && get(Some(&there), &member.pointer).is_none() {
            set(&mut here, &member.pointer, None);
        }
    }
    here == there
}

// Whether the served row holds something else than this device's sealed copy and was written after it, as by a device
// that never saw the team encrypted once a restore took that back. A row the restore brought back is from an earlier
// epoch, and the sealed copy goes over it.
fn written_since(known: &Known<'_>, copy: &FloorCopy) -> bool {
    let fields = known.record.fields.as_ref();
    if known.opened.is_some() || (!copy.deleted && copy.fields.as_ref() == fields) {
        return false;
    }
    let place = |epoch: Option<EpochId>| known.epochs.iter().position(|held| Some(held.id) == epoch);
    let row = place(known.record.service.as_ref().map(|meta| meta.epoch));
    let ours = place(known.base.as_ref().and_then(|base| base.epoch));
    match (row, ours) {
        (Some(row), Some(ours)) => row > ours,
        _ => true,
    }
}

// Why the row waits for the owner, the reason that limits the answer most first.
fn why(known: &Known<'_>, elsewhere: bool) -> TeamUndecidedReason {
    match (known.opened, known.refused) {
        (Some(Opened::NoKey | Opened::Broken), _) => TeamUndecidedReason::Unreadable,
        (_, Some(true)) => TeamUndecidedReason::NotApplied,
        (_, Some(false)) => TeamUndecidedReason::WaitingForApproval,
        _ if elsewhere => TeamUndecidedReason::NewDestination,
        _ if known.floor.as_ref().is_some_and(|copy| !has_copy(copy)) => TeamUndecidedReason::NoLocalCopy,
        _ if known.stored.is_some() || known.floor.is_some() => TeamUndecidedReason::Changed,
        _ => TeamUndecidedReason::NotOnThisDevice,
    }
}

fn step(known: &Known<'_>, rows: &Rows, kv: Version, job: &Job) -> Step {
    let Known {
        key,
        record,
        opened,
        floor,
        twin,
        ..
    } = known;
    let digest = shown::digest(key, &record.tag, record.fields.as_ref());
    let copy = floor
        .as_ref()
        .filter(|copy| has_copy(copy) && !written_since(known, copy));
    let served = match opened {
        Some(Opened::Record(opened)) => opened.body.clone(),
        _ => RecordBody::Fields(record.fields.clone().unwrap_or(Value::Null)),
    };
    let body = match copy {
        Some(copy) if copy.deleted => RecordBody::Deleted,
        Some(copy) => RecordBody::Fields(copy.fields.clone().unwrap_or(Value::Null)),
        None => served,
    };
    let fields = match &body {
        RecordBody::Fields(fields) => Some(fields),
        RecordBody::Deleted => None,
    };
    let answer = job.answers.get(&digest).copied();
    let refused = job
        .refused
        .get(key)
        .filter(|(of, _)| *of == digest)
        .map(|(_, code)| code.clone())
        .or_else(|| {
            fields
                .and_then(first_secret_key)
                .map(|_| RejectedCode::SecretKey.as_str().to_owned())
        });
    let elsewhere = shown::goes_elsewhere(key, known.stored, fields);
    let send = |body: RecordBody, convert: bool, envelopes| match next_rv(floor.as_ref(), kv) {
        Some(rv) => Step::Send(ToSend {
            write: Outgoing {
                key: key.clone(),
                tag: Some(record.tag.clone()),
                rv,
                body,
                convert,
                envelopes,
            },
            digest: digest.clone(),
            elsewhere,
        }),
        None => Step::Later,
    };
    let ask = |reason| Step::Ask(shown::undecided(key, digest.clone(), fields, elsewhere, reason));
    if answer == Some(false) {
        return send(RecordBody::Deleted, false, envelopes_of(rows, key));
    }
    let seen = as_seen(known);
    if *twin && copy.is_none() && !seen {
        return ask(TeamUndecidedReason::SameId);
    }
    if let Some(code) = refused {
        return ask(TeamUndecidedReason::Refused { code });
    }
    if let Some(copy) = copy {
        return match opened {
            Some(Opened::Record(opened)) if (opened.kv, opened.rv) > (copy.kv, copy.rv) => Step::Later,
            _ => send(body, false, Vec::new()),
        };
    }
    if seen || answer == Some(true) {
        return send(body, true, Vec::new());
    }
    ask(why(known, elsewhere))
}

// A row the conversion still has to reach: a live one from before the start, whatever its body looks like (0152,
// Conversion).
fn to_convert(scope: ScopeName, record: &PulledRecord, from: u64) -> bool {
    record.deleted.is_none()
        && is_team_data(scope, &record.kind)
        && !is_marker(scope, &record.kind)
        && record.service.as_ref().is_none_or(|meta| meta.revision <= from)
}

// The live items whose ids differ from another's only in case. One the owner removed keeps its row, as a sealed deletion.
async fn twins(txn: &mut dyn StateTxn, scope: ScopeName, rows: &Rows) -> Result<HashSet<RecordKey>, SyncError> {
    let mut live = Vec::new();
    for record in rows.values().filter(|record| record.deleted.is_none()) {
        if let Some(library) = record.kind.known().and_then(library_kind) {
            live.push((library, record));
        }
    }
    let collided = colliding_ids(
        live.iter()
            .map(|(library, record)| (*library, record.record_id.as_str())),
    );
    let mut left = Vec::new();
    for (library, record) in live {
        if !collided.contains(&(library, record.record_id.to_lowercase())) {
            continue;
        }
        let key = row_key(scope, record);
        let floor = sealed::floor(txn, &key).await?.and_then(|floor| floor.copy);
        if !floor.is_some_and(|copy| copy.deleted) {
            left.push((library, key));
        }
    }
    let collided = colliding_ids(left.iter().map(|(library, key)| (*library, key.record_id.as_str())));
    Ok(left
        .into_iter()
        .filter(|(library, key)| collided.contains(&(*library, key.record_id.to_lowercase())))
        .map(|(_, key)| key)
        .collect())
}

impl ServiceSync {
    // Tells the app when what it shows of the conversion changed.
    pub(super) fn jobs<T>(&self, team: TeamId, change: impl FnOnce(&mut HashMap<TeamId, Job>) -> T) -> T {
        let (out, changed) = {
            let mut jobs = self
                .team_library
                .conversions
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let before = jobs.get(&team).map(Job::view);
            let out = change(&mut jobs);
            (out, before != jobs.get(&team).map(Job::view))
        };
        if changed && let Some(events) = &self.events {
            events.status_changed();
        }
        out
    }

    pub(super) fn job<T>(&self, team: TeamId, change: impl FnOnce(&mut Job) -> T) -> T {
        self.jobs(team, |jobs| change(jobs.entry(team).or_insert_with(Job::paused)))
    }

    // An answer in the review or to a conflict can settle an item that waits for Keep or Remove.
    pub(in crate::service) fn conversion_looks_again(&self, scope: ScopeName) {
        if let ScopeName::Team(team) = scope {
            self.jobs(team, |jobs| {
                jobs.entry(team).and_modify(Job::look_again);
            });
        }
    }

    pub(super) async fn library_said(&self, team: TeamId) -> Result<LibraryReadiness, SyncError> {
        let proof = self
            .keys
            .dpop_key()
            .await?
            .ok_or(SyncError::Transport(TransportError::DeviceNotApproved))?;
        Ok(self.transport.library(team, proof).await?)
    }

    // The owner's part of a pass, once the team's own edits went up. It never fails the pass but for a stop: what it met
    // shows in the phase, and a call the network cut off ends the pass as any other's does.
    pub(in crate::service) async fn convert_library(
        &self,
        ctx: &mut PassCtx,
        info: &ScopeInfo,
    ) -> Result<(), SyncError> {
        let ScopeName::Team(team) = info.scope else {
            return Ok(());
        };
        if self.team_library.attached.get().is_none() || self.team_library_off() {
            return Ok(());
        }
        let state = info
            .library
            .as_ref()
            .map(|library| library.state)
            .filter(|_| ctx.body.lists(CAPABILITY));
        let owns = info.role == Some(Role::Owner);
        let done = if owns && state == Some(LibraryState::Sealed) {
            let ran = self.jobs(team, |jobs| {
                jobs.get(&team).map(|job| {
                    let ran = job.done > 0 || job.phase != TeamConversionPhase::Paused;
                    (
                        ran,
                        job.phase == TeamConversionPhase::Done || job.failed_as(&TeamLibraryError::LeftInTheClear),
                    )
                })
            });
            match ran {
                Some((true, true)) => return Ok(()),
                Some((true, false)) => true,
                Some((false, _)) | None => {
                    self.jobs(team, |jobs| jobs.remove(&team));
                    return Ok(());
                }
            }
        } else if !owns || state != Some(LibraryState::Sealing) {
            self.jobs(team, |jobs| jobs.remove(&team));
            return Ok(());
        } else {
            false
        };
        // A restore put the team back to the middle of a conversion this run had finished.
        let stalled = self.job(team, |job| {
            if job.phase == TeamConversionPhase::Done {
                *job = Job::paused();
            }
            job.stalled()
        });
        if stalled {
            return Ok(());
        }
        let went = if done {
            self.finish_conversion(team, &ctx.body.limits).await
        } else {
            self.convert_some(ctx, info, team).await
        };
        let Err(error) = went else {
            return Ok(());
        };
        self.check_stop()?;
        tracing::debug!(code = error.code(), "a team's conversion waits");
        if cut_off(&error) || retryable(&error) {
            self.job(team, |job| job.turn(TeamConversionPhase::WaitingForNetwork));
            ctx.cut_off.push((info.scope, error));
        } else {
            self.job(team, |job| job.fail(error.code()));
        }
        Ok(())
    }

    // That the team is encrypted is the server's word, which the rows it serves have to bear out.
    pub(super) async fn finish_conversion(&self, team: TeamId, limits: &ServerLimits) -> Result<(), SyncError> {
        let scope = ScopeName::Team(team);
        let rows = self.served_rows(scope, limits).await?;
        let clear = rows.values().any(|record| {
            record.deleted.is_none()
                && is_team_data(scope, &record.kind)
                && !record.fields.as_ref().is_some_and(is_sealed_body)
        });
        self.job(team, |job| {
            job.finish();
            if clear {
                job.fail(TeamLibraryError::LeftInTheClear.code());
            }
        });
        Ok(())
    }

    async fn convert_some(&self, ctx: &PassCtx, info: &ScopeInfo, team: TeamId) -> Result<(), SyncError> {
        let said = self.library_said(team).await?;
        if said.seal.state != LibraryState::Sealing {
            if said.seal.state == LibraryState::Sealed {
                return self.finish_conversion(team, &ctx.body.limits).await;
            }
            self.jobs(team, |jobs| jobs.remove(&team));
            return Ok(());
        }
        let from = said.seal.sealed_from.ok_or(SyncError::Malformed {
            what: "a conversion with no `sealed_from`",
        })?;
        let mark = (ctx.body.epoch, from, said.unsealed);
        let rests = self.job(team, |job| {
            job.met(ctx.body.epoch);
            job.left = u32::try_from(said.unsealed).unwrap_or(u32::MAX);
            let waits = job.looked == Some(mark) && !job.undecided.is_empty();
            if waits {
                job.turn(TeamConversionPhase::WaitingForDecisions);
            }
            waits || job.phase == TeamConversionPhase::Paused
        });
        if rests {
            return Ok(());
        }
        let kv = match self.team_push(ctx, info).await? {
            TeamPush::Sealed(kv) => kv,
            TeamPush::Waits(code) | TeamPush::Undone(code) => {
                self.job(team, |job| job.fail(code));
                return Ok(());
            }
            TeamPush::Plain => return Ok(()),
        };
        let rows = self.served_rows(info.scope, &ctx.body.limits).await?;
        let Some(sends) = self.plan_conversion(info, team, &rows, from, kv, mark).await? else {
            return Ok(());
        };
        let mut landed = false;
        for batch in sends.chunks(SEND_ITEMS).take(PUSHES) {
            if self.job(team, |job| job.phase == TeamConversionPhase::Paused) {
                return Ok(());
            }
            let writes: Vec<Outgoing> = batch.iter().map(|item| item.write.clone()).collect();
            let outcomes = match self
                .send_sealed(team, ctx.body.epoch, kv, &ctx.body.limits, &writes)
                .await?
            {
                Sent::Answered(outcomes) => outcomes,
                // The next pass refills and reads the rows again.
                Sent::NewEpoch => return self.epoch_changed(info.scope).await,
            };
            landed |= outcomes
                .iter()
                .any(|outcome| matches!(outcome, ChangeOutcome::Applied { .. }));
            let goes_on = self.job(team, |job| {
                batch
                    .iter()
                    .zip(&outcomes)
                    .fold(true, |goes_on, (item, outcome)| job.answered(item, outcome) && goes_on)
            });
            if !goes_on {
                return Ok(());
            }
        }
        // Only a row the server took makes the next pass, so one that takes nothing gets no push it did not wait for.
        if landed {
            self.job(team, Job::look_again);
            self.journal.pass_soon(PassReason::Person);
        } else if sends.len() <= SEND_ITEMS * PUSHES {
            self.job(team, |job| {
                if !job.undecided.is_empty() {
                    job.turn(TeamConversionPhase::WaitingForDecisions);
                }
            });
        }
        Ok(())
    }

    async fn listed_items(&self, scope: ScopeName) -> Result<HashMap<RecordKey, Value>, SyncError> {
        let mut out = HashMap::new();
        for adapter in self.adapters.in_scope(scope) {
            let kind = adapter.kind();
            if library_kind(kind).is_none() {
                continue;
            }
            let records = adapter.records(scope).await?.records;
            out.extend(
                records
                    .into_iter()
                    .map(|record| (RecordKey::new(scope, kind, record.record_id), record.fields)),
            );
        }
        Ok(out)
    }

    // What goes up now, with the list the owner decides on brought up to date; None when nothing does.
    async fn plan_conversion(
        &self,
        info: &ScopeInfo,
        team: TeamId,
        rows: &Rows,
        from: u64,
        kv: Version,
        mark: (EpochId, u64, u64),
    ) -> Result<Option<Vec<ToSend>>, SyncError> {
        let scope = info.scope;
        let todo: Vec<&PulledRecord> = rows.values().filter(|record| to_convert(scope, record, from)).collect();
        let sealed: Vec<&PulledRecord> = todo
            .iter()
            .copied()
            .filter(|record| record.fields.as_ref().is_some_and(is_sealed_body))
            .collect();
        let mut openings = self.open_rows(team, &sealed).await?.into_iter();
        let stored = self.listed_items(scope).await?;
        let mut known = Vec::with_capacity(todo.len());
        let mut opened = HashMap::new();
        for record in &sealed {
            opened.insert(row_key(scope, record), openings.next());
        }
        let mut txn = begin(&self.state).await?;
        let approvals = approval::held_members(txn.as_mut(), scope).await?;
        let twins = twins(txn.as_mut(), scope, rows).await?;
        for record in todo {
            let key = row_key(scope, record);
            let floor = sealed::floor(txn.as_mut(), &key).await?.and_then(|floor| floor.copy);
            let base = match txn.get(&RowKey::Base(key.clone())).await? {
                Some(Row::Base(base)) => Some(base),
                _ => None,
            };
            known.push((key, record, floor, base));
        }
        drop(txn);
        let sends = self.job(team, |job| {
            if known.iter().any(|(key, ..)| job.applied.contains(key)) {
                job.stall();
                return None;
            }
            let mut sends = Vec::new();
            let mut asks = Vec::new();
            let mut later = Vec::new();
            for (key, record, floor, base) in known {
                let known = Known {
                    opened: opened.get(&key).and_then(Option::as_ref),
                    stored: stored.get(&key),
                    refused: approvals.refused(&key.kind, &key.record_id),
                    twin: twins.contains(&key),
                    epochs: &info.epochs,
                    key,
                    record,
                    floor,
                    base,
                };
                match step(&known, rows, kv, job) {
                    Step::Send(send) => sends.push(send),
                    Step::Ask(item) => asks.push(item),
                    Step::Later => later.push(known.key),
                }
            }
            let asking = !asks.is_empty();
            if job.phase != TeamConversionPhase::Paused {
                job.undecided = asks;
            }
            let mut goes_on = true;
            for key in &later {
                goes_on &= job.try_again(key);
            }
            if sends.is_empty() && later.is_empty() && !asking {
                job.idle += 1;
                goes_on = job.idle < TRIES;
            }
            if !goes_on {
                job.stall();
                return None;
            }
            if sends.is_empty() && later.is_empty() && asking {
                job.looked = Some(mark);
                job.turn(TeamConversionPhase::WaitingForDecisions);
                return None;
            }
            job.turn(TeamConversionPhase::Converting);
            Some(sends).filter(|sends| !sends.is_empty())
        });
        Ok(sends)
    }
}

#[cfg(test)]
mod tests {
    use tablepro_keys::encoding::TeamId;
    use uuid::Uuid;

    use super::*;

    fn json(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    fn key(kind: Kind) -> RecordKey {
        RecordKey::new(ScopeName::Team(TeamId(Uuid::from_u128(1))), kind, "a")
    }

    // A plain boolean at the top of a connection, and nothing else.
    #[test]
    fn the_only_member_that_may_differ_is_a_connection_s_local_only() {
        let here = json(r#"{"name": "a", "sshConfig": {"host": "b"}}"#);
        let connection = Kind::LibraryConnection;

        for served in [
            r#"{"name": "a", "sshConfig": {"host": "b"}}"#,
            r#"{"name": "a", "sshConfig": {"host": "b"}, "localOnly": true}"#,
            r#"{"name": "a", "sshConfig": {"host": "b"}, "localOnly": false}"#,
        ] {
            assert!(lists(&key(connection), &here, &json(served)), "{served}");
        }
        for served in [
            r#"{"name": "a", "sshConfig": {"host": "b"}, "localOnly": "true"}"#,
            r#"{"name": "a", "sshConfig": {"host": "b"}, "localOnly": 1}"#,
            r#"{"name": "a", "sshConfig": {"host": "b"}, "localOnly": null}"#,
            r#"{"name": "a", "sshConfig": {"host": "b"}, "localOnly": {"run": "x"}}"#,
            r#"{"name": "a", "sshConfig": {"host": "b", "localOnly": true}}"#,
            r#"{"name": "a", "sshConfig": {"host": "c"}, "localOnly": true}"#,
            r#"{"name": "a", "sshConfig": {"host": "b"}, "localonly": true}"#,
        ] {
            assert!(!lists(&key(connection), &here, &json(served)), "{served}");
        }
        let query = r#"{"name": "a", "sshConfig": {"host": "b"}, "localOnly": true}"#;
        assert!(!lists(&key(Kind::LibraryQuery), &here, &json(query)));
        let kept = json(r#"{"name": "a", "localOnly": false}"#);
        assert!(lists(
            &key(connection),
            &kept,
            &json(r#"{"name": "a", "localOnly": true}"#)
        ));
    }

    // What the owner's own copy sets and a team drops never went up, so nothing served is hidden from them.
    #[test]
    fn a_dropped_member_is_asked_about_only_where_the_server_serves_it() {
        let plain = json(r#"{"name": "a", "tunnelCommand": {"method": "custom"}}"#);
        let own = json(
            r#"{"name": "a", "startupCommands": "x", "localOnly": true,
                "tunnelCommand": {"method": "custom", "command": "ssh"}}"#,
        );
        let key = key(Kind::LibraryConnection);

        assert!(lists(&key, &own, &plain));
        assert!(lists(&key, &own, &own));
        assert!(!lists(&key, &plain, &own));
        let other = json(r#"{"name": "a", "startupCommands": "y", "tunnelCommand": {"method": "custom"}}"#);
        assert!(!lists(&key, &own, &other));
        assert!(!lists(&key, &own, &json(r#"{"name": "a"}"#)));
    }
}
