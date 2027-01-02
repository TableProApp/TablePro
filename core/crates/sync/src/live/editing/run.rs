// The task of one query: one half sends what the session says is due, the other reads what came (0164).

use std::collections::HashMap;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use tablepro_keys::encoding::{LiveLogId, LiveSessionId, Version};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::{Sender, SnapshotHead};
use tokio::sync::{Mutex, mpsc};
use tokio::time::Instant;

use super::query::{Inner, LiveListener};
use super::state::Came;
use crate::api::error::SyncError;
use crate::api::ids::EpochId;
use crate::api::key_flows::VaultKeyAt;
use crate::api::transport::{DpopKey, TransportError};
use crate::engine::offline;
use crate::live::calls::{LiveEvent, LiveNews, LogPage, NotTaken, Shown};
use crate::live::feed::Heard;
use crate::live::{Due, Here, Millis, Numbered, Out, Over, Refused, SentBatch};

// Without a stream that follows the query.
const POLL: Duration = Duration::from_secs(3);
const KEY_AGAIN: Duration = Duration::from_secs(3);
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LAST_WAIT: Duration = Duration::from_secs(60);
const PASS_AGAIN: Millis = 15_000;
const STORE_AGAIN: Millis = 5_000;
const LEAVES_WITHIN: Duration = Duration::from_secs(8);
// A log or a session that ends again and again is the server's doing or someone's, and the person decides then.
const REJOINS: usize = 3;
const REJOINS_WITHIN: Millis = 10 * 60_000;
// The timers here stop while the device sleeps, and the wall clock doesn't.
const SLEPT_MS: i64 = 10_000;

pub(super) struct Run {
    pub(super) inner: Arc<Inner>,
    pub(super) keys: Mutex<HashMap<Version, Arc<VaultKeyAt>>>,
    asked_for_a_pass: std::sync::Mutex<Option<Millis>>,
}

// However the task ends, whoever waits in `leave` goes on.
struct Done(Arc<Inner>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.lock().following = None;
        self.0.done.send_replace(true);
    }
}

enum Step {
    Wait(Option<Millis>),
    Store,
    Again,
    Seal,
    Rejoin,
    Done,
}

enum ReadOn {
    // Nothing to read until someone asks.
    Rest,
    In(Duration),
    Failed(Option<Millis>),
}

pub(super) struct NotRead {
    why: Refused,
    // The log has no snapshot yet.
    starts: bool,
}

// What `send_batch` needs of the session it is for.
struct Name {
    log: LiveLogId,
    session: LiveSessionId,
}

impl Run {
    pub(super) fn new(inner: Arc<Inner>) -> Self {
        Self {
            inner,
            keys: Mutex::default(),
            asked_for_a_pass: std::sync::Mutex::default(),
        }
    }

    pub(super) async fn run(self, listener: Arc<dyn LiveListener>, heard: mpsc::UnboundedReceiver<Heard>) {
        let _done = Done(Arc::clone(&self.inner));
        tokio::select! {
            () = self.sending() => {}
            () = self.reading(heard) => {}
            () = self.telling(listener.as_ref()) => {}
            () = self.joining() => {}
            () = self.left_too_long() => self.finish().await,
        }
    }

    // Whatever it waits for then: an answer, the app, a key.
    async fn left_too_long(&self) {
        self.leaves().await;
        tokio::time::sleep(LEAVES_WITHIN).await;
    }

    // No foreign call runs under a lock (core ADR 0002).
    async fn telling(&self, listener: &dyn LiveListener) {
        loop {
            self.inner.raised.notified().await;
            listener.changed();
        }
    }

    // Catching up has an end, also while a call gets no answer.
    async fn joining(&self) {
        loop {
            let now = self.inner.now();
            let (until, is_late) = self.inner.lock().looks_at_joining(now);
            if is_late {
                self.inner.tell();
            }
            let moved = self.inner.moved.notified();
            match until {
                Some(until) => {
                    let wait = Duration::from_millis(until.saturating_sub(now));
                    tokio::select! {
                        () = moved => {}
                        () = tokio::time::sleep(wait) => {}
                    }
                }
                None => moved.await,
            }
        }
    }

    async fn sending(&self) {
        let clock = &self.inner.parts.clock;
        let mut before = (self.inner.now(), clock.now_ms());
        loop {
            let after = (self.inner.now(), clock.now_ms());
            let ran = i64::try_from(after.0 - before.0).unwrap_or(i64::MAX);
            if (after.1 - before.1).saturating_sub(ran) > SLEPT_MS {
                self.lost_touch();
            }
            before = after;
            match self.next_step() {
                Step::Done => return self.finish().await,
                Step::Store => {
                    self.store().await;
                }
                Step::Again => self.send_again().await,
                Step::Seal => self.seal().await,
                Step::Rejoin => self.rejoin().await,
                Step::Wait(until) => {
                    let kicked = self.inner.kick.notified();
                    match until {
                        Some(until) => {
                            let wait = Duration::from_millis(until.saturating_sub(self.inner.now()));
                            tokio::select! {
                                () = kicked => {}
                                () = tokio::time::sleep(wait) => {}
                            }
                        }
                        None => kicked.await,
                    }
                }
            }
        }
    }

    fn lost_touch(&self) {
        let mut state = self.inner.lock();
        state.up = false;
        state.session.lost_touch();
        state.wants_read = true;
        drop(state);
        self.inner.read.notify_one();
        self.inner.kick.notify_one();
        self.inner.tell();
    }

    fn next_step(&self) -> Step {
        let now = self.inner.now();
        let mut state = self.inner.lock();
        if state.drop_silent(now) {
            self.inner.tell();
        }
        let silent_at = state.people.goes_at();
        if state.leaving {
            let over = state.session.over().is_some() || state.stopped.is_some() || state.next.is_some();
            if over || state.waits_for_kept || state.session.has_left() {
                return Step::Done;
            }
        }
        if state.stopped.is_some_and(|(_, again)| !again) {
            return Step::Wait(None);
        }
        // The app has to take the new session or put the old text somewhere first.
        if state.waits_for_kept || state.next.is_some() {
            let store_at = state.stays.as_ref().and_then(|mine| mine.store_at);
            if store_at.is_some_and(|at| at <= now) {
                return Step::Store;
            }
            return Step::Wait([silent_at, store_at].into_iter().flatten().min());
        }
        if state.session.is_caught_up() && state.session.asks_for_end() && !state.wants_read {
            state.wants_read = true;
            self.inner.read.notify_one();
        }
        match state.session.due(now) {
            Some(Due::Store) => return Step::Store,
            Some(Due::Again) => return Step::Again,
            Some(Due::Batch | Due::Cursor | Due::Snapshot) => return Step::Seal,
            None => {}
        }
        let wakes_at = state.session.wakes_at();
        if let Some(over) = state.session.over()
            && state.stopped.is_none()
        {
            state.rejoined.retain(|at| at + REJOINS_WITHIN > now);
            let by_itself =
                matches!(over, Over::Session | Over::Log | Over::OldDraft) && state.rejoined.len() < REJOINS;
            if by_itself || std::mem::take(&mut state.asked_again) {
                return Step::Rejoin;
            }
            let code = match over {
                Over::Split => "sync.live.split",
                Over::OldKey => "sync.live.old_key",
                Over::Person => state.person_code.unwrap_or("sync.live.refused"),
                Over::Session | Over::Log | Over::OldDraft => "sync.live.ended",
            };
            state.stop(code, true);
            self.inner.tell();
        }
        Step::Wait([silent_at, wakes_at].into_iter().flatten().min())
    }

    // Nothing of theirs waits, so the row goes. Otherwise it has the typing for the next time.
    async fn finish(&self) {
        let waits = {
            let state = self.inner.lock();
            // `close` stored it, and another `LiveEditing` may have the file by now.
            if state.is_closed() {
                return;
            }
            state.session.text().delivery() != live_text::Delivery::UpToDate || state.waits_for_kept
        };
        let drafts = &self.inner.parts.drafts;
        let ended = if waits {
            self.store().await;
            Ok(())
        } else {
            let _one = self.inner.storing.lock().await;
            drafts.discard(&self.inner.place).await
        };
        if let Err(error) = ended {
            tracing::warn!(code = error.code(), "a live draft stays after its session");
        }
    }

    // True once it is on the disk.
    pub(super) async fn store(&self) -> bool {
        let _one = self.inner.storing.lock().await;
        let Some(draft) = self.inner.lock().draft_to_store() else {
            return true;
        };
        let stored = match draft {
            Ok(draft) => self
                .inner
                .parts
                .drafts
                .save(&self.inner.place, &draft)
                .await
                .map_err(|error| error.code()),
            Err(error) => Err(error.code()),
        };
        let now = self.inner.now();
        let mut state = self.inner.lock();
        let code = stored.err();
        if code.is_some() {
            state.not_stored(now + STORE_AGAIN);
        }
        if state.not_stored != code {
            state.not_stored = code;
            self.inner.tell();
        }
        code.is_none()
    }

    async fn send_again(&self) {
        let is_stored = self.inner.lock().is_stored();
        let stored = is_stored || self.store().await;
        let taken = {
            let mut state = self.inner.lock();
            if state.waits_for_kept {
                return;
            }
            let name = name(&state.session);
            state.session.take_again().map(|(_, sent)| (name, sent))
        };
        if let Some((name, sent)) = taken {
            self.send_batch(stored, name, sent).await;
        }
    }

    // The key is asked for each message, since the vault may have a new one or none any more by now.
    async fn seal(&self) {
        let sealing = async { self.inner.parts.keys()?.vault_sealing_key(self.inner.place.vault).await };
        let key = match sealing.await {
            Ok(key) => key,
            Err(error) => {
                tracing::debug!(code = error.code(), "no key to seal a live message with");
                let now = self.inner.now();
                let mut state = self.inner.lock();
                state.refused = Some(error.code());
                state.session.no_key(now, Some(STORE_AGAIN));
                drop(state);
                self.ask_for_a_pass();
                return;
            }
        };
        let now = self.inner.now();
        let (name, out, wants_key) = {
            let mut state = self.inner.lock();
            // The app may have taken another session while the key was read.
            if state.waits_for_kept {
                return;
            }
            if key.version() > state.session.newest() {
                state.session.newest_key(now, key.version());
            }
            let asked = state.session.conflict().is_some();
            let out = state.session.take(now, &key);
            if state.session.conflict().is_some() != asked {
                self.inner.tell();
            }
            (name(&state.session), out, state.session.wants_key().is_some())
        };
        if wants_key {
            self.ask_for_a_pass();
        }
        match out {
            Ok(Some(Out::Batch(_, sent))) => {
                let stored = self.store().await;
                self.send_batch(stored, name, sent).await;
            }
            Ok(Some(Out::Cursor { sealed, store })) => {
                let refused = if store && !self.store().await {
                    Some(Refused::Later(Some(STORE_AGAIN)))
                } else {
                    self.show(&name, &sealed).await.err()
                };
                let now = self.inner.now();
                let mut state = self.inner.lock();
                match refused {
                    None => state.session.cursor_taken(),
                    Some(why) => state.session.cursor_refused(now, why),
                }
            }
            Ok(Some(Out::Snapshot(head, sealed))) => {
                let refused = self.put_snapshot(&name, &head, &sealed).await.err();
                let now = self.inner.now();
                let mut state = self.inner.lock();
                match refused {
                    None => {
                        let starts = state.session.owes_the_start();
                        state.session.snapshot_there(head.number);
                        // The log was not there to read before.
                        if starts {
                            state.wants_read = true;
                            self.inner.read.notify_one();
                        }
                    }
                    Some(why) => state.session.snapshot_refused(now, head.number, why),
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(code = error.code(), "a live message was not sealed");
                self.inner.lock().session.no_key(now, Some(STORE_AGAIN));
            }
        }
    }

    async fn show(&self, name: &Name, sealed: &Sealed) -> Result<(), Refused> {
        let (place, transport, proof) = (&self.inner.place, &self.inner.parts.transport, self.proof().await?);
        let answer = transport
            .show_live(place, Some(name.log), name.session, sealed, &proof)
            .await;
        self.answered(answer)
    }

    async fn put_snapshot(&self, name: &Name, head: &SnapshotHead, sealed: &Sealed) -> Result<(), Refused> {
        let (place, transport, proof) = (&self.inner.place, &self.inner.parts.transport, self.proof().await?);
        let answer = transport.put_live_snapshot(place, name.log, head, sealed, &proof).await;
        self.answered(answer)
    }

    async fn send(&self, name: &Name, sent: &SentBatch) -> Result<(EpochId, u64), Refused> {
        let (place, transport, proof) = (&self.inner.place, &self.inner.parts.transport, self.proof().await?);
        let answer = transport.send_live(place, name.log, name.session, sent, &proof).await;
        self.answered(answer)
    }

    pub(super) async fn page(&self, log: LiveLogId, after: Option<u64>) -> Result<LogPage, NotRead> {
        let (place, transport) = (&self.inner.place, &self.inner.parts.transport);
        let proof = self.proof().await.map_err(|why| NotRead { why, starts: false })?;
        let answer = transport.read_live(place, log, after, &proof).await;
        let starts = matches!(&answer, Err(not) if not.is_starting());
        self.answered(answer).map_err(|why| NotRead { why, starts })
    }

    async fn send_batch(&self, stored: bool, name: Name, sent: SentBatch) {
        let answer = if stored {
            self.send(&name, &sent).await
        } else {
            Err(Refused::Later(Some(STORE_AGAIN)))
        };
        let now = self.inner.now();
        let mut state = self.inner.lock();
        match answer {
            Ok((epoch, _)) => {
                state.session.epoch(epoch);
                state.session.numbered(sent.count);
                // The stream brings it, or else the next read.
                if !state.up {
                    state.wants_read = true;
                    self.inner.read.notify_one();
                }
            }
            Err(why) => state.session.refused(now, sent.count, why),
        }
        drop(state);
        self.inner.tell();
    }

    // None when a live call has to wait, or this device may not make one.
    pub(super) async fn proof(&self) -> Result<DpopKey, Refused> {
        let keys = self.inner.parts.keys().map_err(|_| Refused::Later(None))?;
        match keys.dpop_key().await {
            Ok(Some(proof)) => Ok(proof),
            Ok(None) => self.answered(Err(TransportError::DeviceNotApproved.into())),
            Err(error) => {
                tracing::debug!(code = error.code(), "no proof for a live call");
                Err(Refused::Later(None))
            }
        }
    }

    // What every answer says of the person and the network.
    pub(super) fn answered<T>(&self, answer: Result<T, NotTaken>) -> Result<T, Refused> {
        let away = matches!(&answer, Err(not) if offline(&SyncError::Transport(not.error.clone())));
        let mut state = self.inner.lock();
        if state.away != away {
            state.away = away;
            self.inner.tell();
        }
        state.refused = answer.as_ref().err().map(|not| code_of(&not.error));
        answer.map_err(|not| {
            if not.why == Refused::Over(Over::Person) {
                state.person_code = Some(code_of(&not.error));
            }
            not.why
        })
    }

    pub(super) fn ask_for_a_pass(&self) {
        let now = self.inner.now();
        let mut asked = self
            .asked_for_a_pass
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if asked.is_none_or(|at| now >= at + PASS_AGAIN) {
            *asked = Some(now);
            self.inner
                .parts
                .journal
                .pass_soon(crate::api::control::PassReason::Signal);
        }
    }

    async fn reading(&self, mut heard: mpsc::UnboundedReceiver<Heard>) {
        let mut wait = FIRST_WAIT;
        let mut read_at = Some(Instant::now());
        loop {
            let due = async {
                match read_at {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                one = heard.recv() => match one {
                    None => return std::future::pending().await,
                    Some(Heard::Opened) => {
                        let mut state = self.inner.lock();
                        state.up = true;
                        state.session.start_goes_now();
                        drop(state);
                        self.inner.kick.notify_one();
                        read_at = Some(Instant::now());
                    }
                    Some(Heard::Lost) => {
                        self.lost_touch();
                        read_at = Some(Instant::now());
                    }
                    Some(Heard::Event(event)) => {
                        if self.event(*event).await {
                            read_at = Some(Instant::now());
                        }
                    }
                },
                () = self.inner.read.notified() => {
                    let (failed, now) = {
                        let mut state = self.inner.lock();
                        (std::mem::take(&mut state.read_failed), std::mem::take(&mut state.reads_now))
                    };
                    if now {
                        wait = FIRST_WAIT;
                        read_at = Some(Instant::now());
                    } else {
                        // A server that fails is not asked sooner because someone types.
                        let soon = if failed { FIRST_WAIT } else { Duration::ZERO };
                        read_at = Some(read_at.unwrap_or_else(|| Instant::now() + soon));
                    }
                }
                () = pin!(due) => {
                    self.inner.lock().wants_read = false;
                    let on = self.read().await;
                    read_at = match on {
                        ReadOn::Rest => None,
                        ReadOn::In(at) => Some(Instant::now() + at),
                        ReadOn::Failed(asked) => {
                            let at_least = asked.map_or(Duration::ZERO, Duration::from_millis);
                            let next = Instant::now() + wait.max(at_least);
                            wait = (wait * 2).min(LAST_WAIT);
                            Some(next)
                        }
                    };
                    if !matches!(on, ReadOn::Failed(_)) {
                        wait = FIRST_WAIT;
                    }
                }
            }
        }
    }

    // True when the log has to be read.
    async fn event(&self, event: LiveEvent) -> bool {
        {
            let mut state = self.inner.lock();
            if let Some(epoch) = event.epoch {
                state.session.epoch(epoch);
            }
            if state.session.over().is_some() || event.log.is_some_and(|log| log != state.session.name().log) {
                drop(state);
                self.inner.kick.notify_one();
                return false;
            }
        }
        let queued_to = self.inner.lock().queued_to;
        let read = match event.news {
            LiveNews::Ended => {
                self.inner.lock().session.log_ended();
                false
            }
            LiveNews::Batch(batch) => {
                let came = self.with_keys(vec![batch]).await;
                let mut state = self.inner.lock();
                let fits = state.queue(came);
                drop(state);
                self.take_if_alone();
                !fits
            }
            LiveNews::Shown(shown) => {
                self.look_at(shown).await;
                false
            }
            // Nothing was left out, so it is about a snapshot, which has to be of the last mark.
            LiveNews::Moved { number: Some(number) } if number <= queued_to => {
                let mut state = self.inner.lock();
                let starts = state.session.owes_the_start();
                state.session.snapshot_there(number);
                starts
            }
            LiveNews::Moved { .. } => true,
            // The read says why, and the session stops with that. If it gets an answer all the same, it goes on reading.
            LiveNews::Refused => {
                self.lost_touch();
                true
            }
        };
        self.inner.kick.notify_one();
        self.inner.tell();
        read
    }

    pub(super) async fn look_at(&self, shown: Shown) {
        let key = self.key(shown.sealed.kv).await;
        let now = self.inner.now();
        let mut state = self.inner.lock();
        if shown.log.is_some_and(|log| log != state.session.name().log) {
            return;
        }
        match state.session.cursor(now, shown.from, &shown.sealed, &key) {
            Ok(Here::Yes) => state.saw(shown.from, now),
            Ok(Here::Left) => {
                state.left(shown.from);
            }
            Ok(Here::Unknown) => {}
            Err(error) => tracing::debug!(code = error.code(), "a live cursor message was not read"),
        }
    }

    // Reads on from the last batch here to the log's end.
    async fn read(&self) -> ReadOn {
        if self.inner.lock().needs_key.is_some() {
            self.ask_for_a_pass();
            if !self.look_for_keys().await {
                return ReadOn::In(KEY_AGAIN);
            }
        }
        loop {
            let (log, after, newest) = {
                let state = self.inner.lock();
                let rests = state.session.over().is_some() || state.next.is_some();
                // `seal` asks again once the server has it.
                if rests || state.session.owes_the_start() || state.stopped.is_some_and(|(_, again)| !again) {
                    return ReadOn::Rest;
                }
                (state.session.name().log, state.queued_to, state.session.newest())
            };
            let page = match self.page(log, Some(after)).await {
                Ok(page) => page,
                Err(NotRead { why, starts }) => {
                    let now = self.inner.now();
                    if starts && self.inner.lock().starts_again(now) {
                        self.inner.kick.notify_one();
                        return ReadOn::Rest;
                    }
                    let wait = match why {
                        Refused::Later(wait) => wait,
                        Refused::Over(over) => {
                            self.inner.lock().session.ends(over);
                            self.inner.kick.notify_one();
                            self.inner.tell();
                            return ReadOn::Rest;
                        }
                        _ => None,
                    };
                    return ReadOn::Failed(wait);
                }
            };
            let came = self.with_keys(page.batches).await;
            {
                let now = self.inner.now();
                let mut state = self.inner.lock();
                state.session.epoch(page.epoch);
                if state.session.over().is_some() || state.session.name().log != log {
                    drop(state);
                    self.inner.kick.notify_one();
                    return ReadOn::Rest;
                }
                let fits = state.queue(came);
                if !page.more {
                    if !fits || state.queued_to < page.number {
                        return ReadOn::Failed(None);
                    }
                    state.end = Some((page.number, newest));
                    state.look_at_the_end(now);
                }
            }
            for shown in page.shown {
                self.look_at(shown).await;
            }
            self.take_if_alone();
            self.inner.kick.notify_one();
            self.inner.tell();
            if !page.more {
                break;
            }
        }
        let state = self.inner.lock();
        if state.needs_key.is_some() {
            ReadOn::In(KEY_AGAIN)
        } else if state.up {
            ReadOn::Rest
        } else {
            ReadOn::In(POLL)
        }
    }

    // While the app takes nothing, such as before it shows the text and after the person left.
    fn take_if_alone(&self) {
        let now = self.inner.now();
        let mut state = self.inner.lock();
        if !state.attached {
            state.receive(now, None);
            if state.wants_read {
                self.inner.read.notify_one();
            }
        }
    }

    // True when nothing waits for a key any more.
    async fn look_for_keys(&self) -> bool {
        let Some(version) = self.inner.lock().needs_key else {
            return true;
        };
        let key = self.key(version).await;
        if !matches!(*key, VaultKeyAt::Held(_)) {
            return false;
        }
        let mut state = self.inner.lock();
        for came in &mut state.inbox {
            if came.batch.sealed.kv == version {
                came.key = Arc::clone(&key);
            }
        }
        state.needs_key = None;
        drop(state);
        self.take_if_alone();
        self.inner.tell();
        true
    }

    pub(super) async fn with_keys(&self, batches: Vec<Numbered>) -> Vec<Came> {
        let mut came = Vec::with_capacity(batches.len());
        for batch in batches {
            let key = self.key(batch.sealed.kv).await;
            came.push(Came { batch, key });
        }
        came
    }

    // Only for opening. One the device holds stays good for as long as the query is open.
    pub(super) async fn key(&self, version: Version) -> Arc<VaultKeyAt> {
        let mut keys = self.keys.lock().await;
        if let Some(key) = keys.get(&version) {
            return Arc::clone(key);
        }
        let read = async {
            self.inner
                .parts
                .keys()?
                .vault_key_at(self.inner.place.vault, version)
                .await
        };
        let key = match read.await {
            Ok(key) => Arc::new(key),
            Err(error) => {
                tracing::debug!(code = error.code(), "a vault key was not read");
                return Arc::new(VaultKeyAt::NotYet);
            }
        };
        if matches!(*key, VaultKeyAt::Held(_)) {
            keys.insert(version, Arc::clone(&key));
            let now = self.inner.now();
            let mut state = self.inner.lock();
            if version > state.session.newest() {
                state.session.newest_key(now, version);
            }
        }
        key
    }
}

// The server's own codes that say something the app words.
pub(super) fn code_of(error: &TransportError) -> &'static str {
    match error {
        TransportError::Server { code, .. } => match code.as_str() {
            "live_full" => "sync.live.full",
            "live_format" => "sync.live.format",
            "live_starting" => "sync.live.starting",
            _ => error.code(),
        },
        _ => error.code(),
    }
}

fn name(session: &crate::live::LiveSession) -> Name {
    Name {
        log: session.name().log,
        session: session.id(),
    }
}

pub(super) fn me(session: &crate::live::LiveSession) -> Sender {
    Sender {
        account: session.account(),
        session: session.id(),
    }
}
