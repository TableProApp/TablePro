// One query someone edits together, as the app holds it. The calls here come from the app's own thread and none of them
// waits for the network.

use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use live_text::{Change, Edit, Selection, UndoStep, with_plain_line_ends};
use tokio::sync::{Notify, watch};
use tokio::task::AbortHandle;

use super::Parts;
use super::state::{LiveState, LiveTaken, State, difference};
use crate::live::{Millis, QueryPlace};

// From here on a replacement is looked through for what stays, so that formatting a query doesn't take it from under
// everyone's caret. In UTF-16 units.
const LARGE: u32 = 32;

// Told that `take` has something, on a runtime thread. It only schedules a call on the app's own thread.
pub trait LiveListener: Send + Sync {
    fn changed(&self);
}

pub(super) struct Inner {
    pub(super) parts: Arc<Parts>,
    pub(super) place: QueryPlace,
    pub(super) state: Mutex<State>,
    // The sending half looks again at what is due, and the reading half at whether to read.
    pub(super) kick: Notify,
    pub(super) read: Notify,
    pub(super) raised: Notify,
    // Something changed that can begin or end the wait for the others' text.
    pub(super) moved: Notify,
    told: AtomicBool,
    // One draft at a time, so that an older one never comes after a newer one.
    pub(super) storing: tokio::sync::Mutex<()>,
    pub(super) left: watch::Sender<bool>,
    pub(super) done: watch::Sender<bool>,
}

impl Inner {
    pub(super) fn new(parts: Arc<Parts>, place: QueryPlace, state: State) -> Self {
        Self {
            parts,
            place,
            state: Mutex::new(state),
            kick: Notify::new(),
            read: Notify::new(),
            raised: Notify::new(),
            moved: Notify::new(),
            told: AtomicBool::new(false),
            storing: tokio::sync::Mutex::default(),
            left: watch::Sender::new(false),
            done: watch::Sender::new(false),
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn now(&self) -> Millis {
        self.parts.now()
    }

    // The app hears of it once, however much comes before it takes it.
    pub(super) fn tell(&self) {
        self.moved.notify_one();
        if !self.told.swap(true, Ordering::SeqCst) {
            self.raised.notify_one();
        }
    }

    pub(super) fn look_again(&self) {
        self.kick.notify_one();
        self.moved.notify_one();
        if self.lock().wants_read {
            self.read.notify_one();
        }
    }
}

// Dropping it ends the task. What was typed is in the draft file by then, but for the last half second.
pub struct LiveQuery {
    pub(super) inner: Arc<Inner>,
    pub(super) task: AbortHandle,
}

impl Drop for LiveQuery {
    fn drop(&mut self) {
        self.inner.lock().leaving = true;
        self.task.abort();
    }
}

impl LiveQuery {
    // The text for the editor. From this call on the app has to `take` what comes.
    pub fn attach(&self) -> String {
        let mut state = self.inner.lock();
        state.attached = true;
        state.session.text().text()
    }

    pub fn state(&self) -> LiveState {
        self.inner.lock().shown(self.inner.now())
    }

    // What the person changed in the editor, before the editor takes anything else. True when `take` has a correction
    // for it at once. After an error the editor and the session have two texts, so the session has stopped.
    pub fn edited(&self, edits: &[Edit], step: UndoStep) -> bool {
        let now = self.inner.now();
        let mut state = self.inner.lock();
        let smaller = smaller(state.session.text(), edits);
        let fixes = match state.session.typed(now, smaller.as_deref().unwrap_or(edits), &[], step) {
            Ok(fixes) => fixes,
            Err(error) => {
                state.stop(error.code(), false);
                state.attached = false;
                drop(state);
                self.inner.tell();
                self.inner.kick.notify_one();
                return false;
            }
        };
        state.typed_while_away |= state.away;
        let has_fixes = !fixes.is_empty();
        if has_fixes {
            state.fixes.push(fixes);
        }
        drop(state);
        self.inner.kick.notify_one();
        has_fixes
    }

    // The word of an input method that came in with `UndoStep::None` stays.
    pub fn accepted(&self, ranges: &[(u32, u32)], joined: bool) {
        // Ranges that don't fit the text leave it without a step of its own to undo.
        if let Err(error) = self.inner.lock().session.accepted(ranges, joined) {
            tracing::debug!(code = error.code(), "an accepted word has no undo step");
        }
    }

    pub fn selected(&self, selections: &[Selection]) {
        self.inner.lock().session.selected(selections);
        self.inner.kick.notify_one();
    }

    // What the editor has to change, in the text as the app has it after every `take` so far.
    pub fn undo(&self) -> Option<Vec<Edit>> {
        self.steps(crate::live::LiveSession::undo)
    }

    pub fn redo(&self) -> Option<Vec<Edit>> {
        self.steps(crate::live::LiveSession::redo)
    }

    fn steps(&self, step: fn(&mut crate::live::LiveSession, Millis) -> Option<Vec<Edit>>) -> Option<Vec<Edit>> {
        let edits = step(&mut self.inner.lock().session, self.inner.now());
        self.inner.kick.notify_one();
        edits
    }

    // What came since the last call. With a word open in an input method, `word` is its place, and a batch that would
    // change it waits for the next call, which the app makes once the word is done.
    pub fn take(&self, word: Option<RangeInclusive<u32>>) -> LiveTaken {
        self.inner.told.store(false, Ordering::SeqCst);
        let (taken, more) = self.inner.lock().take(self.inner.now(), word.as_ref());
        if more {
            self.inner.tell();
        }
        self.inner.look_again();
        taken
    }

    // The text of `LiveTaken::mine` is in a tab of its own.
    pub fn kept(&self) {
        let now = self.inner.now();
        self.inner.lock().kept(now);
        self.inner.look_again();
    }

    // The person looked at a text that came under an older key, and goes on with it.
    pub fn decided(&self) {
        let now = self.inner.now();
        self.inner.lock().session.person_decided(now);
        self.inner.tell();
        self.inner.look_again();
    }

    pub fn resume(&self) {
        self.inner.lock().session.resume();
        self.inner.tell();
        self.inner.look_again();
    }

    // Right before the app saves `text`. The save waits for nothing here.
    pub fn saves(&self, text: &str) {
        let now = self.inner.now();
        self.inner.lock().session.saves(now, &with_plain_line_ends(text));
        self.inner.look_again();
    }

    // The saved query, each time it has another change tag. If the save came from this log, nothing happens.
    pub fn saved_copy(&self, change_tag: String, text: &str) {
        let now = self.inner.now();
        let text = with_plain_line_ends(text);
        self.inner.lock().session.saved_copy(now, change_tag, &text);
        self.inner.tell();
        self.inner.look_again();
    }

    // The saved text, where someone saved it outside and it can't go in by itself.
    pub fn conflict(&self) -> Option<String> {
        self.inner.lock().session.conflict().map(str::to_owned)
    }

    // The person picked between the text here and `shown`, which `conflict` had. Returns what the editor has to change,
    // or None when something else is the saved text by now: nothing is settled then.
    pub fn settle_conflict(&self, shown: &str, take_the_saved: bool) -> Option<Vec<Edit>> {
        let now = self.inner.now();
        let mut state = self.inner.lock();
        let saved = state.session.conflict().filter(|saved| *saved == shown)?.to_owned();
        let mut edits = Vec::new();
        if take_the_saved {
            edits = difference(&state.session.text().text(), &saved);
            if state.session.typed(now, &edits, &[], UndoStep::New).is_err() {
                return Some(Vec::new());
            }
        }
        state.session.conflict_settled(now);
        drop(state);
        self.inner.tell();
        self.inner.look_again();
        Some(edits)
    }

    // After `LivePhase::Stopped` with `again`. The editor stays as it is meanwhile.
    pub fn join_again(&self) {
        let mut state = self.inner.lock();
        if state.is_closed() {
            return;
        }
        state.stopped = None;
        state.follow(true);
        // A session that goes on needs no other one. Kept, the word would hide why a later one ends.
        state.asked_again = state.session.over().is_some();
        state.rejoined.clear();
        // It may only have taken too long, and is still at it.
        state.joins_from_now();
        drop(state);
        self.inner.tell();
        self.inner.look_again();
    }

    // The editor keeps its text, and the app takes nothing more. Returns once the last typing went out, or after a few
    // seconds without an answer. What is left then stays in the draft file for the next time.
    pub async fn leave(&self) {
        {
            let mut state = self.inner.lock();
            state.attached = false;
            if !std::mem::replace(&mut state.leaving, true) {
                state.session.leave();
            }
        }
        self.inner.left.send_replace(true);
        self.inner.look_again();
        let mut done = self.inner.done.subscribe();
        let _ = done.wait_for(|done| *done).await;
    }
}

// Only for one large replacement. None when it stays as it is.
fn smaller(text: &live_text::Session, edits: &[Edit]) -> Option<Vec<Edit>> {
    let [edit] = edits else { return None };
    if edit.delete < LARGE || edit.insert.len() < LARGE as usize {
        return None;
    }
    let units: Vec<u16> = text.text().encode_utf16().collect();
    let replaced = units.get(edit.at as usize..edit.at.checked_add(edit.delete)? as usize)?;
    let change = Change::between(
        &String::from_utf16(replaced).ok()?,
        &String::from_utf16(&edit.insert).ok()?,
    )
    .ok()?;
    Some(
        change
            .edits()
            .into_iter()
            .map(|part| Edit {
                at: edit.at + part.at,
                ..part
            })
            .collect(),
    )
}
