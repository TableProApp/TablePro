// The conversion of a team's library while the server says `sealing` (0152, Conversion): the owner's device reads the rows
// itself, seals the ones it may without asking, lists the rest for Keep or Remove, and stops when the server asks for the
// same item twice. The rows on the server are the progress, so nothing of a conversion is kept past this run.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::secret_key::first_secret_key;

use super::super::library_seal::{CAPABILITY, TeamPush, has_copy, is_marker, is_sealed_body, is_team_data};
use super::super::push::{asks_again, next_rv};
use super::super::sealed;
use super::super::transfers::cut_off;
use super::super::{PassCtx, ServiceSync, begin};
use super::send::{Opened, Outgoing, Rows, SEND_ITEMS, Sent, envelopes_of, row_key};
use super::shown;
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{EpochId, RecordKey, ScopeName};
use crate::api::key_flows::RecordBody;
use crate::api::scopes::{LibraryState, Role, ScopeInfo};
use crate::api::state::{BaseRow, FloorCopy, Row, RowKey};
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
        self.tries.clear();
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

    fn stalled(&self) -> bool {
        matches!(&self.phase, TeamConversionPhase::Failed { code } if code == TeamLibraryError::ConversionStalled.code())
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
                self.answers.remove(&item.digest);
                self.refused
                    .insert(key.clone(), (item.digest.clone(), code.as_str().to_owned()));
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
}

// Taken by an ordinary pull before the pin, and served now as it was then. The tag alone proves nothing: the server makes
// it.
fn as_taken(base: &BaseRow, record: &PulledRecord) -> bool {
    base.deleted.is_none() && base.tag == record.tag && base.fields.is_some() && base.fields == record.fields
}

fn step(known: &Known<'_>, rows: &Rows, kv: Version, job: &Job) -> Step {
    let Known {
        key,
        record,
        opened,
        floor,
        base,
    } = known;
    let digest = shown::digest(key, &record.tag, record.fields.as_ref());
    let copy = floor.as_ref().filter(|copy| has_copy(copy));
    let looks_sealed = record.fields.as_ref().is_some_and(is_sealed_body);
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
        }),
        None => Step::Later,
    };
    let ask = |reason| Step::Ask(shown::undecided(key, digest.clone(), fields, reason));
    if answer == Some(false) {
        return send(RecordBody::Deleted, false, envelopes_of(rows, key));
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
    let taken = floor.is_none() && !looks_sealed && base.as_ref().is_some_and(|base| as_taken(base, record));
    if taken || answer == Some(true) {
        return send(body, true, Vec::new());
    }
    ask(match opened {
        Some(Opened::NoKey | Opened::Broken) => TeamUndecidedReason::Unreadable,
        _ if floor.is_some() => TeamUndecidedReason::NoLocalCopy,
        _ if base.as_ref().is_some_and(|base| base.deleted.is_none()) => TeamUndecidedReason::Changed,
        _ => TeamUndecidedReason::NotOnThisDevice,
    })
}

// A row the conversion still has to reach: a live one from before the start, whatever its body looks like (0152,
// Conversion).
fn to_convert(scope: ScopeName, record: &PulledRecord, from: u64) -> bool {
    record.deleted.is_none()
        && is_team_data(scope, &record.kind)
        && !is_marker(scope, &record.kind)
        && record.service.as_ref().is_none_or(|meta| meta.revision <= from)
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
        if info.role != Some(Role::Owner) || state != Some(LibraryState::Sealing) {
            let sealed = info.role == Some(Role::Owner) && state == Some(LibraryState::Sealed);
            self.jobs(team, |jobs| {
                if sealed
                    && jobs
                        .get(&team)
                        .is_some_and(|job| job.done > 0 || job.phase != TeamConversionPhase::Paused)
                {
                    jobs.entry(team).and_modify(Job::finish);
                } else {
                    jobs.remove(&team);
                }
            });
            return Ok(());
        }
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
        let Err(error) = self.convert_some(ctx, info, team).await else {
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

    async fn convert_some(&self, ctx: &PassCtx, info: &ScopeInfo, team: TeamId) -> Result<(), SyncError> {
        let said = self.library_said(team).await?;
        if said.seal.state != LibraryState::Sealing {
            self.jobs(team, |jobs| {
                if said.seal.state == LibraryState::Sealed {
                    jobs.entry(team).and_modify(Job::finish);
                } else {
                    jobs.remove(&team);
                }
            });
            return Ok(());
        }
        let from = said.seal.sealed_from.ok_or(SyncError::Malformed {
            what: "a conversion with no `sealed_from`",
        })?;
        let mark = (ctx.body.epoch, from, said.unsealed);
        let rests = self.job(team, |job| {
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
        let Some(sends) = self.plan_conversion(info.scope, team, &rows, from, kv, mark).await? else {
            return Ok(());
        };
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
        self.job(team, Job::look_again);
        self.journal.pass_soon(PassReason::Person);
        Ok(())
    }

    // What goes up now, with the list the owner decides on brought up to date; None when nothing does.
    async fn plan_conversion(
        &self,
        scope: ScopeName,
        team: TeamId,
        rows: &Rows,
        from: u64,
        kv: Version,
        mark: (EpochId, u64, u64),
    ) -> Result<Option<Vec<ToSend>>, SyncError> {
        let todo: Vec<&PulledRecord> = rows.values().filter(|record| to_convert(scope, record, from)).collect();
        let sealed: Vec<&PulledRecord> = todo
            .iter()
            .copied()
            .filter(|record| record.fields.as_ref().is_some_and(is_sealed_body))
            .collect();
        let mut openings = self.open_rows(team, &sealed).await?.into_iter();
        let mut known = Vec::with_capacity(todo.len());
        let mut opened = HashMap::new();
        for record in &sealed {
            opened.insert(row_key(scope, record), openings.next());
        }
        let mut txn = begin(&self.state).await?;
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
        let (sends, soon) = self.job(team, |job| {
            if known.iter().any(|(key, ..)| job.applied.contains(key)) {
                job.stall();
                return (None, false);
            }
            let mut sends = Vec::new();
            let mut asks = Vec::new();
            let mut later = Vec::new();
            for (key, record, floor, base) in known {
                let known = Known {
                    opened: opened.get(&key).and_then(Option::as_ref),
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
                return (None, false);
            }
            if sends.is_empty() && later.is_empty() && asking {
                job.looked = Some(mark);
                job.turn(TeamConversionPhase::WaitingForDecisions);
                return (None, false);
            }
            job.turn(TeamConversionPhase::Converting);
            let soon = sends.is_empty() && !later.is_empty();
            (Some(sends).filter(|sends| !sends.is_empty()), soon)
        });
        if soon {
            self.journal.pass_soon(PassReason::Person);
        }
        Ok(sends)
    }
}
