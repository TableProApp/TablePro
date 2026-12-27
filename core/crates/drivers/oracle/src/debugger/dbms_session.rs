use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::debug::{
    DebugCommand, DebugError, DebugFrame, DebugMechanism, DebugNotice, DebugPrivilege, DebugStop, DebugStopOutcome,
    DebugUnitKind, DebugValue, DebugVariable, DebugVariableKind,
};
use tokio::time::Instant;

use super::breakpoint_holds::BreakpointHolds;
use super::channel::{ChannelError, DebugChannel, Pieces, read_payload};
use super::dbms_statements::{self as statements, Event, PING_INTERVAL, Resume, Scope, ValueRequest};
use super::declaration_scan::{Declaration, DeclarationKind, DeclarationScan};
use super::engine::Engine;
use super::notices::Notices;
use super::routine_call::RoutineCall;
use super::run::{Phase, Run};
use super::support::{self, LineMap, SILENT_STOPS, STOP_BUDGET, STOP_CLEANUP};
use super::unit::Unit;

// Without a header line to stop at, how many calls to step into before giving the entry point up.
const ENTRY_STEPS: usize = 10_000;

// How long the target gets to answer an abort before it is killed.
const ABORT_WAIT: Duration = Duration::from_secs(1);

// How long the supervisor gets to let go of a target whose work is already settled.
const DETACH_WAIT: Duration = Duration::from_secs(1);

// What the supervisor last heard from the target. A wait whose answer never came, or did not read, leaves it unknown:
// the target may then wait for the supervisor while no step shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Position {
    Running,
    Paused,
    Unknown,
}

type Key = (Unit, u32);

struct State {
    position: Position,
    last_event: Option<Event>,
    placed: HashMap<Key, i64>,
    pending: Vec<Key>,
    holds: BreakpointHolds,
    line_maps: HashMap<Unit, Arc<LineMap>>,
    scans: HashMap<Unit, Arc<DeclarationScan>>,
    is_driving: bool,
}

// DBMS_DEBUG: the target runs the routine in debug mode and the supervisor drives it. Both are connections of ours, so
// it works through every transport, where JDWP needs the server to reach this computer. Oracle calls it deprecated
// since 12.2, and 23.26 still has it.
pub(super) struct DbmsDebugSession {
    run: Run,
    state: Mutex<State>,
}

struct VisibleFrame {
    unit: Unit,
    line: u32,
    subprogram: Option<String>,
    // GET_VALUE's number of the frame: 0 for the running one, else its place in the backtrace.
    value_frame: usize,
}

struct Driving<'a>(&'a DbmsDebugSession);

impl Drop for Driving<'_> {
    fn drop(&mut self) {
        self.0.state().is_driving = false;
    }
}

impl DbmsDebugSession {
    // DEBUG_ON takes effect after its own call, so the next PL/SQL the target runs is the routine.
    pub(super) async fn start(run: Run, breakpoints: &[(Unit, u32)]) -> Result<Arc<Self>, DebugError> {
        let session = Arc::new(Self {
            run,
            state: Mutex::new(State {
                position: Position::Running,
                last_event: None,
                placed: HashMap::new(),
                pending: Vec::new(),
                holds: BreakpointHolds::default(),
                line_maps: HashMap::new(),
                scans: HashMap::new(),
                is_driving: false,
            }),
        });
        let debug_id = [support::debug_id()?];
        session
            .run
            .target
            .execute(&statements::target_setup(), &debug_id)
            .await
            .map_err(refused)?;
        session.supervisor().execute(statements::OWN_SCHEMA, &[]).await?;
        session
            .supervisor()
            .execute(&statements::attach(), &debug_id)
            .await
            .map_err(refused)?;
        for (unit, line) in breakpoints {
            session.place(unit, *line, Some(*line)).await?;
        }
        session.keep_alive();
        Ok(session)
    }

    // The target aborts itself when the supervisor goes quiet, which is what ends it if the app goes away. PING keeps
    // it waiting while a person reads a pause.
    fn keep_alive(self: &Arc<Self>) {
        let session = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(PING_INTERVAL).await;
                let Some(session) = session.upgrade().filter(|session| !session.has_ended()) else {
                    return;
                };
                session.ping_if_paused().await;
            }
        });
    }

    async fn ping_if_paused(&self) {
        let is_waiting = {
            let state = self.state();
            state.position == Position::Paused && !state.is_driving
        };
        if is_waiting
            && !self.run.stop_requested()
            && let Err(error) = self.supervisor().execute(statements::PING, &[]).await
        {
            tracing::warn!(number = error.number, "the debugger's ping failed");
        }
    }

    fn supervisor(&self) -> &dyn DebugChannel {
        self.run.helper.as_ref()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn drive(&self) -> Driving<'_> {
        self.state().is_driving = true;
        Driving(self)
    }

    async fn drive_to_entry(&self) -> Result<DebugStop, DebugError> {
        let mut event = self.wait(Resume::Synchronize).await?;
        if !event.is_pause() {
            return self.conclude().await;
        }
        let entry = self.place_entry_breakpoints().await?;
        let pending = std::mem::take(&mut self.state().pending);
        for key in pending {
            let number = self.place_now(&key).await?;
            let mut state = self.state();
            match number {
                Some(number) => {
                    state.placed.insert(key, number);
                }
                None => {
                    state.holds.drop_line(key.1, &key.0);
                    drop(state);
                    self.run.notices.send(DebugNotice::BreakpointHasNoCode {
                        unit: key.0.described(),
                        line: key.1,
                    });
                }
            }
        }
        if entry.numbers.is_empty() {
            return self.step_to_entry(event).await;
        }
        for _ in 0..SILENT_STOPS {
            event = self.wait(Resume::ToBreakpoint).await?;
            if self.is_over(&event) || self.is_entry(&event, &entry) {
                break;
            }
        }
        if !self.is_over(&event) && !self.is_entry(&event, &entry) {
            return Err(self.entry_missed());
        }
        let temporary: Vec<i64> = {
            let state = self.state();
            let kept: Vec<i64> = state.placed.values().copied().collect();
            entry
                .numbers
                .iter()
                .copied()
                .filter(|number| !kept.contains(number))
                .collect()
        };
        if event.is_pause() && !temporary.is_empty() {
            self.supervisor()
                .execute(&statements::delete_breakpoints(&temporary), &[])
                .await?;
        }
        self.show_entry(event).await
    }

    fn is_over(&self, event: &Event) -> bool {
        !event.is_pause() || self.run.stop_requested()
    }

    fn entry_missed(&self) -> DebugError {
        DebugError::EntryMissed {
            name: self.run.entry_point.entry.subprogram.clone(),
        }
    }

    // The routine runs on from here only when a person says so.
    async fn show_entry(&self, event: Event) -> Result<DebugStop, DebugError> {
        if !self.is_over(&event) && event.location().is_none() {
            return Err(self.entry_missed());
        }
        self.settle(event).await
    }

    // A person's breakpoint on the same header line can be the number that answers.
    fn is_entry(&self, event: &Event, entry: &EntryBreakpoints) -> bool {
        event.is_direct_call()
            && (event.breakpoint.is_some_and(|number| entry.numbers.contains(&number))
                || event.location().is_some_and(|(unit, line)| {
                    *unit == self.run.entry_point.entry.unit && entry.lines.contains(&line)
                }))
    }

    // The header line of every overload with the entry point's name: a breakpoint there stops before the declarations
    // run.
    async fn place_entry_breakpoints(&self) -> Result<EntryBreakpoints, DebugError> {
        let entry = &self.run.entry_point.entry;
        let headers = match entry.is_packaged() {
            true => self.scan(&entry.unit).await?.header_lines(&entry.subprogram),
            false => vec![1],
        };
        let map = self.line_map(&entry.unit).await?;
        let mut placed = EntryBreakpoints::default();
        for header in headers {
            let Some(line) = map.lines.iter().copied().find(|line| *line >= header) else {
                continue;
            };
            placed.lines.insert(line);
            placed
                .numbers
                .extend(self.place_now(&(entry.unit.clone(), line)).await?);
        }
        Ok(placed)
    }

    async fn step_to_entry(&self, mut event: Event) -> Result<DebugStop, DebugError> {
        let entry = &self.run.entry_point.entry;
        for _ in 0..ENTRY_STEPS {
            if self.is_over(&event) {
                return self.conclude().await;
            }
            event = self.wait(Resume::IntoCall).await?;
            let reached = event.backtrace.last().is_some_and(|top| {
                let subprogram = top.subprogram.as_deref().map(str::to_uppercase);
                top.unit.as_ref() == Some(&entry.unit)
                    && (!entry.is_packaged() || subprogram.as_deref() == Some(entry.subprogram.as_str()))
            });
            if reached && event.is_direct_call() {
                return self.show_entry(event).await;
            }
        }
        Err(self.entry_missed())
    }

    // A stop in the anonymous block that called the entry point has nothing to show, so it runs on.
    async fn settle(&self, mut event: Event) -> Result<DebugStop, DebugError> {
        for _ in 0..SILENT_STOPS {
            if self.is_over(&event) {
                return self.conclude().await;
            }
            if let Some(location) = event.location().map(|(unit, line)| unit.at(line)) {
                self.state().last_event = Some(event);
                return match self.run.pause() {
                    true => Ok(DebugStop::Paused(location)),
                    false => self.conclude().await,
                };
            }
            event = self.wait(Resume::ToBreakpoint).await?;
        }
        Err(DebugError::UnreadableAnswer)
    }

    // One wait of the supervisor is short. Between two, a stop or the end of the routine's call is seen, which a
    // SYNCHRONIZE after the target finished would wait out. A routine may run for hours, so only the pace is limited,
    // and a server that answers at once does not set it.
    async fn wait(&self, how: Resume) -> Result<Event, DebugError> {
        let mut asked = Instant::now();
        let mut event = self.resume(how).await?;
        while event.timed_out() {
            if self.run.is_stopped() || self.run.call().is_none_or(|call| call.has_ended()) {
                return Ok(event);
            }
            tokio::time::sleep_until(asked + statements::SUPERVISOR_TIMEOUT).await;
            asked = Instant::now();
            event = self.resume(Resume::Synchronize).await?;
        }
        if event.is_pause() && self.run.stop_requested() && !self.run.is_stopped() {
            event = self.resume(Resume::Abort).await?;
        }
        Ok(event)
    }

    async fn resume(&self, how: Resume) -> Result<Event, DebugError> {
        self.state().position = Position::Unknown;
        let mut event = Event::read(read_payload(self.supervisor(), &statements::resume(how), &[]).await?)?;
        self.state().position = match event.is_pause() {
            true => Position::Paused,
            false => Position::Running,
        };
        let mut skipped = Vec::with_capacity(event.backtrace.len());
        for frame in &event.backtrace {
            skipped.push(match &frame.unit {
                Some(unit) if unit.kind == DebugUnitKind::Trigger => self.line_map(unit).await?.skipped,
                _ => 0,
            });
        }
        event.number_as_source(&skipped);
        Ok(event)
    }

    async fn conclude(&self) -> Result<DebugStop, DebugError> {
        let leave = async { self.detach(Instant::now() + DETACH_WAIT).await };
        self.run.conclude(leave).await
    }

    async fn detach(&self, deadline: Instant) {
        let supervisor = self.supervisor();
        support::within(deadline, supervisor, supervisor.execute(statements::DETACH, &[])).await;
    }

    // `asked` is the line a breakpoint was asked for at the start, when nobody has heard yet where it landed.
    async fn place(&self, unit: &Unit, line: u32, asked: Option<u32>) -> Result<Option<u32>, DebugError> {
        if self.run.phase() == Phase::Ended {
            return Err(DebugError::Ended);
        }
        let landed = self.run.readable(self.place_breakpoint(unit, line)).await?;
        if let Some(landed) = landed {
            self.state().holds.hold(landed, unit, asked.unwrap_or(landed));
        }
        Ok(landed)
    }

    async fn place_breakpoint(&self, unit: &Unit, line: u32) -> Result<Option<u32>, DebugError> {
        let map = self.line_map(unit).await?;
        let Some(landed) = map.lines.iter().copied().find(|code| *code >= line) else {
            return Ok(None);
        };
        let key = (unit.clone(), landed);
        {
            let is_paused = self.run.phase() == Phase::Paused;
            let mut state = self.state();
            if state.placed.contains_key(&key) || state.pending.contains(&key) {
                return Ok(Some(landed));
            }
            // Before the target runs, SET_BREAKPOINT has nothing to talk to.
            if !is_paused {
                state.pending.push(key);
                return Ok(Some(landed));
            }
        }
        let Some(number) = self.place_now(&key).await? else {
            return Ok(None);
        };
        self.state().placed.insert(key, number);
        Ok(Some(landed))
    }

    async fn place_now(&self, (unit, line): &Key) -> Result<Option<i64>, DebugError> {
        let line = line.saturating_sub(self.line_map(unit).await?.skipped);
        let block = statements::set_breakpoint(unit, line);
        statements::read_breakpoint(read_payload(self.supervisor(), &block, &[]).await?)
    }

    async fn line_map(&self, unit: &Unit) -> Result<Arc<LineMap>, DebugError> {
        if let Some(map) = self.state().line_maps.get(unit) {
            return Ok(map.clone());
        }
        let map = Arc::new(support::line_map(self.supervisor(), unit).await?);
        self.state().line_maps.insert(unit.clone(), map.clone());
        Ok(map)
    }

    async fn scan(&self, unit: &Unit) -> Result<Arc<DeclarationScan>, DebugError> {
        if let Some(scan) = self.state().scans.get(unit) {
            return Ok(scan.clone());
        }
        let scan = Arc::new(DeclarationScan::new(&self.source(unit).await?));
        self.state().scans.insert(unit.clone(), scan.clone());
        Ok(scan)
    }

    fn visible_frames(&self) -> Vec<VisibleFrame> {
        let state = self.state();
        let Some(event) = &state.last_event else {
            return Vec::new();
        };
        let top = event.backtrace.len();
        event
            .backtrace
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(index, frame)| {
                let is_top = index + 1 == top;
                Some(VisibleFrame {
                    unit: frame.unit.clone()?,
                    line: event.line.filter(|_| is_top).or(frame.line).unwrap_or_default(),
                    subprogram: frame.subprogram.clone(),
                    value_frame: if is_top { 0 } else { index + 1 },
                })
            })
            .collect()
    }

    async fn read_variables(&self, level: u32) -> Result<Vec<DebugVariable>, DebugError> {
        let frames = self.visible_frames();
        let Some(frame) = usize::try_from(level).ok().and_then(|level| frames.get(level)) else {
            return Ok(Vec::new());
        };
        let mut wanted: Vec<(Declaration, DebugVariableKind)> = Vec::new();
        let mut requests = Vec::new();
        if let Ok(scan) = self.scan(&frame.unit).await {
            for declaration in scan.candidates(frame.line) {
                requests.push(ValueRequest {
                    name: declaration.lookup_name(),
                    scope: Scope::Frame(frame.value_frame),
                });
                let kind = match declaration.kind {
                    DeclarationKind::Parameter => DebugVariableKind::Argument,
                    _ => DebugVariableKind::Local,
                };
                wanted.push((declaration.clone(), kind));
            }
        }
        if matches!(frame.unit.kind, DebugUnitKind::PackageBody | DebugUnitKind::Package) {
            for kind in [DebugUnitKind::PackageBody, DebugUnitKind::Package] {
                let unit = frame.unit.with_kind(kind);
                let Ok(scan) = self.scan(&unit).await else {
                    continue;
                };
                for declaration in scan.package_variables() {
                    requests.push(ValueRequest {
                        name: declaration.lookup_name(),
                        scope: Scope::Package(unit.clone()),
                    });
                    wanted.push((declaration.clone(), DebugVariableKind::Package));
                }
            }
        }
        if requests.is_empty() {
            return Ok(Vec::new());
        }
        let (block, binds) = statements::values(&requests);
        let answer = read_payload(self.supervisor(), &block, &binds).await?;
        let values = statements::read_values(answer, requests.len())?;
        Ok(wanted
            .into_iter()
            .zip(values)
            .filter_map(|((declaration, kind), value)| {
                // GET_VALUE finds a quoted name with a dot and none with a space, so that one is shown unread.
                let unread = declaration
                    .name
                    .contains(char::is_whitespace)
                    .then_some(DebugValue::Unreadable);
                Some(DebugVariable {
                    value: value.or(unread)?,
                    name: declaration.name,
                    kind,
                    type_name: declaration.type_text,
                    is_constant: declaration.kind == DeclarationKind::Constant,
                })
            })
            .collect())
    }

    // At a pause the abort ends the routine with ORA-06543, and its work rolls back. While it runs, the target reads
    // nothing the supervisor sends, so only a kill ends it. A step that failed may have left it paused, where the abort
    // needs no ALTER SYSTEM.
    async fn end(&self, call: &RoutineCall<Pieces>, deadline: Instant) -> bool {
        if call.ended_on_server() {
            return true;
        }
        let end_by = deadline - STOP_CLEANUP;
        let may_be_paused = {
            let state = self.state();
            state.position != Position::Running && !state.is_driving
        };
        if may_be_paused {
            // A read that Stop overlaps has the supervisor first. The abort waits for it half the budget at most.
            let supervisor = self.supervisor();
            support::within(Instant::now() + STOP_BUDGET / 2, supervisor, self.resume(Resume::Abort)).await;
            let limit = ABORT_WAIT.min(end_by.saturating_duration_since(Instant::now()));
            if call.ends_on_server_within(limit).await {
                return true;
            }
        }
        support::end_running(call, self.run.identity.as_ref(), self.supervisor(), end_by).await
    }
}

// ORA-01031 out of INITIALIZE is the missing DEBUG CONNECT SESSION.
fn refused(error: ChannelError) -> DebugError {
    match error.number {
        Some(1_031) => DebugError::PrivilegeMissing {
            privilege: DebugPrivilege::ConnectSession { user: None },
            message: Some(error.message),
        },
        Some(number) => DebugError::StartRefused {
            number,
            message: error.message,
        },
        None => error.into(),
    }
}

#[derive(Default)]
struct EntryBreakpoints {
    numbers: BTreeSet<i64>,
    lines: BTreeSet<u32>,
}

#[async_trait]
impl Engine for DbmsDebugSession {
    fn mechanism(&self) -> DebugMechanism {
        DebugMechanism::ServerSessions
    }

    fn supported_commands(&self) -> &'static [DebugCommand] {
        &[
            DebugCommand::Continue,
            DebugCommand::StepOver,
            DebugCommand::StepInto,
            DebugCommand::StepOut,
        ]
    }

    fn notices(&self) -> &Notices {
        &self.run.notices
    }

    fn has_ended(&self) -> bool {
        self.run.has_ended()
    }

    async fn first_stop(&self) -> Result<DebugStop, DebugError> {
        if let Some(stopped) = self.run.begin(Phase::Ready)? {
            return Ok(stopped);
        }
        let _driving = self.drive();
        self.run.start_call();
        self.run.finish_step(self.drive_to_entry().await).await
    }

    async fn perform(&self, command: DebugCommand) -> Result<DebugStop, DebugError> {
        if let Some(stopped) = self.run.begin(Phase::Paused)? {
            return Ok(stopped);
        }
        let _driving = self.drive();
        let how = match command {
            DebugCommand::Continue => Resume::ToBreakpoint,
            DebugCommand::StepOver => Resume::ToNextLine,
            DebugCommand::StepInto => Resume::IntoCall,
            DebugCommand::StepOut => Resume::OutOfCall,
        };
        let step = match self.wait(how).await {
            Ok(event) => self.settle(event).await,
            Err(error) => Err(error),
        };
        self.run.finish_step(step).await
    }

    async fn source(&self, unit: &Unit) -> Result<String, DebugError> {
        self.run.readable(support::source(self.supervisor(), unit)).await
    }

    async fn stack(&self) -> Result<Vec<DebugFrame>, DebugError> {
        self.run.require_pause()?;
        Ok(self
            .visible_frames()
            .into_iter()
            .zip(0..)
            .map(|(frame, level)| DebugFrame {
                level,
                location: Some(frame.unit.at(frame.line)),
                subprogram: frame.subprogram,
            })
            .collect())
    }

    async fn variables(&self, level: u32) -> Result<Vec<DebugVariable>, DebugError> {
        self.run.require_pause()?;
        self.run.readable(self.read_variables(level)).await
    }

    async fn set_breakpoint(&self, unit: &Unit, line: u32) -> Result<Option<u32>, DebugError> {
        self.place(unit, line, None).await
    }

    async fn remove_breakpoint(&self, unit: &Unit, line: u32) -> Result<(), DebugError> {
        let is_paused = self.run.phase() == Phase::Paused;
        let (key, number) = {
            let mut state = self.state();
            let Some(landed) = state.holds.release(line, unit) else {
                return Ok(());
            };
            let key = (unit.clone(), landed);
            state.pending.retain(|pending| *pending != key);
            let number = state.placed.remove(&key);
            match number.filter(|_| is_paused) {
                Some(number) => (key, number),
                None => return Ok(()),
            }
        };
        let block = statements::delete_breakpoints(&[number]);
        let deleting = async { Ok(self.supervisor().execute(&block, &[]).await?) };
        let deleted = self.run.readable(deleting).await;
        if deleted.is_err() {
            // Still set on the server, so removing it again has to find it.
            let mut state = self.state();
            state.holds.hold(key.1, unit, line);
            state.placed.insert(key, number);
        }
        deleted
    }

    async fn stop(&self) -> DebugStopOutcome {
        if !self.run.begin_stop() {
            return self.run.stopped().await;
        }
        let deadline = Instant::now() + STOP_BUDGET;
        if let Some(outcome) = self.run.own_end(deadline - STOP_CLEANUP).await {
            return outcome;
        }
        // Before the routine ran, the target only switched its debug mode on, and holds no work.
        let has_ended = match self.run.call() {
            Some(call) => {
                let has_ended = self.end(&call, deadline).await;
                if has_ended {
                    let target = self.run.target.as_ref();
                    support::within(deadline, target, target.execute("ROLLBACK", &[])).await;
                }
                has_ended
            }
            None => true,
        };
        let is_driving = self.state().is_driving;
        if !is_driving {
            self.detach(deadline).await;
        }
        self.run.finish_stop(has_ended)
    }
}

#[cfg(test)]
#[path = "dbms_session_tests.rs"]
mod tests;
