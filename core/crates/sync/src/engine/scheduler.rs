use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_records::Kind;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::backoff::{Backoff, offline, retry_after_ms, retryable};
use super::signal::draw;
use super::stop::StopSignal;
use crate::api::control::PassReason;
use crate::api::error::SyncError;

// One provider's pass over its state file, which the scheduler runs one at a time (0054, Scheduling).
#[async_trait]
pub trait Pass: Send + Sync {
    async fn pass(&self, why: PassReason) -> Result<(), SyncError>;

    // The service's poll interval, slower while its event stream works (0159), or iCloud's fallback timer.
    fn poll_interval(&self) -> Duration;

    // The scheduler backs off for this long before the next try, or stopped backing off.
    fn waiting(&self, retry_in_ms: Option<u64>);
}

// What a store's write path tells once a write landed (0060): the kind, the ids the commit wrote and those it deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub kind: Kind,
    pub written: Vec<String>,
    pub deleted: Vec<String>,
}

pub type JournalIds = HashMap<Kind, HashSet<String>>;

// Told of every entry the journal takes, offline too, as the downgrade mirror marks them for the previous stable
// (0054, Downgrade mirror). It runs on the store's write path, so it only queues.
pub trait JournalObserver: Send + Sync {
    fn changed(&self, entries: &[JournalEntry]);
}

#[derive(Clone, Default)]
struct Observer(Arc<Mutex<Option<Arc<dyn JournalObserver>>>>);

impl std::fmt::Debug for Observer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Observer").finish_non_exhaustive()
    }
}

// The records the journal named since the last pass took them. A pass a journal signal started diffs only those, so
// no signal diffs a whole store; any other pass diffs every store, so a missed signal only delays a push (0060).
#[derive(Debug, Clone, Default)]
pub struct Journal {
    ids: Arc<Mutex<JournalIds>>,
    wake: Wake,
    observer: Observer,
}

impl Journal {
    pub fn new(wake: Wake) -> Self {
        Self {
            ids: Arc::default(),
            wake,
            observer: Observer::default(),
        }
    }

    pub(crate) fn wake(&self) -> &Wake {
        &self.wake
    }

    fn ids(&self) -> MutexGuard<'_, JournalIds> {
        self.ids.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Every clone of this journal tells `observer` from now on.
    pub fn observe(&self, observer: Arc<dyn JournalObserver>) {
        *self.observer.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(observer);
    }

    // From the store's write path, after the write landed: returns at once.
    pub fn changed(&self, entries: &[JournalEntry]) {
        let observer = self.observer.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(observer) = observer {
            observer.changed(entries);
        }
        let mut named = false;
        let mut ids = self.ids();
        for entry in entries {
            let held = ids.entry(entry.kind).or_default();
            for id in entry.written.iter().chain(&entry.deleted) {
                named |= held.insert(id.clone());
            }
        }
        drop(ids);
        if named {
            self.wake.pass_soon(PassReason::Journal);
        }
    }

    // Something other than a store write asks for a full pass, as the person turning a category on.
    pub fn pass_soon(&self, why: PassReason) {
        self.wake.pass_soon(why);
    }

    pub fn take(&self) -> JournalIds {
        std::mem::take(&mut *self.ids())
    }

    // A pass that failed gives back what it took, for the next one.
    pub fn give_back(&self, taken: JournalIds) {
        let mut ids = self.ids();
        for (kind, named) in taken {
            ids.entry(kind).or_default().extend(named);
        }
    }
}

// Asks for a pass soon. A wake while a pass runs is kept, so that pass is followed by one more.
#[derive(Debug, Clone, Default)]
pub struct Wake(Arc<WakeInner>);

#[derive(Debug, Default)]
struct WakeInner {
    notify: Notify,
    reasons: Mutex<Vec<PassReason>>,
    // `Pass::poll_interval` answers another one now.
    pace: Notify,
    // The network came back, which a stream from before it does not outlive.
    network: Notify,
}

impl Wake {
    pub fn new() -> Self {
        Self::default()
    }

    fn reasons(&self) -> MutexGuard<'_, Vec<PassReason>> {
        self.0.reasons.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn pass_soon(&self, why: PassReason) {
        self.reasons().push(why);
        self.0.notify.notify_one();
        if why == PassReason::NetworkBack {
            self.0.network.notify_one();
        }
    }

    pub(super) fn pace_changed(&self) {
        self.0.pace.notify_one();
    }

    pub(super) async fn network_back(&self) {
        self.0.network.notified().await;
    }

    // The key flows that asked before `rest` wait it out, and anything asked since ends it. An open approval sheet asks
    // every second or two, so its poll ends no rest: it runs alone and leaves the key flows waiting.
    async fn next_after(&self, rest: Option<Rest>) -> PassReason {
        if let Some(rest) = rest {
            let waited = tokio::time::sleep_until(rest.until);
            tokio::pin!(waited);
            while tokio::time::Instant::now() < rest.until && !self.asked_since(rest) {
                if self.take_approval_poll() {
                    return PassReason::ApprovalPoll;
                }
                tokio::select! {
                    () = &mut waited => break,
                    () = self.0.notify.notified() => {}
                }
            }
        }
        loop {
            if let Some(why) = self.take() {
                return why;
            }
            self.0.notify.notified().await;
        }
    }

    // How many key flows asked since the last take, when nothing but an approval poll did beside them.
    fn asked_by_key_flows_alone(&self) -> Option<usize> {
        let (key_flows, others) = self.asked_beside_approval_polls();
        (key_flows > 0 && others == 0).then_some(key_flows)
    }

    fn asked_since(&self, rest: Rest) -> bool {
        let (key_flows, others) = self.asked_beside_approval_polls();
        key_flows > rest.asked || others > 0
    }

    // The key flows that asked, then everything else.
    fn asked_beside_approval_polls(&self) -> (usize, usize) {
        let reasons = self.reasons();
        let count = |of: fn(&PassReason) -> bool| reasons.iter().filter(|why| of(why)).count();
        (
            count(|why| *why == PassReason::KeyFlow),
            count(|why| !matches!(why, PassReason::KeyFlow | PassReason::ApprovalPoll)),
        )
    }

    fn take_approval_poll(&self) -> bool {
        let mut reasons = self.reasons();
        let asked = reasons.len();
        reasons.retain(|why| *why != PassReason::ApprovalPoll);
        reasons.len() < asked
    }

    // One pass covers every reason asked for since the last take. A journal pass or a signal's, which pulls every
    // scope, runs only when no reason that covers all asked, and an approval poll only when nothing else did.
    pub fn take(&self) -> Option<PassReason> {
        let mut reasons = self.reasons();
        let why = reasons
            .iter()
            .copied()
            .find(|why| why.covers_all())
            .or_else(|| reasons.iter().copied().find(|why| why.diffs_named_only()))
            .or_else(|| reasons.first().copied());
        reasons.clear();
        why
    }

    fn asked(&self, why: PassReason) -> bool {
        self.reasons().contains(&why)
    }
}

// A task that runs as long as its engine: the scheduler, or the event stream's.
pub struct EngineTask {
    task: JoinHandle<()>,
}

impl EngineTask {
    // Called on the runtime.
    pub(super) fn run(task: impl Future<Output = ()> + Send + 'static) -> Self {
        Self {
            task: tokio::spawn(task),
        }
    }

    // An abort alone leaves the task, the pass it runs and the state file that pass holds alive until the runtime next
    // polls it; a close that returns before then would let the service opened next find the file busy.
    pub async fn end(mut self) {
        self.task.abort();
        drop((&mut self.task).await);
    }
}

impl Drop for EngineTask {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// Runs `pass` on a wake, on the poll interval, and after a failure once its backoff has passed. A stop ends the pass
// in flight and holds the next until the provider runs again.
pub fn spawn(pass: Arc<dyn Pass>, wake: Wake, stop: StopSignal, backoff: Backoff) -> EngineTask {
    EngineTask::run(run(pass, wake, stop, backoff))
}

#[derive(Clone, Copy)]
struct Rest {
    until: tokio::time::Instant,
    asked: usize,
}

// Passes in a row whose own key flows asked for the next one. A few run at once, since each may bring what the next one
// needs. After that each waits longer, up to a poll, so one that never settles cannot keep the server busy.
struct Chain {
    passes: u32,
    backoff: Backoff,
}

impl Chain {
    const AT_ONCE: u32 = 8;

    const fn new() -> Self {
        Self {
            passes: 0,
            backoff: Backoff::new(2_000, 60_000),
        }
    }

    // `asked`: how many key flows asked while the pass that just ended ran, None when something else did too.
    fn rest(&mut self, asked: Option<usize>) -> Option<Rest> {
        let Some(asked) = asked else {
            *self = Self::new();
            return None;
        };
        self.passes = self.passes.saturating_add(1);
        if self.passes <= Self::AT_ONCE {
            return None;
        }
        let wait_ms = self.backoff.failed(None);
        tracing::debug!(wait_ms, "key flows keep asking for a pass");
        Some(Rest {
            until: tokio::time::Instant::now() + Duration::from_millis(wait_ms),
            asked,
        })
    }
}

// The poll falls due a poll interval after the last full pass, so journal passes, which diff only what they were told
// of, signals' passes, which diff no more, and approval polls, which read only the personal scope, never put it off.
async fn run(pass: Arc<dyn Pass>, wake: Wake, stop: StopSignal, mut backoff: Backoff) {
    let mut full_at = tokio::time::Instant::now();
    let mut pace = pass.poll_interval();
    let mut poll_at = full_at + pace;
    // The code of the failure the passes are in, so a device offline for hours warns once, not on every retry.
    let mut failing: Option<&'static str> = None;
    let mut chain = Chain::new();
    let mut rest = None;
    loop {
        // A due poll goes first so journal wakes never hold it off, and its full pass covers the wakes waiting.
        let why = tokio::select! {
            biased;
            () = tokio::time::sleep_until(poll_at) => {
                wake.take();
                PassReason::Poll
            }
            // A slower pace counts from the last full pass, so one that comes and goes puts no poll off past it. A
            // faster one starts at a random moment within it: a server that ends every stream does so for all devices at
            // once, and they would poll in step from then on.
            () = wake.0.pace.notified() => {
                let was = std::mem::replace(&mut pace, pass.poll_interval());
                poll_at = match pace.cmp(&was) {
                    Ordering::Greater => full_at + pace,
                    Ordering::Equal => poll_at,
                    Ordering::Less => poll_at.min(tokio::time::Instant::now() + draw(pace)),
                };
                continue;
            }
            why = wake.next_after(rest) => why,
        };
        // An approval poll resumes no key flow, so it neither ends a rest nor counts as a pass of the chain.
        let polls_approval = why == PassReason::ApprovalPoll;
        if !polls_approval {
            rest = None;
        }
        if why.covers_all() {
            full_at = tokio::time::Instant::now();
            pace = pass.poll_interval();
            poll_at = full_at + pace;
        }
        if stop.is_stopped() {
            continue;
        }
        let passed = pass.pass(why).await;
        if !polls_approval {
            rest = chain.rest(wake.asked_by_key_flows_alone());
        }
        if let Err(error) = &passed {
            let code = error.code();
            // A stop ends the pass in flight, which is no failure.
            if matches!(error, SyncError::Cancelled) || failing == Some(code) {
                tracing::debug!(code, "sync pass ended as before");
            } else {
                tracing::warn!(code, "sync pass failed");
                failing = Some(code);
            }
        }
        match passed {
            Ok(()) => {
                backoff.succeeded();
                failing = None;
            }
            Err(error) if retryable(&error) => {
                let wait = backoff.failed(retry_after_ms(&error));
                pass.waiting(Some(wait));
                hold(&wake, &stop, wait, offline(&error)).await;
                pass.waiting(None);
                wake.pass_soon(why);
            }
            Err(_) => {}
        }
    }
}

// A wake waits for the retry (0051, Rate limits); only the network's return ends a wait no answer named.
async fn hold(wake: &Wake, stop: &StopSignal, wait_ms: u64, offline: bool) {
    let waited = tokio::time::sleep(Duration::from_millis(wait_ms));
    tokio::pin!(waited);
    loop {
        tokio::select! {
            () = &mut waited => return,
            () = stop.stopped() => return,
            () = wake.0.notify.notified() => {
                if offline && wake.asked(PassReason::NetworkBack) {
                    return;
                }
            }
        }
    }
}
