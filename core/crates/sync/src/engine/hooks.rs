use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tablepro_keys::encoding::{KeyDeviceId, RequestId};

use super::scheduler::Wake;
use crate::api::control::PassReason;
use crate::api::ids::{EpochId, ScopeName};
use crate::api::key_flows::{KeyHooks, KeyNotice, KeyState, LockCause};
use crate::api::state::StoppedCause;

// What the app is told: it only schedules a read (core ADR 0002).
pub trait EngineEvents: Send + Sync {
    fn status_changed(&self);

    fn keys_changed(&self);

    // The values waiting for the person changed: a pull brought or cleared some, or the person decided.
    fn approvals_changed(&self);
}

// The engine's side of the key flows: a lock, and the scopes whose secrets wait, which every pass reads.
#[derive(Default)]
pub struct EngineHooks {
    state: Mutex<HookState>,
    wake: Wake,
    events: Option<Arc<dyn EngineEvents>>,
}

#[derive(Debug, Default)]
struct HookState {
    lock: Option<LockCause>,
    stopped: HashMap<ScopeName, StoppedCause>,
    ended: HashMap<ScopeName, Option<EpochId>>,
    notices: Vec<KeyNotice>,
    // What the key state read after the last pass.
    keys: Option<KeyState>,
    // The key devices the account certifies, as the last pass left them.
    roster: Option<BTreeSet<KeyDeviceId>>,
    // The requests waiting for this device's approval, as the last pass left them.
    requests: Option<BTreeSet<RequestId>>,
}

impl std::fmt::Debug for EngineHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineHooks")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl EngineHooks {
    pub fn new(wake: Wake, events: Option<Arc<dyn EngineEvents>>) -> Self {
        Self {
            state: Mutex::default(),
            wake,
            events,
        }
    }

    fn state(&self) -> MutexGuard<'_, HookState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn keys_changed(&self) {
        if let Some(events) = &self.events {
            events.keys_changed();
        }
    }

    pub fn locked(&self) -> Option<LockCause> {
        self.state().lock
    }

    // What the key flows hold at the start of a pass, which outlives the process and a flow's own calls here: their
    // lock, and the scopes whose key version stopped or ended (0054, `key_versions`). A Sign Out or an approval that
    // cleared them clears them here too. `device_removed` is the server's answer, which only a new sign-in ends.
    pub fn refresh(
        &self,
        lock: Option<LockCause>,
        stopped: HashMap<ScopeName, StoppedCause>,
        ended: HashMap<ScopeName, Option<EpochId>>,
    ) {
        let mut state = self.state();
        let lock = match state.lock {
            Some(LockCause::DeviceRemoved) => Some(LockCause::DeviceRemoved),
            _ => lock,
        };
        let changed = state.lock != lock || state.stopped != stopped || state.ended != ended;
        state.lock = lock;
        state.stopped = stopped;
        state.ended = ended;
        drop(state);
        if changed {
            self.keys_changed();
        }
    }

    // A pull can move the key state with no flow, as the first one after a sign-in does from unknown to needing
    // approval, and the app hears that as a key change.
    pub fn read_keys(&self, keys: KeyState) {
        let mut state = self.state();
        let changed = state.keys.as_ref() != Some(&keys);
        state.keys = Some(keys);
        drop(state);
        if changed {
            self.keys_changed();
        }
    }

    // Another device approved or removed elsewhere moves the account's devices with no flow here, and the app hears
    // that as a key change, so a list of them reads again before the next pass.
    pub fn read_roster(&self, roster: BTreeSet<KeyDeviceId>) {
        let mut state = self.state();
        let changed = state.roster.as_ref().is_some_and(|held| *held != roster);
        state.roster = Some(roster);
        drop(state);
        if changed {
            self.keys_changed();
        }
    }

    // A request another device made, one approved, refused or taken elsewhere, and one past its expiry move the requests
    // with no flow here, and the app hears that as a key change, so it tells the person of a new one and clears an
    // ended one. Requests a launch's first pass finds count as new.
    pub fn read_requests(&self, requests: BTreeSet<RequestId>) {
        let mut state = self.state();
        let changed = state
            .requests
            .as_ref()
            .map_or(!requests.is_empty(), |held| *held != requests);
        state.requests = Some(requests);
        drop(state);
        if changed {
            self.keys_changed();
        }
    }

    // The scope writes no secret under its key: stopped until what it waits for is back, or ended for good.
    pub fn holds_secrets(&self, scope: ScopeName) -> bool {
        let state = self.state();
        state.stopped.contains_key(&scope) || state.ended.contains_key(&scope)
    }

    pub fn take_notices(&self) -> Vec<KeyNotice> {
        std::mem::take(&mut self.state().notices)
    }
}

impl KeyHooks for EngineHooks {
    fn lock(&self, cause: LockCause) {
        self.state().lock = Some(cause);
        self.keys_changed();
    }

    fn stop_scope(&self, scope: ScopeName, cause: StoppedCause) {
        self.state().stopped.insert(scope, cause);
        self.keys_changed();
    }

    // A full pass, since what a flow asks to carry is not in the journal.
    fn resume_scope(&self, scope: ScopeName) {
        self.state().stopped.remove(&scope);
        self.keys_changed();
        self.wake.pass_soon(PassReason::KeyFlow);
    }

    fn end_scope(&self, scope: ScopeName, epoch: Option<EpochId>) {
        let mut state = self.state();
        state.stopped.remove(&scope);
        state.ended.insert(scope, epoch);
        drop(state);
        self.keys_changed();
    }

    fn notice(&self, notice: KeyNotice) {
        self.state().notices.push(notice);
        self.keys_changed();
    }

    fn pass_soon(&self) {
        self.wake.pass_soon(PassReason::KeyFlow);
    }

    fn approval_poll_soon(&self) {
        self.wake.pass_soon(PassReason::ApprovalPoll);
    }
}
