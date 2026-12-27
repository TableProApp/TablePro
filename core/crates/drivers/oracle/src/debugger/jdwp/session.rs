use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::debug::{
    ConnectBackFailure, DebugCommand, DebugError, DebugFrame, DebugMechanism, DebugNotice, DebugStop, DebugStopOutcome,
    DebugUnitKind, DebugValue, DebugVariable, DebugVariableKind,
};
use tokio::time::Instant;

use super::connection::RawEvents;
use super::events::{Event, EventKind, read_events};
use super::listener::Accepted;
use super::packet::{JdwpError, Location};
use super::requests::StepDepth;
use super::virtual_machine::VirtualMachine;
use crate::debugger::breakpoint_holds::BreakpointHolds;
use crate::debugger::channel::Pieces;
use crate::debugger::connect_back;
use crate::debugger::engine::Engine;
use crate::debugger::notices::Notices;
use crate::debugger::routine_call::RoutineCall;
use crate::debugger::run::{Phase, Run};
use crate::debugger::support::{self, SILENT_STOPS, STOP_BUDGET, STOP_CLEANUP};
use crate::debugger::unit::{Unit, type_name};

const START_LIMIT: Duration = Duration::from_secs(10);

// How long the server gets to end the target after its socket closed, before it is killed.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

type Key = (Unit, u32);

#[derive(Default)]
struct State {
    thread: u64,
    prepared: HashSet<u64>,
    announced: HashSet<Unit>,
    placed: HashMap<Key, i32>,
    pending: Vec<Key>,
    holds: BreakpointHolds,
    entry_requests: HashSet<i32>,
    step_request: Option<i32>,
    frames: Option<Arc<Vec<StackFrame>>>,
}

struct StackFrame {
    id: u64,
    location: Location,
    unit: Unit,
    line: u32,
    subprogram: Option<String>,
}

// DBMS_DEBUG_JDWP: the target connected back here and is driven over the wire. The helper is a second session, which
// reads the source and ends a target that no longer listens.
pub(in crate::debugger) struct JdwpSession {
    run: Run,
    vm: VirtualMachine,
    events: tokio::sync::Mutex<RawEvents>,
    connect_call: RoutineCall<()>,
    state: Mutex<State>,
}

pub(in crate::debugger) struct JdwpParts {
    pub(in crate::debugger) run: Run,
    pub(in crate::debugger) accepted: Accepted,
    pub(in crate::debugger) connect_call: RoutineCall<()>,
}

impl JdwpSession {
    // On an error the socket is closed, which ends the target.
    pub(in crate::debugger) async fn open(parts: JdwpParts) -> Result<Arc<Self>, DebugError> {
        let (connection, events) = parts.accepted;
        let vm = VirtualMachine::greet(connection).await.map_err(|error| match error {
            JdwpError::Malformed => JdwpError::HandshakeFailed,
            error => error,
        })?;
        Ok(Arc::new(Self {
            run: parts.run,
            vm,
            events: tokio::sync::Mutex::new(events),
            connect_call: parts.connect_call,
            state: Mutex::default(),
        }))
    }

    // The target is suspended inside CONNECT_TCP: ask for the classes that matter, then let it return.
    pub(in crate::debugger) async fn start(&self, breakpoints: &[(Unit, u32)]) -> Result<(), DebugError> {
        let started = tokio::time::timeout(START_LIMIT, self.wait_for_start()).await;
        started.map_err(|_| JdwpError::HandshakeFailed)??;
        let entry = &self.run.entry_point.entry.unit;
        self.announce(entry).await?;
        self.adopt_if_loaded(entry).await?;
        for (unit, line) in breakpoints {
            self.place(unit, *line, Some(*line)).await?;
        }
        self.resume().await?;
        self.connect_call
            .ended()
            .await
            .map_err(|error| DebugError::ConnectBack(connect_back::failure(&error.message)))
    }

    // Ends a target that has not run the routine. The helper stays for another way to debug it.
    pub(in crate::debugger) async fn give_up(&self) {
        self.vm.close();
        let _ = self.connect_call.ends_within(CLOSE_WAIT).await;
        self.run.target.close();
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn wait_for_start(&self) -> Result<(), DebugError> {
        let mut events = self.events.lock().await;
        while let Some(body) = events.recv().await {
            for event in self.heard(read_events(&body, self.vm.sizes()))? {
                if let Event::VmStart { thread } = event {
                    self.state().thread = thread;
                    return Ok(());
                }
            }
        }
        Err(JdwpError::HandshakeFailed.into())
    }

    // Bytes that do not read end the session: the closed socket ends the target.
    fn heard<T>(&self, answer: Result<T, JdwpError>) -> Result<T, DebugError> {
        answer.map_err(|error| {
            if error == JdwpError::Malformed {
                self.vm.close();
            }
            error.into()
        })
    }

    async fn asked<T>(&self, ask: impl Future<Output = Result<T, JdwpError>>) -> Result<T, DebugError> {
        self.heard(ask.await)
    }

    async fn resume(&self) -> Result<(), DebugError> {
        self.asked(self.vm.resume()).await
    }

    async fn announce(&self, unit: &Unit) -> Result<(), DebugError> {
        if !self.state().announced.insert(unit.clone()) {
            return Ok(());
        }
        self.asked(self.vm.announce_class(unit)).await
    }

    // What the target ran before it connected, in a logon trigger for one, is loaded already and no event announces it.
    async fn adopt_if_loaded(&self, unit: &Unit) -> Result<Option<u64>, DebugError> {
        let Some(class) = self.vm.loaded_class(unit).await else {
            return Ok(None);
        };
        self.prepared(class, unit).await?;
        Ok(Some(class))
    }

    // An error is the entry point's: nothing would hold the routine, so the target must not go on.
    async fn prepared(&self, class: u64, unit: &Unit) -> Result<(), DebugError> {
        if self.state().prepared.contains(&class) {
            return Ok(());
        }
        if *unit == self.run.entry_point.entry.unit {
            self.place_entry_breakpoints(class).await?;
        }
        self.state().prepared.insert(class);
        let waiting: Vec<Key> = {
            let mut state = self.state();
            let (waiting, left) = std::mem::take(&mut state.pending)
                .into_iter()
                .partition(|(pending, _)| pending == unit);
            state.pending = left;
            waiting
        };
        for (unit, line) in waiting {
            let landed = self.place_in_class(&unit, line, class).await.ok().flatten();
            let notice = match landed {
                Some(landed) if landed == line => continue,
                Some(landed) => {
                    self.state().holds.move_to(line, landed, &unit);
                    DebugNotice::BreakpointMoved {
                        unit: unit.described(),
                        from: line,
                        to: landed,
                    }
                }
                None => {
                    self.state().holds.drop_line(line, &unit);
                    DebugNotice::BreakpointHasNoCode {
                        unit: unit.described(),
                        line,
                    }
                }
            };
            self.run.notices.send(notice);
        }
        Ok(())
    }

    // On every overload with the entry point's name: the block calls only the one that was asked for. The first code
    // index is the header line, where DBMS_DEBUG stops as well.
    async fn place_entry_breakpoints(&self, class: u64) -> Result<(), DebugError> {
        let methods = self.asked(self.vm.methods(class)).await?;
        let name = &self.run.entry_point.entry.subprogram;
        for method in methods.iter().filter(|method| method.name == *name) {
            let table = self.asked(self.vm.line_table(class, method.id)).await?;
            // An overload with no PL/SQL of its own, a Java one for example.
            let Some(index) = table.first_index() else {
                continue;
            };
            let at = Location::new(class, method.id, index);
            let request = self.asked(self.vm.set_breakpoint(at)).await?;
            self.state().entry_requests.insert(request);
        }
        match self.state().entry_requests.is_empty() {
            true => Err(self.entry_missed()),
            false => Ok(()),
        }
    }

    fn entry_missed(&self) -> DebugError {
        DebugError::EntryMissed {
            name: self.run.entry_point.entry.subprogram.clone(),
        }
    }

    async fn clear_entry_breakpoints(&self) {
        let requests: Vec<i32> = {
            let mut state = self.state();
            let kept: HashSet<i32> = state.placed.values().copied().collect();
            std::mem::take(&mut state.entry_requests)
                .difference(&kept)
                .copied()
                .collect()
        };
        for request in requests {
            let _ = self.vm.clear(EventKind::Breakpoint, request).await;
        }
    }

    async fn clear_step(&self) {
        let request = self.state().step_request.take();
        if let Some(request) = request {
            let _ = self.vm.clear(EventKind::SingleStep, request).await;
        }
    }

    // The next stop to show, or the end of the routine.
    async fn run_on(&self, call: &RoutineCall<Pieces>, to_entry: bool) -> Result<DebugStop, DebugError> {
        let mut events = self.events.lock().await;
        for _ in 0..SILENT_STOPS {
            // What the server sent before the call ended comes first.
            let body = tokio::select! {
                biased;
                body = events.recv() => body,
                _ = call.ended() => None,
            };
            let Some(body) = body.filter(|_| !self.run.stop_requested()) else {
                return self.conclude().await;
            };
            let Ok(heard) = read_events(&body, self.vm.sizes()) else {
                self.vm.close();
                return self.conclude().await;
            };
            if heard.contains(&Event::VmDeath) {
                return self.conclude().await;
            }
            if let Some(location) = self.stop_among(heard, to_entry).await?
                && (!to_entry || self.is_direct_call().await?)
            {
                self.clear_step().await;
                if to_entry {
                    self.clear_entry_breakpoints().await;
                }
                match self.vm.resolve(location).await {
                    Some((unit, line)) => {
                        return Ok(match self.run.pause() {
                            true => DebugStop::Paused(unit.at(line)),
                            false => self.run.outcome_of_stop().await,
                        });
                    }
                    None if to_entry => return Err(self.entry_missed()),
                    // Our own block, or code with no source to show, runs on.
                    None => {}
                }
            }
            self.resume().await?;
        }
        self.heard(Err(JdwpError::Malformed))
    }

    // Called by our own block. A package's initialization can call the entry point first, one level deeper.
    async fn is_direct_call(&self) -> Result<bool, DebugError> {
        let thread = self.state().thread;
        Ok(self.asked(self.vm.frames(thread)).await?.len() == 2)
    }

    // On the way to the entry point only its own breakpoints count.
    async fn stop_among(&self, events: Vec<Event>, to_entry: bool) -> Result<Option<Location>, DebugError> {
        let mut requests = HashSet::new();
        let mut place = None;
        for event in events {
            match event {
                Event::ClassPrepare {
                    thread,
                    class,
                    signature,
                } => {
                    self.state().thread = thread;
                    if let Some(unit) = self.vm.learn(class, &signature) {
                        self.prepared(class, &unit).await?;
                    }
                }
                Event::Stopped {
                    request,
                    thread,
                    location,
                } => {
                    self.state().thread = thread;
                    requests.insert(request);
                    place.get_or_insert(location);
                }
                Event::VmStart { .. } | Event::VmDeath => {}
            }
        }
        Ok(place.filter(|_| !to_entry || !requests.is_disjoint(&self.state().entry_requests)))
    }

    async fn conclude(&self) -> Result<DebugStop, DebugError> {
        // Closing ends the target, so it waits for the commit or the rollback.
        self.run.conclude(async { self.vm.close() }).await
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
        if let Some(class) = self.adopt_if_loaded(unit).await? {
            return self.asked(self.place_in_class(unit, line, class)).await;
        }
        // Until the class loads and its line table places it, DBMS_DEBUG's line map answers.
        let map = support::line_map(self.run.helper.as_ref(), unit).await?;
        let Some(landed) = map.lines.into_iter().find(|code| *code >= line) else {
            return Ok(None);
        };
        {
            let mut state = self.state();
            let key = (unit.clone(), landed);
            if !state.pending.contains(&key) {
                state.pending.push(key);
            }
        }
        self.announce(unit).await?;
        Ok(Some(landed))
    }

    // In the method around the line when there is one, else in the nearest below it.
    async fn place_in_class(&self, unit: &Unit, line: u32, class: u64) -> Result<Option<u32>, JdwpError> {
        let mut places = Vec::new();
        for method in self.vm.methods(class).await?.iter() {
            if let Ok(table) = self.vm.line_table(class, method.id).await
                && let Some((index, landed)) = table.at_or_after(line)
            {
                places.push((!table.covers(line), landed, Location::new(class, method.id, index)));
            }
        }
        let Some((_, landed, location)) = places
            .into_iter()
            .min_by_key(|(outside, landed, _)| (*outside, *landed))
        else {
            return Ok(None);
        };
        let key = (unit.clone(), landed);
        if !self.state().placed.contains_key(&key) {
            let request = self.vm.set_breakpoint(location).await?;
            self.state().placed.insert(key, request);
        }
        Ok(Some(landed))
    }

    async fn frames(&self) -> Result<Arc<Vec<StackFrame>>, DebugError> {
        let (thread, known) = {
            let state = self.state();
            (state.thread, state.frames.clone())
        };
        if let Some(frames) = known {
            return Ok(frames);
        }
        let mut frames = Vec::new();
        for frame in self.asked(self.vm.frames(thread)).await? {
            // The anonymous blocks below the entry point have no source, and no slots that read.
            let Some((unit, line)) = self.vm.resolve(frame.location).await else {
                continue;
            };
            let methods = self.vm.methods(frame.location.class).await.unwrap_or_default();
            frames.push(StackFrame {
                id: frame.id,
                location: frame.location,
                unit,
                line,
                subprogram: methods
                    .iter()
                    .find(|method| method.id == frame.location.method)
                    .map(|method| method.name.clone()),
            });
        }
        let frames = Arc::new(frames);
        self.state().frames = Some(frames.clone());
        Ok(frames)
    }

    async fn read_variables(&self, level: u32) -> Result<Vec<DebugVariable>, DebugError> {
        let frames = self.frames().await?;
        let Some(frame) = usize::try_from(level).ok().and_then(|level| frames.get(level)) else {
            return Ok(Vec::new());
        };
        let Location {
            class, method, index, ..
        } = frame.location;
        let table = self.asked(self.vm.slots(class, method)).await?;
        let visible: Vec<_> = table.iter().filter(|slot| slot.is_visible_at(index)).collect();
        let thread = self.state().thread;
        let values = self.asked(self.vm.frame_values(thread, frame.id, &visible)).await?;
        let mut variables = Vec::with_capacity(visible.len());
        for (slot, value) in visible.into_iter().zip(values) {
            variables.push(DebugVariable {
                name: slot.name.clone(),
                kind: match slot.is_argument {
                    true => DebugVariableKind::Argument,
                    false => DebugVariableKind::Local,
                },
                type_name: Some(type_name(&slot.signature)),
                value: match value {
                    Some(value) => self.vm.describe(value).await,
                    None => DebugValue::Unreadable,
                },
                is_constant: false,
            });
        }
        variables.extend(self.package_variables(&frame.unit).await);
        Ok(variables)
    }

    async fn package_variables(&self, unit: &Unit) -> Vec<DebugVariable> {
        let mut variables = Vec::new();
        if !matches!(unit.kind, DebugUnitKind::PackageBody | DebugUnitKind::Package) {
            return variables;
        }
        for kind in [DebugUnitKind::PackageBody, DebugUnitKind::Package] {
            let Some(class) = self.vm.loaded_class(&unit.with_kind(kind)).await else {
                continue;
            };
            for (field, value) in self.vm.static_values(class).await.unwrap_or_default() {
                variables.push(DebugVariable {
                    name: field.name,
                    kind: DebugVariableKind::Package,
                    type_name: Some(type_name(&field.signature)),
                    value: self.vm.describe(value).await,
                    is_constant: false,
                });
            }
        }
        variables
    }

    async fn step(&self, command: DebugCommand) -> Result<DebugStop, DebugError> {
        let depth = match command {
            DebugCommand::Continue => None,
            DebugCommand::StepOver => Some(StepDepth::Over),
            DebugCommand::StepInto => Some(StepDepth::Into),
            DebugCommand::StepOut => Some(StepDepth::Out),
        };
        if let Some(depth) = depth {
            let thread = self.state().thread;
            let request = self.asked(self.vm.set_step(thread, depth)).await?;
            self.state().step_request = Some(request);
        }
        let call = self.run.call().ok_or(DebugError::Ended)?;
        self.resume().await?;
        self.run_on(&call, false).await
    }
}

#[async_trait]
impl Engine for JdwpSession {
    fn mechanism(&self) -> DebugMechanism {
        DebugMechanism::ConnectBack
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
        let call = self.run.start_call();
        self.run.finish_step(self.run_on(&call, true).await).await
    }

    async fn perform(&self, command: DebugCommand) -> Result<DebugStop, DebugError> {
        if let Some(stopped) = self.run.begin(Phase::Paused)? {
            return Ok(stopped);
        }
        self.state().frames = None;
        self.run.finish_step(self.step(command).await).await
    }

    async fn source(&self, unit: &Unit) -> Result<String, DebugError> {
        self.run.readable(support::source(self.run.helper.as_ref(), unit)).await
    }

    async fn stack(&self) -> Result<Vec<DebugFrame>, DebugError> {
        self.run.require_pause()?;
        let frames = self.run.readable(self.frames()).await?;
        Ok(frames
            .iter()
            .zip(0..)
            .map(|(frame, level)| DebugFrame {
                level,
                location: Some(frame.unit.at(frame.line)),
                subprogram: frame.subprogram.clone(),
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
        let (key, request) = {
            let mut state = self.state();
            let Some(landed) = state.holds.release(line, unit) else {
                return Ok(());
            };
            let key = (unit.clone(), landed);
            state.pending.retain(|pending| *pending != key);
            match state.placed.remove(&key) {
                Some(request) => (key, request),
                None => return Ok(()),
            }
        };
        let clearing = self.asked(self.vm.clear(EventKind::Breakpoint, request));
        let cleared = self.run.readable(clearing).await;
        if cleared.is_err() {
            // Still set on the server, so removing it again has to find it.
            let mut state = self.state();
            state.holds.hold(key.1, unit, line);
            state.placed.insert(key, request);
        }
        cleared
    }

    // The closed socket ends the target in any state, with ORA-30687 within a second, and fails every reply still
    // awaited. A call that never comes back to PL/SQL, DBMS_SESSION.SLEEP for one, does not see it and is killed.
    async fn stop(&self) -> DebugStopOutcome {
        if !self.run.begin_stop() {
            return self.run.stopped().await;
        }
        let deadline = Instant::now() + STOP_BUDGET - STOP_CLEANUP;
        if let Some(outcome) = self.run.own_end(deadline).await {
            return outcome;
        }
        self.vm.close();
        let has_ended = match self.run.call() {
            Some(call) => {
                call.ends_on_server_within(CLOSE_WAIT).await
                    || support::end_running(&call, self.run.identity.as_ref(), self.run.helper.as_ref(), deadline).await
            }
            // Before the routine ran, the target holds no work, and the closed socket ends it.
            None => {
                self.give_up().await;
                true
            }
        };
        // A session that ORA-30687 ended keeps its transaction and its locks until its client goes too.
        self.run.finish_stop(has_ended)
    }
}

// What to tell a person when the start failed after the server had connected.
pub(in crate::debugger) fn start_failure(error: DebugError) -> ConnectBackFailure {
    match error {
        DebugError::ConnectBack(failure) => failure,
        DebugError::MalformedReply | DebugError::DebuggerSilent | DebugError::Ended => {
            ConnectBackFailure::HandshakeFailed
        }
        error => ConnectBackFailure::Other {
            message: error.to_string(),
        },
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
