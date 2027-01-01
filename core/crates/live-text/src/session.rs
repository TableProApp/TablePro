use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::ops::RangeInclusive;

use crate::change::{Change, Edit, Send};
use crate::error::{EditError, JoinError, ReceiveError, SendError, StateError, TextError};
use crate::heard::Heard;
use crate::limits::{
    FORMAT, MAX_BATCH_BYTES, MAX_BEHIND, MAX_CURSORS, MAX_EDITS, MAX_MERGED_BYTES, MAX_NUMBER, MAX_PLACING,
    MAX_SELECTIONS, MAX_TEXT_BYTES,
};
use crate::selection::{Selection, move_all};
use crate::shape::{First, Shape};
use crate::state::{Sent, State};
use crate::text::{Hidden, Text, check, is_high, is_low};
use crate::undo::Steps;
use crate::wire::{Batch, Presence};

// What a batch holds beside its edits: selections, a hash and the names.
const ROOM_FOR_THE_REST: usize = 4096;

// Half of what a batch may hold, since what others type inside its deletes splits them.
const EDITS_TO_SEND: usize = MAX_EDITS / 2;

const MOST_RETURNS: u32 = 2;

// A state has the end of the block of counts its cursor messages are from, and a restored session starts the next one.
// So the app stores it once each time it runs, not with every message. No key seals more messages than a block has.
const COUNTS_IN_A_BLOCK: u64 = 1 << 32;

/// The app's SHA-256. This crate has no encryption of its own.
pub type Sha256 = fn(&[u8]) -> [u8; 32];

/// One open tab: its session's UUID as a big-endian number. Everyone sorts two inserts at one place by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Writer(pub u128);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoStep {
    New,
    /// Goes on with the step before, as one run of typing.
    Joined,
    /// Not the person's own edit, such as text another app saved.
    None,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Typing,
    Mark,
    /// Carries the hash of the text about to be saved. Text too long for one batch goes first, without the hash.
    Saving([u8; 32]),
}

impl fmt::Debug for Purpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Typing => "Typing",
            Self::Mark => "Mark",
            Self::Saving(_) => "Saving(hidden)",
        })
    }
}

/// Why the server gave a batch no number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It can't take any batch now, such as while writes are paused, for a rate limit or for a 5xx. The batch stays on
    /// its way: wait, and send the same bytes again.
    ///
    /// Also when the session, the log or the person was refused. A copy on its way may still get a number, so this
    /// session sends nothing else. Let it read to where the server ended it, and give the difference between
    /// `State::text` and `text` to a new session.
    Later,
    /// It was written before a mark or too far behind. `from` is the first position the server takes one from. The next
    /// batch waits for that text and is built on it. If it names no newer position, it is `ThisBatch`.
    Behind { from: u64 },
    /// Another reason in the batch itself, after which the server never gives it a number. It counts as a batch that
    /// came back, unless it is a mark, such as one that came too soon: that is dropped, so typing doesn't wait for it.
    ThisBatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    UpToDate,
    Waiting,
    OnItsWay,
    /// Our batches came back twice in a row, so no more are sent until `resume`. The text is only on this device.
    Stopped,
    /// Someone has another text for the same place in the log (`split_by`). Nothing goes out or comes in any more, and
    /// the editor keeps its text. Say so, and join again with a new session.
    Split,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    /// The how manieth batch of this session it is. The server and the seal get it too.
    pub count: u64,
    pub after: u64,
    pub batch: Batch,
}

#[derive(Clone, Debug)]
pub struct Incoming {
    pub from: Writer,
    pub count: u64,
    pub after: u64,
    /// What the server was told beside the batch. It moves the window even if the batch does not open, since the server
    /// moves its own then and can't tell. A batch that says something else inside is empty.
    pub mark: bool,
    /// `None` for one that does not open or does not read. It takes its number and changes nothing.
    pub batch: Option<Batch>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Applied {
    /// What the editor has to change. Empty for our own batch.
    pub edits: Vec<Edit>,
    pub counted: bool,
    /// The hash of a saved text that is in this log from now on.
    pub saving: Option<[u8; 32]>,
    /// Cursor messages that waited for this text. Compare their chains and give each to `meet`, or call `forked`.
    /// `receive` takes no other batch before that.
    pub due: Vec<(Writer, Presence)>,
}

impl fmt::Debug for Applied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Applied")
            .field("edits", &self.edits)
            .field("counted", &self.counted)
            .field("saving", &self.saving.map(|hash| Hidden(hash.len())))
            .field("due", &self.due)
            .finish()
    }
}

/// What someone's cursor message says of our text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Met {
    Same,
    /// The session has split.
    Different,
    /// It is ours or an old one, or we have no text to compare for its place. If we aren't there yet, it waits and
    /// comes back in `Applied::due`.
    NotCompared,
}

#[derive(Clone, Default)]
struct Cursor {
    shown: Vec<Selection>,
    // For a text that has not arrived yet.
    waiting: Option<Presence>,
    // The newest number at which this person's history was ours.
    compared: Option<u64>,
}

#[derive(Clone)]
pub struct Session {
    me: Writer,
    sha256: Sha256,
    position: u64,
    // The last mark, or where we joined.
    floor: u64,
    // The last text we hashed for a cursor message, ours or theirs.
    hashed: Option<(u64, [u8; 32])>,
    // The text at `position`. `local` has our own edits on top: first `sent`, then `unsent`.
    numbered: Text,
    local: Text,
    // The batches since `floor`, `MAX_BEHIND` at most.
    history: VecDeque<(Writer, Shape)>,
    count: u64,
    sent: Option<Sent>,
    unsent: Change,
    // Our last typing before `unsent`, as ranges of the text `unsent` starts from, sorted by their ends.
    run: Vec<(u32, u32)>,
    returns: u32,
    // Where the server's last refusal said to go on from.
    send_from: u64,
    // The longest the numbered text was since we began to type. A change that goes in parts may reach that again.
    longest: usize,
    split_by: Option<Writer>,
    // Someone had the same text as we at the same number since we joined.
    matched: bool,
    steps: Steps,
    selections: Vec<Selection>,
    cursors: BTreeMap<Writer, Cursor>,
    // The count of our last cursor message.
    said: u64,
    heard: Heard,
    // Whose messages `receive` handed back, with their counts, until they were compared.
    owed: Vec<(Writer, u64)>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Session").field(&self.state()).finish()
    }
}

impl Session {
    /// Starts a log from a text.
    pub fn open(me: Writer, sha256: Sha256, text: &str) -> Result<Self, TextError> {
        Text::new(text, MAX_TEXT_BYTES).map(|text| Self::at(me, sha256, 0, text))
    }

    /// Joins a log at its base, or at a snapshot.
    pub fn join(me: Writer, sha256: Sha256, format: u32, position: u64, text: &str) -> Result<Self, JoinError> {
        if format != FORMAT {
            return Err(JoinError::UnknownFormat);
        }
        if position > MAX_NUMBER {
            return Err(JoinError::BadPosition);
        }
        Ok(Self::at(me, sha256, position, Text::new(text, MAX_MERGED_BYTES)?))
    }

    pub fn restore(state: State, sha256: Sha256) -> Result<Self, StateError> {
        if state.format != FORMAT {
            return Err(StateError::UnknownFormat);
        }
        let numbered = Text::new(&state.text, MAX_MERGED_BYTES)?;
        let kept = state
            .position
            .checked_sub(state.floor)
            .map(|n| n.min(MAX_BEHIND as u64));
        let mut length = state
            .history
            .first()
            .map_or(numbered.len(), |(_, shape)| shape.before());
        let follows = state.history.iter().all(|(_, shape)| {
            let fits = shape.before() == length;
            length = shape.after();
            fits
        });
        if kept != Some(state.history.len() as u64)
            || !follows
            || length != numbered.len()
            || state.position.max(state.said) > MAX_NUMBER
        {
            return Err(StateError::Inconsistent);
        }
        let mut session = Self::at(state.me, sha256, state.position, numbered);
        if let Some(sent) = &state.sent {
            session.put_back(&sent.change)?;
            check_run(&sent.run, session.numbered.len())?;
            if sent.after > state.position || sent.count > state.count || (sent.mark && !sent.change.is_empty()) {
                return Err(StateError::Inconsistent);
            }
        }
        check_run(&state.run, session.local.len())?;
        session.put_back(&state.unsent)?;
        session.floor = state.floor;
        session.history = state.history.into();
        session.count = state.count;
        session.sent = state.sent;
        session.unsent = state.unsent;
        session.run = state.run;
        session.returns = state.returns;
        session.send_from = state.send_from;
        session.longest = session.numbered.bytes().max(state.longest as usize);
        session.split_by = state.split_by;
        session.matched = state.matched;
        session.said = state.said;
        Ok(session)
    }

    pub fn state(&self) -> State {
        State {
            format: FORMAT,
            me: self.me,
            position: self.position,
            floor: self.floor,
            text: self.numbered.to_string(),
            history: self.history.iter().cloned().collect(),
            count: self.count,
            sent: self.sent.clone(),
            unsent: self.unsent.clone(),
            run: self.run.clone(),
            returns: self.returns,
            send_from: self.send_from,
            longest: self.longest as u64,
            split_by: self.split_by,
            matched: self.matched,
            said: (self.said.div_ceil(COUNTS_IN_A_BLOCK) * COUNTS_IN_A_BLOCK).min(MAX_NUMBER),
        }
    }

    pub fn position(&self) -> u64 {
        self.position
    }

    /// The text in the editor.
    pub fn text(&self) -> String {
        self.local.to_string()
    }

    /// The text for a snapshot. Only at a mark, since a newcomer cannot place a batch written before it. Take it at
    /// everyone's marks, right after `receive`: after the next batch it is gone.
    ///
    /// Nothing until our text has matched someone's, so a wrong one isn't handed on, unless we are `alone`. A cursor
    /// message can still bring the match before the next batch, so ask again after `meet`.
    pub fn snapshot_text(&self, alone: bool) -> Option<String> {
        let at_a_mark = self.position == self.floor && self.split_by.is_none() && self.owed.is_empty();
        (at_a_mark && (alone || self.matched)).then(|| self.numbered.to_string())
    }

    pub fn delivery(&self) -> Delivery {
        if self.split_by.is_some() {
            Delivery::Split
        } else if self.sent.as_ref().is_some_and(|sent| !sent.mark) {
            Delivery::OnItsWay
        } else if self.unsent.is_empty() {
            Delivery::UpToDate
        } else if self.returns >= MOST_RETURNS {
            Delivery::Stopped
        } else {
            Delivery::Waiting
        }
    }

    /// Whose message showed that the texts differ. It does not say who of the two is wrong.
    pub fn split_by(&self) -> Option<Writer> {
        self.split_by
    }

    /// Whether someone had the same text as we at the same number since we joined. It doesn't say that the text is
    /// right.
    pub fn matched(&self) -> bool {
        self.matched
    }

    /// Takes a change the person made in the editor. Returns what the editor has to correct when the change cut a
    /// surrogate pair, which is almost never. After an error the session has not taken the change: put the editor back
    /// or leave.
    pub fn edited(&mut self, edits: &[Edit], selections: &[Selection], step: UndoStep) -> Result<Vec<Edit>, EditError> {
        let (edits, corrections) = with_whole_pairs(&self.local, edits)?;
        let change = Change::from_edits(self.local.len(), &edits)?;
        let bytes = self.local.bytes_after(&change.shape, &change.inserted);
        if bytes > MAX_MERGED_BYTES && bytes > self.local.bytes() {
            return Err(TextError::TooLong.into());
        }
        if !change.is_empty() {
            match step {
                UndoStep::None => self.steps.pass(&change.shape),
                _ => self.steps.record(change.inverse(&self.local), step == UndoStep::Joined),
            }
            self.apply_own(&change);
        }
        self.select(selections);
        Ok(corrections)
    }

    /// An input method's text came in with `UndoStep::None`, key by key, and now it stays. Undoing takes `ranges` out,
    /// each a place and a length in the text as it is.
    pub fn accepted(&mut self, ranges: &[(u32, u32)], joined: bool) -> Result<(), EditError> {
        let edits: Vec<Edit> = ranges.iter().map(|(at, length)| Edit::new(*at, *length, "")).collect();
        let (edits, _) = with_whole_pairs(&self.local, &edits)?;
        let removal = Change::from_edits(self.local.len(), &edits)?;
        if !removal.is_empty() {
            self.steps.pass(&removal.shape);
            self.steps.record(removal, joined);
        }
        Ok(())
    }

    pub fn select(&mut self, selections: &[Selection]) {
        let length = self.local.len();
        self.selections = selections
            .iter()
            .filter(|selection| selection.fits(length))
            .take(MAX_SELECTIONS)
            .copied()
            .collect();
    }

    pub fn can_undo(&self) -> bool {
        self.steps.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.steps.can_redo()
    }

    /// Returns what the editor has to change, or nothing when there is no step left.
    pub fn undo(&mut self) -> Option<Vec<Edit>> {
        let step = self.steps.take_undo()?;
        self.steps.put_redo(step.inverse(&self.local));
        self.apply_own(&step);
        Some(step.edits())
    }

    pub fn redo(&mut self) -> Option<Vec<Edit>> {
        let step = self.steps.take_redo()?;
        self.steps.put_undo(step.inverse(&self.local));
        self.apply_own(&step);
        Some(step.edits())
    }

    /// The next batch, or nothing when one is on its way or there is nothing to send. Store the state before it goes
    /// out, and send the same bytes again until the server answers.
    pub fn send(&mut self, purpose: Purpose) -> Result<Option<Outgoing>, SendError> {
        if self.split_by.is_some() {
            return Err(SendError::Split);
        }
        if self.sent.is_some() || self.position < self.send_from {
            return Ok(None);
        }
        let mark = purpose == Purpose::Mark;
        if !mark {
            if self.unsent.is_empty() && purpose == Purpose::Typing {
                return Ok(None);
            }
            if self.delivery() == Delivery::Stopped {
                return Err(SendError::Stopped);
            }
            if self.local.bytes() > MAX_TEXT_BYTES.max(self.longest) {
                return Err(SendError::TooLong);
            }
        }
        let run = self.run.clone();
        let change = if mark {
            Change::identity(self.numbered.len())
        } else {
            let unsent = std::mem::take(&mut self.unsent);
            let room = MAX_BATCH_BYTES - ROOM_FOR_THE_REST;
            let (mut now, mut later) = unsent.clone().split(room, EDITS_TO_SEND, Send::All);
            if self.numbered.bytes_after(&now.shape, &now.inserted) > MAX_MERGED_BYTES {
                (now, later) = unsent.split(room, EDITS_TO_SEND, Send::Deletes);
            }
            now.shape.mark_continued(&self.run);
            self.run = run_after(&self.run, &now.shape);
            self.unsent = later;
            now
        };
        let whole = self.unsent.is_empty() && !mark;
        let batch = Batch {
            change: change.clone(),
            selections: if whole { self.selections.clone() } else { Vec::new() },
            saving: match purpose {
                Purpose::Saving(hash) if whole => Some(hash),
                _ => None,
            },
            mark,
        };
        Ok(Some(self.put_on_its_way(change, run, batch)))
    }

    /// Brings in a text that was saved outside this log. `change` goes from the numbered text to the merged one, and
    /// `saved` is the hash of the text that was saved. It reaches our editor as everyone's: when it has its number.
    /// If the server says that another device was first, `refused` drops it. If it comes back and does not count, or is
    /// refused for another reason, nothing of it is left here: work out the change again and send it again.
    ///
    /// `before` is the number of the last batch that adopted this version, 0 for none, as the server gets it. Another
    /// try has to wait until we have read that one and our text has matched someone's. Otherwise it may have brought
    /// the text in for everyone but us.
    pub fn adopt(&mut self, change: &Change, saved: [u8; 32], before: u64) -> Result<Option<Outgoing>, SendError> {
        if self.split_by.is_some() {
            return Err(SendError::Split);
        }
        if self.sent.is_some() || self.position < self.send_from || change.shape.before() != self.numbered.len() {
            return Ok(None);
        }
        if before > self.position || (before > 0 && !self.matched) {
            return Ok(None);
        }
        let batch = Batch {
            change: change.clone(),
            saving: Some(saved),
            ..Batch::default()
        };
        if batch.write().len() > MAX_BATCH_BYTES
            || change.shape.ops().len() > EDITS_TO_SEND
            || self.numbered.bytes_after(&change.shape, &change.inserted) > MAX_MERGED_BYTES
        {
            return Err(SendError::TooLong);
        }
        let nothing_of_ours = Change::identity(self.numbered.len());
        Ok(Some(self.put_on_its_way(nothing_of_ours, self.run.clone(), batch)))
    }

    /// Tries again after `Delivery::Stopped`, when the person asks for it.
    pub fn resume(&mut self) {
        self.returns = 0;
    }

    /// The server gave our batch `count` no number. One for an earlier batch says nothing.
    pub fn refused(&mut self, count: u64, why: Refusal) {
        if why == Refusal::Later {
            return;
        }
        if let Some(sent) = self.sent.take_if(|sent| sent.count == count) {
            let newer = match why {
                Refusal::Behind { from } if from > sent.after => Some(from),
                _ => None,
            };
            self.send_from = newer.unwrap_or(self.send_from);
            self.returns += u32::from(newer.is_none() && !sent.change.is_empty());
            self.give_back(sent);
        }
    }

    /// Whether a batch would change our text in `range` or right at its ends. An editor with a word open in an input
    /// method asks before it takes the batch.
    pub fn touches(&self, incoming: &Incoming, range: RangeInclusive<u32>) -> bool {
        let Some(batch) = incoming.batch.clone().and_then(|batch| self.place(incoming, batch)) else {
            return false;
        };
        // Our own typing is in the editor already. A text we adopt is not.
        let ours = self.sent.as_ref().filter(|_| self.is_ours(incoming));
        if ours.is_some_and(|sent| sent.change == batch.change) {
            return false;
        }
        let first = sorted(incoming.from, self.me);
        let mut shape = batch.change.shape;
        if let Some(sent) = &self.sent {
            shape = Shape::rebase(&shape, &sent.change.shape, first).0;
        }
        let mut unsent = self.unsent.shape.clone();
        unsent.mark_continued(&self.run);
        shape = Shape::rebase(&shape, &unsent, first).0;
        let mut at = 0;
        shape.ops().iter().any(|op| {
            let start = at + op.keep;
            at = start + op.delete;
            start <= *range.end() && at >= *range.start()
        })
    }

    /// Takes batch `number`, our own ones too. They have to come in order, without a gap. Then look at `Applied::due`.
    pub fn receive(&mut self, number: u64, incoming: Incoming) -> Result<Applied, ReceiveError> {
        let expected = self.position + 1;
        if self.split_by.is_some() {
            return Err(ReceiveError::Split);
        }
        if !self.owed.is_empty() {
            return Err(ReceiveError::NotCompared);
        }
        if number != expected {
            return Err(ReceiveError::OutOfOrder { expected });
        }
        // A state older than our last send does not know how far we had counted, and the server takes a count once.
        if incoming.from == self.me {
            self.count = self.count.max(incoming.count.min(MAX_NUMBER));
        }
        let ours = self.is_ours(&incoming);
        let mut incoming = incoming;
        let placed = incoming.batch.take().and_then(|batch| self.place(&incoming, batch));
        let from = incoming.from;
        if ours && let Some(sent) = self.sent.take() {
            match &placed {
                Some(batch) if batch.change == sent.change && batch.mark == sent.mark => {
                    self.returns = 0;
                    self.number(from, &sent.change, sent.mark);
                    return Ok(Applied {
                        edits: Vec::new(),
                        counted: true,
                        saving: batch.saving,
                        due: self.take_due(),
                    });
                }
                _ => {
                    self.returns += u32::from(!sent.change.is_empty());
                    self.give_back(sent);
                }
            }
        }
        let Some(batch) = placed else {
            self.number(from, &Change::identity(self.numbered.len()), incoming.mark);
            return Ok(Applied {
                edits: Vec::new(),
                counted: false,
                saving: None,
                due: self.take_due(),
            });
        };
        let edits = self.pass_ours(from, batch.change.clone());
        self.number(from, &batch.change, batch.mark);
        if !batch.selections.is_empty() {
            self.show_cursor(from, batch.selections);
        }
        Ok(Applied {
            edits,
            counted: true,
            saving: batch.saving,
            due: self.take_due(),
        })
    }

    /// Our cursor message, at a numbered text. Nothing while typing of ours is not numbered: the batch brings the
    /// selections then. It is also how the devices notice that their texts differ, so send one right after joining,
    /// ahead of any typing, when the text has been quiet for a moment, and every 20 seconds. After a split it is there
    /// without selections: send it once, or the other one never finds out and stands in the way of whoever joins again.
    ///
    /// Store the state between the first one after `open`, `join` or `restore` and sending it. Otherwise the next run
    /// counts from the same number again, and the others take its messages for old ones.
    pub fn presence(&mut self, chain: [u8; 32]) -> Option<Presence> {
        let numbered = self.unsent.is_empty() && self.sent.as_ref().is_none_or(|sent| sent.change.is_empty());
        let split = self.split_by.is_some();
        if !(numbered || split) || self.said == MAX_NUMBER {
            return None;
        }
        self.said += 1;
        Some(Presence {
            count: self.said,
            at: self.position,
            chain,
            text: self.text_hash(),
            selections: if split { Vec::new() } else { self.selections.clone() },
            gone: false,
        })
    }

    /// The chain in their message is not ours: the server told one of us another history, or they lie. The session
    /// splits as it does for another text, since two histories can end in the same one.
    pub fn forked(&mut self, from: Writer) {
        if from != self.me {
            self.split_by.get_or_insert(from);
        }
    }

    /// Takes someone's cursor message that opened, once its chain was compared. One for a text that isn't here yet
    /// waits and comes back in `Applied::due`, since its chain can't be compared before that either.
    pub fn meet(&mut self, from: Writer, presence: Presence) -> Result<Met, ReceiveError> {
        if self.split_by.is_some() {
            return Err(ReceiveError::Split);
        }
        self.owed.retain(|owed| *owed != (from, presence.count));
        if from == self.me || !self.heard.is_above(from, presence.count) {
            return Ok(Met::NotCompared);
        }
        if presence.at > self.position && !presence.gone {
            if let Some(cursor) = self.cursor(from)
                && cursor.waiting.as_ref().is_none_or(|held| held.count < presence.count)
            {
                cursor.waiting = Some(presence);
            }
            return Ok(Met::NotCompared);
        }
        self.heard.is_new(from, presence.count);
        Ok(self.take_presence(from, presence))
    }

    fn take_presence(&mut self, from: Writer, presence: Presence) -> Met {
        if presence.gone {
            self.drop_cursor(from);
            return Met::NotCompared;
        }
        let ours = if presence.at == self.position {
            Some(self.text_hash())
        } else {
            self.hashed.filter(|(at, _)| *at == presence.at).map(|(_, hash)| hash)
        };
        if ours.is_some_and(|ours| ours != presence.text) {
            self.split_by = Some(from);
            return Met::Different;
        }
        // From before the last mark nobody can say whether the history was the same, only that the text was.
        let same_history = self.start_of(presence.at).is_some();
        if same_history && let Some(cursor) = self.cursor(from) {
            cursor.compared = Some(presence.at);
        }
        let same = ours.is_some() && same_history;
        self.matched |= same;
        self.set_cursor(from, presence.at, presence.selections);
        if same { Met::Same } else { Met::NotCompared }
    }

    fn set_cursor(&mut self, from: Writer, at: u64, mut selections: Vec<Selection>) {
        selections.truncate(MAX_SELECTIONS);
        let Some(start) = self.start_of(at) else {
            return;
        };
        let length = self.length_at(start);
        if selections.iter().any(|selection| !selection.fits(length)) {
            return;
        }
        for (_, shape) in self.history.range(start..) {
            move_all(&mut selections, shape);
        }
        self.show_cursor(from, selections);
    }

    pub fn drop_cursor(&mut self, from: Writer) {
        if let Some(waiting) = self.cursors.remove(&from).and_then(|cursor| cursor.waiting) {
            self.heard.is_new(from, waiting.count);
        }
        self.owed.retain(|(writer, _)| *writer != from);
    }

    /// The newest number at which this person's history was the same as ours. The server can hold back each cursor
    /// message until a later mark has passed, and then nothing is ever compared. So if this is missing or behind
    /// `position` for minutes while messages under their name keep coming, also ones that don't count, say that they
    /// haven't been compared for a while.
    pub fn compared_at(&self, from: Writer) -> Option<u64> {
        self.cursors.get(&from)?.compared
    }

    pub fn cursors(&self) -> impl Iterator<Item = (Writer, &[Selection])> {
        self.cursors
            .iter()
            .filter(|(_, cursor)| !cursor.shown.is_empty())
            .map(|(writer, cursor)| (*writer, cursor.shown.as_slice()))
    }

    pub fn selections(&self) -> &[Selection] {
        &self.selections
    }

    fn at(me: Writer, sha256: Sha256, position: u64, text: Text) -> Self {
        Self {
            me,
            sha256,
            position,
            floor: position,
            hashed: None,
            longest: text.bytes(),
            local: text.clone(),
            unsent: Change::identity(text.len()),
            numbered: text,
            history: VecDeque::new(),
            count: 0,
            sent: None,
            run: Vec::new(),
            returns: 0,
            send_from: 0,
            split_by: None,
            matched: false,
            steps: Steps::default(),
            selections: Vec::new(),
            cursors: BTreeMap::new(),
            said: 0,
            heard: Heard::default(),
            owed: Vec::new(),
        }
    }

    fn put_back(&mut self, change: &Change) -> Result<(), StateError> {
        let inserted: u32 = change.shape.ops().iter().map(|op| op.insert).sum();
        if change.shape.before() != self.local.len()
            || inserted as usize != change.inserted.len()
            || !self.local.keeps_pairs(&change.shape)
        {
            return Err(StateError::Inconsistent);
        }
        check(&change.inserted)?;
        self.local.apply(&change.shape, &change.inserted);
        Ok(())
    }

    fn length_at(&self, start: usize) -> u32 {
        self.history
            .get(start)
            .map_or(self.numbered.len(), |(_, shape)| shape.before())
    }

    // Where in the history the batches after `at` start. Nothing for a text before it.
    fn start_of(&self, at: u64) -> Option<usize> {
        let behind = usize::try_from(self.position.checked_sub(at)?).ok()?;
        self.history.len().checked_sub(behind)
    }

    fn is_ours(&self, incoming: &Incoming) -> bool {
        incoming.from == self.me && self.sent.as_ref().is_some_and(|sent| sent.count == incoming.count)
    }

    fn text_hash(&mut self) -> [u8; 32] {
        match self.hashed {
            Some((at, hash)) if at == self.position => hash,
            _ => {
                let hash = (self.sha256)(self.numbered.to_string().as_bytes());
                self.hashed = Some((self.position, hash));
                hash
            }
        }
    }

    fn put_on_its_way(&mut self, change: Change, run: Vec<(u32, u32)>, batch: Batch) -> Outgoing {
        self.count += 1;
        self.sent = Some(Sent {
            count: self.count,
            after: self.position,
            change,
            mark: batch.mark,
            run,
        });
        Outgoing {
            count: self.count,
            after: self.position,
            batch,
        }
    }

    // Every device gives the same answer here, from the log alone. `None` counts as empty. A batch written on a text
    // before the history, so before the last mark or more than `MAX_BEHIND` back, is one of those.
    fn place(&self, incoming: &Incoming, mut batch: Batch) -> Option<Batch> {
        let start = self.start_of(incoming.after)?;
        if batch.mark != incoming.mark {
            return None;
        }
        if batch.mark {
            batch.change = Change::identity(self.numbered.len());
            return Some(batch);
        }
        // Checked first, since a session waits for its batch before it writes the next. So nobody can write many on one
        // old text and make everyone walk the whole history for each.
        let passed = self.history.len() - start;
        let mut edits = batch.change.shape.ops().len();
        for (writer, shape) in self.history.range(start..) {
            if *writer == incoming.from {
                return None;
            }
            edits += shape.ops().len();
        }
        if passed * edits > MAX_PLACING {
            return None;
        }
        let mut shape = batch.change.shape.fitted_to(self.length_at(start))?;
        if batch.selections.iter().any(|selection| !selection.fits(shape.after())) {
            batch.selections.clear();
        }
        for (writer, earlier) in self.history.range(start..) {
            let (earlier, moved) = Shape::rebase(earlier, &shape, sorted(*writer, incoming.from));
            move_all(&mut batch.selections, &earlier);
            shape = moved;
        }
        let fits = shape.ops().len() <= MAX_EDITS
            && self.numbered.keeps_pairs(&shape)
            && self.numbered.bytes_after(&shape, &batch.change.inserted) <= MAX_MERGED_BYTES;
        batch.change.shape = shape;
        fits.then_some(batch)
    }

    fn number(&mut self, from: Writer, change: &Change, mark: bool) {
        self.numbered.apply(&change.shape, &change.inserted);
        self.position += 1;
        self.longest = if self.sent.is_none() && self.unsent.is_empty() {
            self.numbered.bytes()
        } else {
            self.longest.max(self.numbered.bytes())
        };
        self.history.push_back((from, change.shape.clone()));
        if mark {
            self.floor = self.position;
            self.history.clear();
        }
        if self.history.len() > MAX_BEHIND {
            self.history.pop_front();
        }
    }

    // Takes a change of the numbered text past our own edits and into the editor's text.
    fn pass_ours(&mut self, from: Writer, mut change: Change) -> Vec<Edit> {
        let first = sorted(from, self.me);
        if let Some(sent) = &mut self.sent {
            sent.run = run_moved(&sent.run, &change.shape);
            change.pass(&mut sent.change, first);
        }
        self.unsent.shape.mark_continued(&self.run);
        self.run = run_moved(&self.run, &change.shape);
        change.pass(&mut self.unsent, first);
        self.local.apply(&change.shape, &change.inserted);
        self.steps.pass(&change.shape);
        move_all(&mut self.selections, &change.shape);
        self.move_cursors(&change.shape);
        change.edits()
    }

    fn apply_own(&mut self, change: &Change) {
        self.local.apply(&change.shape, &change.inserted);
        self.unsent = self.unsent.then(change);
        if self.unsent.is_empty() && self.sent.is_none() {
            self.returns = 0;
            self.longest = self.numbered.bytes();
        }
        move_all(&mut self.selections, &change.shape);
        self.move_cursors(&change.shape);
    }

    fn give_back(&mut self, sent: Sent) {
        self.unsent = sent.change.then(&self.unsent);
        self.run = sent.run;
        if self.unsent.is_empty() {
            self.returns = 0;
        }
    }

    fn cursor(&mut self, from: Writer) -> Option<&mut Cursor> {
        let full = self.cursors.len() >= MAX_CURSORS && !self.cursors.contains_key(&from);
        (from != self.me && !full).then(|| self.cursors.entry(from).or_default())
    }

    // `selections` are in the numbered text.
    fn show_cursor(&mut self, from: Writer, mut selections: Vec<Selection>) {
        if let Some(sent) = &self.sent {
            move_all(&mut selections, &sent.change.shape);
        }
        move_all(&mut selections, &self.unsent.shape);
        for selection in &mut selections {
            for end in [&mut selection.anchor, &mut selection.head] {
                *end -= u32::from(self.local.splits_a_pair(*end));
            }
        }
        if let Some(cursor) = self.cursor(from) {
            cursor.shown = selections;
        }
    }

    fn take_due(&mut self) -> Vec<(Writer, Presence)> {
        let position = self.position;
        let due: Vec<_> = self
            .cursors
            .iter_mut()
            .filter_map(|(writer, cursor)| {
                let presence = cursor.waiting.take_if(|presence| presence.at <= position)?;
                Some((*writer, presence))
            })
            .collect();
        self.owed = due.iter().map(|(writer, presence)| (*writer, presence.count)).collect();
        due
    }

    fn move_cursors(&mut self, shape: &Shape) {
        for cursor in self.cursors.values_mut() {
            move_all(&mut cursor.shown, shape);
        }
    }
}

fn sorted(earlier: Writer, later: Writer) -> First {
    if earlier < later { First::Left } else { First::Right }
}

fn run_moved(run: &[(u32, u32)], shape: &Shape) -> Vec<(u32, u32)> {
    let mut moved: Vec<Selection> = run
        .iter()
        .map(|(start, end)| Selection {
            anchor: *start,
            head: *end,
        })
        .collect();
    move_all(&mut moved, shape);
    moved
        .iter()
        .filter(|range| range.anchor < range.head)
        .map(|range| (range.anchor, range.head))
        .collect()
}

fn run_after(run: &[(u32, u32)], shape: &Shape) -> Vec<(u32, u32)> {
    let moved = run_moved(run, shape);
    let typed: Vec<_> = shape
        .inserted()
        .map(|(start, end)| {
            let whole = moved.binary_search_by_key(&start, |(_, end)| *end);
            (whole.map_or(start, |index| moved[index].0), end)
        })
        .collect();
    if typed.is_empty() { moved } else { typed }
}

fn check_run(run: &[(u32, u32)], length: u32) -> Result<(), StateError> {
    let mut last = 0;
    for (start, end) in run {
        if start >= end || *end < last || *end > length {
            return Err(StateError::Inconsistent);
        }
        last = *end;
    }
    Ok(())
}

// Widens edits that cut a surrogate pair. The second list takes the editor from the text it made to ours.
fn with_whole_pairs(text: &Text, edits: &[Edit]) -> Result<(Vec<Edit>, Vec<Edit>), EditError> {
    let mut joined: Vec<Edit> = Vec::with_capacity(edits.len());
    let mut at = 0;
    for edit in edits {
        let end = edit.at.checked_add(edit.delete).ok_or(EditError::BadPosition)?;
        if edit.at < at || end > text.len() {
            return Err(EditError::BadPosition);
        }
        match joined.last_mut() {
            Some(last) if at == edit.at && text.splits_a_pair(at) => {
                last.delete += edit.delete;
                last.insert.extend_from_slice(&edit.insert);
            }
            _ => joined.push(edit.clone()),
        }
        at = end;
    }
    let mut corrections = Vec::new();
    let mut moved = 0i64;
    for edit in &mut joined {
        let (left, right) = (text.splits_a_pair(edit.at), text.splits_a_pair(edit.at + edit.delete));
        if left || right {
            let pure = edit.delete == 0;
            edit.at -= u32::from(left);
            edit.delete += u32::from(left) + u32::from(right);
            let old = text.slice(edit.at, edit.delete);
            let mut theirs = Vec::with_capacity(edit.insert.len() + 2);
            theirs.extend(old.first().filter(|_| left));
            theirs.extend_from_slice(&edit.insert);
            theirs.extend(old.last().filter(|_| right));
            edit.insert = if check(&theirs).is_ok() {
                theirs.clone()
            } else if pure {
                [old, &edit.insert].concat()
            } else {
                without_halves(&theirs, left, right)
            };
            if edit.insert != theirs {
                corrections.push(Edit {
                    at: u32::try_from(i64::from(edit.at) + moved).map_err(|_| EditError::BadPosition)?,
                    delete: theirs.len() as u32,
                    insert: edit.insert.clone(),
                });
            }
            moved += theirs.len() as i64 - i64::from(edit.delete);
        } else {
            moved += edit.insert.len() as i64 - i64::from(edit.delete);
        }
    }
    Ok((joined, corrections))
}

fn without_halves(units: &[u16], left: bool, right: bool) -> Vec<u16> {
    let mut units = units.to_vec();
    if right && !units.iter().rev().nth(1).is_some_and(|unit| is_high(*unit)) {
        units.pop();
    }
    if left && !units.get(1).is_some_and(|unit| is_low(*unit)) {
        units.remove(0);
    }
    units
}
