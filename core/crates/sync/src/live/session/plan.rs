// What is due, and when. The rates are those the server's limits are sized for.

use live_text::{Delivery, Selection, Snapshot};
use tablepro_keys::live::LiveChain;

use super::{LiveSession, Millis, Over};

const TYPING_TOGETHER: Millis = 500;
const TYPING_ALONE: Millis = 2_000;
const CURSOR: Millis = 500;
// The server drops one it hasn't heard again for 45 seconds.
const CURSOR_AGAIN: Millis = 20_000;
const QUIET: Millis = 500;
const STORE: Millis = 500;
pub(super) const SPREAD: Millis = 2_000;
const MARK_BATCHES: u64 = 500;
const MARK_BATCHES_AT_MOST: u64 = 2_000;
pub(super) const MARKS_APART: Millis = 10_000;
const SNAPSHOT_OF_OTHERS: Millis = 2_000;
const SNAPSHOT_SPREAD: Millis = 3_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    // The draft, since typing came that is only in memory.
    Store,
    // The batch on its way, the same bytes again.
    Again,
    // These three are sealed, so `take` needs the key to seal with.
    Batch,
    Cursor,
    Snapshot,
}

impl Due {
    pub fn is_sealed(self) -> bool {
        matches!(self, Self::Batch | Self::Cursor | Self::Snapshot)
    }
}

#[derive(Default)]
pub(super) struct CursorClock {
    pub(super) now: bool,
    pub(super) at: Option<Millis>,
    // What the last one said.
    pub(super) said: Option<(u64, Vec<Selection>)>,
    // The state was stored once since this run began, so the next run's counts are above these.
    pub(super) stored: bool,
    // The one that takes the caret away is out.
    pub(super) gone: bool,
}

pub(super) struct Marks {
    // The last one's number, or where we joined.
    pub(super) at: u64,
    pub(super) seen_at: Option<Millis>,
    // What came since then.
    pub(super) bytes: usize,
    pub(super) due_at: Option<Millis>,
    pub(super) after_save: bool,
    // The newest number the server has a snapshot of.
    pub(super) snapshot_at: Option<u64>,
}

impl Marks {
    pub(super) fn at(number: u64) -> Self {
        Self {
            at: number,
            seen_at: None,
            bytes: 0,
            due_at: None,
            after_save: false,
            snapshot_at: None,
        }
    }
}

// Taken at the mark, since both the text and the chain are gone with the next batch.
pub(super) struct KeptSnapshot {
    pub(super) number: u64,
    pub(super) chain: LiveChain,
    pub(super) body: String,
    // None while the server has it.
    pub(super) goes_at: Option<Millis>,
}

impl LiveSession {
    // The most urgent thing whose time has come.
    pub fn due(&self, now: Millis) -> Option<Due> {
        self.plan()
            .into_iter()
            .flatten()
            .find(|(at, _)| *at <= now)
            .map(|(_, due)| due)
    }

    // When to ask again, if nothing comes before.
    pub fn wakes_at(&self) -> Option<Millis> {
        self.plan().into_iter().flatten().map(|(at, _)| at).min()
    }

    // The most urgent first.
    fn plan(&self) -> [Option<(Millis, Due)>; 6] {
        let store = self.unstored.map(|since| (since + STORE, Due::Store));
        let sealed = |at: Option<Millis>, due| at.map(|at| (at.max(self.going.no_key_before), due));
        if self.over == Some(Over::Split) {
            let last = (!self.cursor.gone).then_some(0);
            return [sealed(last, Due::Cursor), store, None, None, None, None];
        }
        if self.over.is_some() || !self.caught_up {
            return [store, None, None, None, None, None];
        }
        let snapshot = sealed(self.snapshot.as_ref().and_then(|kept| kept.goes_at), Due::Snapshot);
        // The log has no start before it, and nobody else is in it.
        if self.snapshot.as_ref().is_some_and(|kept| kept.number == 0) {
            return [snapshot, store, None, None, None, None];
        }
        let decided = !self.chain.is_undecided();
        [
            // The comparison goes ahead of any typing.
            sealed(self.cursor_at().filter(|_| self.cursor.now), Due::Cursor),
            self.going
                .at
                .filter(|_| self.sending.is_some())
                .map(|at| (at, Due::Again)),
            sealed(self.batch_at().filter(|_| decided), Due::Batch),
            snapshot,
            sealed(self.cursor_at(), Due::Cursor),
            store,
        ]
    }

    fn batch_at(&self) -> Option<Millis> {
        let waits_for_text = self.text.position() < self.going.from;
        if self.sending.is_some() || waits_for_text {
            return None;
        }
        let first = [self.marks.due_at, self.adoption_at(), self.typing_at()];
        first.into_iter().flatten().min()
    }

    pub(super) fn typing_at(&self) -> Option<Millis> {
        let delivery = self.text.delivery();
        if self.too_long || !matches!(delivery, Delivery::Waiting | Delivery::UpToDate) {
            return None;
        }
        if self.save.is_some() {
            return Some(0);
        }
        if delivery == Delivery::UpToDate {
            return None;
        }
        let every = if self.others { TYPING_TOGETHER } else { TYPING_ALONE };
        let at_once = self.going.at_once || self.leaving;
        Some(self.going.last.filter(|_| !at_once).map_or(0, |last| last + every))
    }

    pub(super) fn adoption_at(&self) -> Option<Millis> {
        let adopting = self.adopting.as_ref().filter(|adopting| !adopting.conflict)?;
        let has_seen_the_last = adopting.last == 0 || (adopting.last <= self.text.position() && self.text.matched());
        has_seen_the_last.then_some(adopting.at)
    }

    // Its place is in a numbered text, so none goes out while typing of ours has no number.
    fn cursor_at(&self) -> Option<Millis> {
        if self.cursor.gone || self.text.delivery() != Delivery::UpToDate || self.sending.is_some() {
            return None;
        }
        let Some(last) = self.cursor.at else {
            return Some(0);
        };
        let next = last + CURSOR;
        if self.cursor.now || self.leaving {
            return Some(next);
        }
        let same = self
            .cursor
            .said
            .as_ref()
            .is_some_and(|(at, selections)| *at == self.text.position() && selections == self.text.selections());
        let again = last + CURSOR_AGAIN;
        Some(if same {
            again
        } else {
            next.max(self.changed_at + QUIET).min(again)
        })
    }

    // Under a new key it is due at once: until then someone who was taken out can still write with the server's help.
    // The server takes the first one under a key right after another mark too.
    pub(super) fn look_for_mark(&mut self, now: Millis) {
        if self.marks.due_at.is_some() || !self.caught_up || self.over.is_some() || !self.wants_mark() {
            return;
        }
        if self.has_new_key() {
            self.marks.due_at = Some(now);
            return;
        }
        let first = self.marks.seen_at.map_or(now, |seen| (seen + MARKS_APART).max(now));
        self.marks.due_at = Some(first + (self.dice)(SPREAD));
    }

    pub(super) fn has_new_key(&self) -> bool {
        self.newest > self.chain.log_kv()
    }

    pub(super) fn wants_mark(&self) -> bool {
        let batches = self.text.position() - self.marks.at;
        let heavy = || self.marks.bytes >= self.text.text().len();
        self.has_new_key()
            || batches >= MARK_BATCHES_AT_MOST
            || (batches > 0 && self.marks.after_save)
            || (batches >= MARK_BATCHES && heavy())
    }

    // Everyone keeps one at everyone's mark. Whoever sent the mark sends theirs at once, the others wait to see one.
    pub(super) fn keep_snapshot(&mut self, now: Millis, ours: bool) {
        let number = self.text.position();
        if number != self.marks.at || self.marks.snapshot_at >= Some(number) || self.chain.is_undecided() {
            return;
        }
        if self.snapshot.as_ref().is_some_and(|kept| kept.number == number) {
            return;
        }
        let Some(text) = self.text.snapshot_text(!self.others || number == 0) else {
            return;
        };
        let body = Snapshot {
            at: number,
            chain: self.chain.chain(),
            text,
            saving: self.saving.clone(),
        }
        .write();
        let wait = if ours {
            0
        } else {
            SNAPSHOT_OF_OTHERS + (self.dice)(SNAPSHOT_SPREAD)
        };
        self.snapshot = Some(KeptSnapshot {
            number,
            chain: self.chain.clone(),
            body,
            goes_at: Some(now + wait),
        });
    }

    // The server has one of this mark.
    pub fn snapshot_there(&mut self, number: u64) {
        self.marks.snapshot_at = self.marks.snapshot_at.max(Some(number));
        self.snapshot.take_if(|kept| kept.number <= number);
    }
}
