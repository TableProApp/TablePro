// The change signal (0159): the server's event stream asks for a pass where the poll would have come later. The stream
// is a hint. Nothing it says is trusted beyond "poll now", and how often it can say that is bounded.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tablepro_keys::encoding::TeamId;
use tokio::sync::{Notify, watch};
use tokio::time::Instant;
use uuid::Uuid;

use super::Clock;
use super::backoff::{Backoff, retry_after_ms};
use super::scheduler::{EngineTask, Wake};
use super::stop::StopSignal;
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::events::{CloseReason, EventStream, NoStream, ServerEvent};
use crate::api::ids::ScopeName;
use crate::api::transport::{ServiceTransport, TransportError};
use crate::live::{LiveFeed, LiveNews, QueryPlace};

const FIRST_COMMENT: Duration = Duration::from_secs(5);
const SILENCE: Duration = Duration::from_secs(45);
// The timers here stop while the device sleeps, so a silence reads the wall clock too, this often.
const SILENCE_CHECK: Duration = Duration::from_secs(15);
// Every client of the server lost its stream with this one.
const TOGETHER: Duration = Duration::from_secs(30);
const ALONE: Duration = Duration::from_secs(5);
const HELD_BACK_MS: u64 = 10 * 60 * 1_000;
// Before the one more try after `replaced`: past the time an earlier open of this device's own can still arrive late.
const REPLACED: Duration = Duration::from_secs(5 * 60);
const REPLACED_WITHIN: Duration = Duration::from_secs(10 * 60);
// A stream that ends sooner counts as a failure, whatever ended it.
const LASTED: Duration = Duration::from_secs(30);
const RETRY: Backoff = Backoff::new(30_000, 30 * 60 * 1_000);
// The poll while a stream works, for the change it missed.
const SLOW_POLL: Duration = Duration::from_secs(5 * 60);
// `poll_interval` as servers advertise it.
const POLL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Gate {
    offered: bool,
    in_front: bool,
    history: bool,
}

#[derive(Debug, Clone, Copy)]
struct Asked {
    // The newest event that asks. A pass begun after it answers it.
    said: Instant,
    from: Instant,
    // A pass was asked for, and the ask waits to see one succeed.
    sent: bool,
}

// Which vaults take live editing, as the scopes polls say it.
#[derive(Debug, Clone, Default)]
struct LiveVaults {
    polls: u64,
    // With the poll that first had it since one that didn't.
    since: BTreeMap<TeamId, u64>,
}

impl LiveVaults {
    fn polled(&mut self, now: &[TeamId]) {
        self.polls += 1;
        self.since.retain(|vault, _| now.contains(vault));
        for vault in now {
            self.since.entry(*vault).or_insert(self.polls);
        }
    }
}

// The queries the server left out of the open stream, each with the last poll before that. It never takes one back. A
// new stream reads every log again, so one is opened for them when a later poll has live editing in the vault, and not a
// second time until a poll was without it.
#[derive(Default)]
struct LeftOut {
    queries: Vec<(QueryPlace, u64)>,
    tried: BTreeMap<TeamId, u64>,
}

impl LeftOut {
    fn may_return(&self, query: &QueryPlace, vaults: &LiveVaults) -> bool {
        let since = vaults.since.get(&query.vault);
        let left_out = self.queries.iter().find(|(left_out, _)| left_out == query);
        since.is_some()
            && since != self.tried.get(&query.vault)
            && left_out.is_some_and(|(_, poll)| vaults.polls > *poll)
    }

    fn tries(&mut self, vaults: &LiveVaults) {
        for (query, _) in self.queries.drain(..) {
            if let Some(since) = vaults.since.get(&query.vault) {
                self.tried.insert(query.vault, *since);
            }
        }
    }
}

// What the passes, the scheduler's pace and the stream's task share.
#[derive(Debug, Clone)]
pub struct ChangeSignal(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    wake: Wake,
    gate: watch::Sender<Gate>,
    live_vaults: watch::Sender<LiveVaults>,
    open: AtomicBool,
    // When the last pass that read every scope began.
    read: Mutex<Option<Instant>>,
    asked: Mutex<Option<Asked>>,
    asks: Notify,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ChangeSignal {
    // No stream opens until the app is in front and a scopes body offers one.
    pub(crate) fn new(wake: Wake) -> Self {
        Self(Arc::new(Inner {
            wake,
            gate: watch::Sender::new(Gate::default()),
            live_vaults: watch::Sender::default(),
            open: AtomicBool::new(false),
            read: Mutex::default(),
            asked: Mutex::default(),
            asks: Notify::new(),
        }))
    }

    pub fn set_in_front(&self, in_front: bool) {
        self.change(|gate| gate.in_front = in_front);
    }

    pub fn is_open(&self) -> bool {
        self.0.open.load(Ordering::SeqCst)
    }

    pub(crate) fn offer(&self, offered: bool, history: bool) {
        self.change(|gate| {
            gate.offered = offered;
            gate.history = history;
        });
    }

    // After each scopes poll, also one that changed nothing.
    pub(crate) fn live_in(&self, vaults: &[TeamId]) {
        self.0.live_vaults.send_modify(|held| held.polled(vaults));
    }

    fn change(&self, change: impl FnOnce(&mut Gate)) {
        self.0.gate.send_if_modified(|gate| {
            let was = *gate;
            change(gate);
            *gate != was
        });
    }

    pub(crate) fn read_every_scope(&self, began: Instant) {
        *lock(&self.0.read) = Some(began);
    }

    pub(crate) fn pace(&self, advertised: Duration) -> Duration {
        if self.is_open() {
            advertised.max(SLOW_POLL)
        } else {
            advertised
        }
    }

    fn ask(&self, said: Instant, from: Instant) {
        let mut asked = lock(&self.0.asked);
        let from = asked.filter(|held| !held.sent).map_or(from, |held| held.from.min(from));
        *asked = Some(Asked {
            said,
            from,
            sent: false,
        });
        drop(asked);
        self.0.asks.notify_one();
    }

    // The scheduler drops a pass that failed for good, and the slow poll is minutes away. An event said meanwhile
    // stands in its place.
    fn sent(&self, asked: Asked, again: Instant) {
        lock(&self.0.asked).get_or_insert(Asked {
            from: again,
            sent: true,
            ..asked
        });
    }

    fn answered(&self, asked: Asked) -> bool {
        // The pass a sent ask waits for can begin at the instant of its event, never before it.
        lock(&self.0.read).is_some_and(|began| began > asked.said || (asked.sent && began == asked.said))
    }

    fn opened(&self) -> Open<'_> {
        self.set_open(true);
        Open(self)
    }

    fn set_open(&self, open: bool) {
        self.0.open.store(open, Ordering::SeqCst);
        self.0.wake.pace_changed();
    }
}

struct Open<'a>(&'a ChangeSignal);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.0.set_open(false);
    }
}

// The queries' sessions read their logs themselves once it is gone, whatever ended it.
struct Follows<'a>(&'a LiveFeed);

impl<'a> Follows<'a> {
    fn opened(live: &'a LiveFeed, queries: &[QueryPlace]) -> Self {
        live.opened(queries);
        Self(live)
    }
}

impl Drop for Follows<'_> {
    fn drop(&mut self) {
        self.0.lost();
    }
}

// How soon the stream may ask again. Each pass it asks for doubles the wait for the next, up to a poll's, and each poll
// interval gone by takes one back. So a change after a quiet spell is read at once, and over any longer stretch the
// stream asks for no more passes than polling makes, but for the first few.
#[derive(Debug)]
struct Allowance {
    spent: u32,
    counted: Instant,
    last: Instant,
}

impl Allowance {
    fn new(now: Instant) -> Self {
        Self {
            spent: 0,
            counted: now,
            last: now,
        }
    }

    fn due(&mut self, now: Instant) -> Instant {
        while self.spent > 0 && now - self.counted >= POLL {
            self.spent -= 1;
            self.counted += POLL;
        }
        if self.spent == 0 {
            self.counted = now;
            return now;
        }
        self.last + POLL.min(Duration::from_secs(1 << self.spent.min(6)))
    }

    fn spend(&mut self, now: Instant) {
        self.spent += 1;
        self.last = now;
    }
}

// Runs until its handle ends. It holds one stream at most, and none while the provider is stopped or the server offers
// none. An app that is not in front has one only while it follows a query someone edits together (0164).
pub fn listen(
    transport: Arc<dyn ServiceTransport>,
    signal: ChangeSignal,
    live: Option<LiveFeed>,
    stop: StopSignal,
    clock: Arc<dyn Clock>,
) -> EngineTask {
    EngineTask::run(async move {
        let listener = Listener {
            transport,
            signal: signal.clone(),
            followed: live
                .as_ref()
                .map_or_else(|| watch::Sender::new(Vec::new()).subscribe(), LiveFeed::followed),
            live,
            stop: stop.clone(),
            clock,
        };
        tokio::join!(pass_on(&signal, &stop), listener.run());
    })
}

async fn pass_on(signal: &ChangeSignal, stop: &StopSignal) {
    let mut allowance = Allowance::new(Instant::now());
    loop {
        let asked = *lock(&signal.0.asked);
        let Some(asked) = asked else {
            signal.0.asks.notified().await;
            continue;
        };
        let now = Instant::now();
        let due = asked.from.max(allowance.due(now));
        if due > now {
            tokio::select! {
                () = tokio::time::sleep_until(due) => {}
                () = signal.0.asks.notified() => {}
            }
            continue;
        }
        let Some(asked) = lock(&signal.0.asked).take() else {
            continue;
        };
        // Without a stream the poll comes as soon as a second ask would.
        if stop.is_stopped() || signal.answered(asked) || (asked.sent && !signal.is_open()) {
            continue;
        }
        allowance.spend(now);
        signal.sent(asked, now + POLL);
        signal.0.wake.pass_soon(PassReason::Signal);
    }
}

enum Ended {
    // Another query is to be followed, which takes a new stream.
    Follows,
    // One of these may be the reason, and the rest of the app needs a stream all the same.
    QueriesRefused(Vec<QueryPlace>),
    Closed(CloseReason),
    Lost,
    NotOpened(NoStream),
}

struct Listener {
    transport: Arc<dyn ServiceTransport>,
    signal: ChangeSignal,
    live: Option<LiveFeed>,
    followed: watch::Receiver<Vec<QueryPlace>>,
    stop: StopSignal,
    clock: Arc<dyn Clock>,
}

impl Listener {
    async fn run(self) {
        let mut failures = RETRY;
        let mut replaced = false;
        let mut refused: Option<Vec<QueryPlace>> = None;
        let mut left_out = LeftOut::default();
        let mut open_at = Instant::now();
        loop {
            self.allowed().await;
            tokio::select! {
                biased;
                () = self.barred() => continue,
                () = self.signal.0.wake.network_back() => {
                    failures.succeeded();
                    open_at = Instant::now() + draw(ALONE);
                    continue;
                }
                () = tokio::time::sleep_until(open_at) => {}
            }
            let (ended, lasted) = tokio::select! {
                biased;
                () = self.barred() => continue,
                () = self.signal.0.wake.network_back() => {
                    failures.succeeded();
                    open_at = Instant::now() + draw(ALONE);
                    continue;
                }
                ended = self.hear(refused.as_deref(), &mut left_out) => ended,
            };
            refused = None;
            if lasted {
                failures.succeeded();
            }
            let now = Instant::now();
            let (poll_in, reopen_in, floor_ms) = match &ended {
                Ended::Follows => {
                    open_at = now;
                    continue;
                }
                Ended::QueriesRefused(queries) => {
                    tracing::debug!("no sync event stream for these queries");
                    refused = Some(queries.clone());
                    open_at = now;
                    continue;
                }
                Ended::Closed(CloseReason::Replaced) => {
                    tracing::debug!(reason = "replaced", "sync event stream closed");
                    // Another client with this sign-in took it, and the two would go on taking it from each other.
                    if std::mem::replace(&mut replaced, true) {
                        return;
                    }
                    tokio::time::sleep(REPLACED + draw(REPLACED_WITHIN)).await;
                    continue;
                }
                Ended::Closed(reason) => {
                    tracing::debug!(reason = reason.as_str(), "sync event stream closed");
                    let wait = match reason {
                        CloseReason::TokenExpired | CloseReason::AccessChanged => (Duration::ZERO, draw(ALONE)),
                        _ => together(),
                    };
                    (Some(wait.0), wait.1, None)
                }
                Ended::Lost => {
                    tracing::debug!("sync event stream lost");
                    let wait = together();
                    (Some(wait.0), wait.1, None)
                }
                Ended::NotOpened(NoStream::HeldBack) => {
                    tracing::debug!("sync event stream held back");
                    (None, Duration::ZERO, Some(HELD_BACK_MS))
                }
                Ended::NotOpened(NoStream::Refused(error)) => {
                    tracing::debug!(code = error.code(), "no sync event stream");
                    // The pass that meets the same answer locks the device.
                    let removed = matches!(error, TransportError::DeviceRemoved).then_some(Duration::ZERO);
                    // Only a scopes poll that gets through says that the sign-in works again.
                    if matches!(error, TransportError::SignedOut) {
                        self.signal.offer(false, false);
                    }
                    (
                        removed,
                        Duration::ZERO,
                        retry_after_ms(&SyncError::Transport(error.clone())),
                    )
                }
            };
            if let Some(poll_in) = poll_in {
                self.signal.ask(now, now + poll_in);
            }
            open_at = now + reopen_in;
            if !lasted {
                open_at += Duration::from_millis(failures.failed(floor_ms));
            }
        }
    }

    async fn allowed(&self) {
        loop {
            self.stop.running().await;
            self.may_open(true).await;
            if !self.stop.is_stopped() {
                return;
            }
        }
    }

    async fn barred(&self) {
        tokio::select! {
            () = self.stop.stopped() => {}
            () = self.may_open(false) => {}
        }
    }

    // Returns once the gate and the queries followed say so.
    async fn may_open(&self, open: bool) {
        let (mut gate, mut followed) = (self.signal.0.gate.subscribe(), self.followed.clone());
        loop {
            let now = *gate.borrow_and_update();
            let follows = !followed.borrow_and_update().is_empty();
            if (now.offered && (now.in_front || follows)) == open {
                return;
            }
            // Without live editing nobody holds the sender.
            tokio::select! {
                _ = gate.changed() => {}
                Ok(()) = followed.changed() => {}
            }
        }
    }

    // A stream that follows more than it has to stays, since each new one is a read of every log and a pass. One that
    // follows none of `open` is for as long as all of them are wanted.
    async fn follows_another(&self, open: &[QueryPlace], follows: bool) {
        let changed = |wanted: &Vec<QueryPlace>| {
            let fewer = wanted.len() < open.len() && (wanted.is_empty() || !follows);
            fewer || wanted.iter().any(|query| !open.contains(query))
        };
        if self.followed.clone().wait_for(changed).await.is_err() {
            std::future::pending::<()>().await;
        }
    }

    async fn may_return(&self, left_out: &LeftOut) {
        let (mut vaults, mut followed) = (self.signal.0.live_vaults.subscribe(), self.followed.clone());
        loop {
            let returns = {
                let vaults = vaults.borrow_and_update();
                let followed = followed.borrow_and_update();
                followed.iter().any(|query| left_out.may_return(query, &vaults))
            };
            if returns {
                return;
            }
            tokio::select! {
                _ = vaults.changed() => {}
                Ok(()) = followed.changed() => {}
            }
        }
    }

    // One stream from its request to its end, and whether it held long enough to count as one that works. It follows
    // no query while the wanted ones are those `refused`.
    async fn hear(&self, refused: Option<&[QueryPlace]>, left_out: &mut LeftOut) -> (Ended, bool) {
        left_out.tries(&self.signal.0.live_vaults.borrow());
        let wanted = self.followed.borrow().clone();
        let follow = match &self.live {
            Some(live) if refused != Some(wanted.as_slice()) => live.asks(&wanted).await,
            _ => None,
        };
        let follows = follow.is_some();
        let mut stream = match self.transport.events(FIRST_COMMENT, follow).await {
            Ok(stream) => stream,
            Err(NoStream::Refused(error)) if follows && self.signal.0.gate.borrow().in_front && is_final(&error) => {
                return (Ended::QueriesRefused(wanted), false);
            }
            Err(none) => return (Ended::NotOpened(none), false),
        };
        tracing::debug!(follows, "sync event stream opened");
        let opened = Instant::now();
        let _open = self.signal.opened();
        let _heard = self
            .live
            .as_ref()
            .filter(|_| follows)
            .map(|live| Follows::opened(live, &wanted));
        self.signal.ask(opened, opened);
        let ended = loop {
            let event = tokio::select! {
                biased;
                event = self.next(stream.as_mut()) => event,
                () = self.follows_another(&wanted, follows) => break Ended::Follows,
                () = self.may_return(left_out) => break Ended::Follows,
            };
            match event {
                Some(ServerEvent::Comment) => {}
                Some(ServerEvent::Live(event)) => {
                    if let Some(live) = &self.live {
                        if matches!(event.news, LiveNews::Refused) {
                            let polls = self.signal.0.live_vaults.borrow().polls;
                            left_out.queries.push((event.query.clone(), polls));
                        }
                        live.heard(&event);
                    }
                }
                Some(ServerEvent::Changed(scope)) => {
                    if scope != ScopeName::History || self.signal.0.gate.borrow().history {
                        let now = Instant::now();
                        self.signal.ask(now, now);
                    }
                }
                Some(ServerEvent::Closed(reason)) => break Ended::Closed(reason),
                None => break Ended::Lost,
            }
        };
        (ended, opened.elapsed() >= LASTED)
    }

    async fn next(&self, stream: &mut dyn EventStream) -> Option<ServerEvent> {
        let (since, wall_ms) = (Instant::now(), self.clock.now_ms());
        let silence_ms = i64::try_from(SILENCE.as_millis()).unwrap_or(i64::MAX);
        let next = stream.next();
        tokio::pin!(next);
        loop {
            if let Ok(event) = tokio::time::timeout(SILENCE_CHECK, &mut next).await {
                return event;
            }
            if since.elapsed() >= SILENCE || self.clock.now_ms().saturating_sub(wall_ms) >= silence_ms {
                return None;
            }
        }
    }
}

// Whether it is an answer about what was asked, and not about the sign-in, the device's row or the moment.
fn is_final(error: &TransportError) -> bool {
    match error {
        TransportError::NotFound
        | TransportError::SeatRequired
        | TransportError::FeatureRequired
        | TransportError::LicenseExpired
        | TransportError::Vault(_)
        | TransportError::DeviceNotApproved
        | TransportError::InteractiveSignInRequired
        | TransportError::StepUpRequired(_)
        | TransportError::ValidationFailed => true,
        TransportError::Server { status, .. } => (400..500).contains(status),
        _ => false,
    }
}

pub(super) fn draw(within: Duration) -> Duration {
    let within_ms = u64::try_from(within.as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(Uuid::new_v4().as_u64_pair().0 % within_ms.saturating_add(1))
}

// The poll and the next stream after the server stopped, at one random moment.
fn together() -> (Duration, Duration) {
    let wait = draw(TOGETHER);
    (wait, wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_after_a_quiet_spell_is_due_at_once_and_a_burst_waits_longer_each_time() {
        let start = Instant::now();
        let mut allowance = Allowance::new(start);
        let mut waits = Vec::new();

        let mut now = start;
        for _ in 0..8 {
            let due = allowance.due(now).max(now);
            waits.push((due - now).as_secs());
            now = due;
            allowance.spend(now);
        }
        let quiet = now + POLL * 10;

        assert_eq!(waits[..6], [0, 2, 4, 8, 16, 32]);
        assert!(waits[6..].iter().all(|wait| *wait <= 60), "{waits:?}");
        assert_eq!(allowance.due(quiet), quiet);
    }

    // A server that says "changed" all day is asked no more often than a poll would, but for the first few.
    #[test]
    fn a_day_of_events_asks_for_no_more_passes_than_a_day_of_polls() {
        let start = Instant::now();
        let mut allowance = Allowance::new(start);
        let day = Duration::from_secs(24 * 3600);

        let (mut now, mut passes) = (start, 0_u32);
        while now - start < day {
            if allowance.due(now) <= now {
                allowance.spend(now);
                passes += 1;
            }
            now += Duration::from_secs(1);
        }

        assert!(passes <= 24 * 60 + 7, "{passes}");
    }

    #[test]
    fn a_draw_stays_within_its_bound() {
        for _ in 0..1_000 {
            assert!(draw(ALONE) <= ALONE);
        }
    }
}

#[cfg(test)]
#[path = "signal_follow_tests.rs"]
mod follow_tests;
