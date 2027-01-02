// The query as it is saved on the server, beside the text of the log (0164). A copy saved outside the log goes into it
// once. With no copy to merge from, or where both changed the same lines, the person picks.

use live_text::{Change, merge_texts};
use tablepro_keys::live::Adoption;

use super::out::{ADOPT_AGAIN, Out, Refused};
use super::plan::SPREAD;
use super::{LiveError, LiveSession, Millis, Numbered, SentBatch, sha256};
use crate::api::key_flows::HeldVaultKey;

// A save in this log and the batch that names it come over two ways. The batch goes first, but may be late.
const WAITS: Millis = 2_000;
const MOST_ADOPTIONS: u32 = 3;
const MOST_COPIES: usize = 10;
const MOST_HERE: usize = 10;

#[derive(Clone)]
struct SavedCopy {
    change_tag: String,
    text: String,
    hash: [u8; 32],
    in_log: bool,
    // Its text was saved in this log before the newest one the log has, so someone went back to it.
    older: bool,
}

// The newest copy the log has and the ones after it, oldest first. None is dropped for a newer one: it may have a
// change the newer one was made over.
#[derive(Default)]
pub(super) struct Copies {
    all: Vec<SavedCopy>,
    // What was saved here. A hash on its way to the log can be replaced by the next one and never get there.
    here: Vec<[u8; 32]>,
    conflict: bool,
    // About the oldest one that isn't in the log. `last` is the number of the last batch that adopted it, 0 for none.
    last: u64,
    tries: u32,
    at: Millis,
}

impl Copies {
    fn adopting(&self) -> Option<(Option<&SavedCopy>, &SavedCopy)> {
        let at = self.all.iter().position(|copy| !copy.in_log)?;
        Some((at.checked_sub(1).map(|before| &self.all[before]), &self.all[at]))
    }

    fn asked(&self) -> Option<usize> {
        self.all.iter().rposition(|copy| !copy.in_log).filter(|_| self.conflict)
    }

    // It came after the ones before it and was made over them.
    fn settled(&mut self, asked: usize) {
        self.conflict = false;
        for copy in &mut self.all[..=asked] {
            copy.in_log = true;
        }
    }

    pub(super) fn saved_here(&mut self, hash: [u8; 32]) {
        self.here.push(hash);
        let over = self.here.len().saturating_sub(MOST_HERE);
        self.here.drain(..over);
    }

    // One save brings one copy. The same text again is someone's who went back to it.
    fn is_from_here(&mut self, hash: [u8; 32]) -> bool {
        let Some(at) = self.here.iter().position(|saved| *saved == hash) else {
            return false;
        };
        self.here.drain(..=at);
        true
    }
}

impl LiveSession {
    // The query as it is saved now, under this change tag. Every one the device gets, the first right after opening.
    pub fn saved_copy(&mut self, now: Millis, change_tag: String, text: &str) {
        if self.copies.all.last().is_some_and(|last| last.change_tag == change_tag) {
            return;
        }
        let hash = sha256(text.as_bytes());
        if self.copies.adopting().is_none() {
            self.copies.at = self.brings_in_at(now);
        }
        let in_log = self.copies.is_from_here(hash);
        self.copies.all.push(SavedCopy {
            change_tag,
            text: text.to_owned(),
            hash,
            in_log,
            older: false,
        });
        self.look_at_copies(now);
    }

    // The saved text the person has to look at. What they pick goes in with `typed`, and `conflict_settled` says that
    // the log has the saved one now.
    pub fn conflict(&self) -> Option<&str> {
        self.copies.asked().map(|at| self.copies.all[at].text.as_str())
    }

    pub fn conflict_settled(&mut self, now: Millis) {
        if let Some(at) = self.copies.asked() {
            self.save = Some(self.copies.all[at].hash);
            self.going.save_goes_now();
            self.unstored.get_or_insert(now);
            self.copies.settled(at);
            self.look_at_copies(now);
        }
    }

    // Takes over what `old` knew of the saved copies. `with_saves` if all it had as typing came over too: then a saved
    // text that was still to be named in the log is named here.
    pub(in crate::live) fn goes_on_with_copies(&mut self, now: Millis, old: &Self, with_saves: bool) {
        self.copies.all.clone_from(&old.copies.all);
        for copy in &mut self.copies.all {
            (copy.in_log, copy.older) = (false, false);
        }
        self.copies.at = self.brings_in_at(now);
        if with_saves {
            self.save = self.save.or(old.save).or(old.going.saves);
            self.copies.here.clone_from(&old.copies.here);
        }
        self.look_at_copies(now);
    }

    // Before the log is read to its end, what it still brings may have them.
    pub(super) fn look_at_copies(&mut self, now: Millis) {
        if !self.caught_up || self.over.is_some() {
            return;
        }
        let asked = self.copies.asked();
        for at in 0..self.copies.all.len() {
            if !self.copies.all[at].in_log {
                let found = self.finds(&self.copies.all[at].hash);
                let copy = &mut self.copies.all[at];
                (copy.in_log, copy.older) = (found == Found::Yes, found == Found::Older);
            }
        }
        if let Some(asked) = asked.filter(|at| self.copies.all[*at].in_log) {
            self.copies.settled(asked);
        }
        // The log of a session before this one may have had other saved texts. What one here was made over is in it.
        let known = self.copies.all.iter().position(|copy| copy.in_log);
        if let Some(known) = known.filter(|_| !self.copies.conflict) {
            self.copies.settled(known);
        }
        let first = self.copies.all.iter().position(|copy| !copy.in_log);
        let done = first.unwrap_or(self.copies.all.len()).saturating_sub(1);
        if done > 0 {
            self.copies.all.drain(..done);
            (self.copies.last, self.copies.tries) = (0, 0);
            self.copies.at = self.brings_in_at(now);
        }
        if self.copies.all.len() > MOST_COPIES {
            self.copies.all.remove(2);
        }
        if let Some((None, copy)) = self.copies.adopting()
            && !self.copies.conflict
        {
            let (hash, text) = (copy.hash, self.text.text());
            if copy.text != text && copy.text != self.text.state().text {
                self.copies.conflict = true;
            } else if self.save.is_none() {
                self.save = Some(hash);
                self.going.save_goes_now();
                self.look_at_copies(now);
            }
        }
    }

    fn finds(&self, hash: &[u8; 32]) -> Found {
        if self.save.as_ref() == Some(hash) || self.going.saves.as_ref() == Some(hash) {
            return Found::Yes;
        }
        let place = |hash: &[u8; 32]| self.saving.iter().position(|saved| saved == hash);
        let Some(at) = place(hash) else {
            return Found::No;
        };
        let newest = self.copies.all.first().filter(|copy| copy.in_log);
        match newest.and_then(|copy| place(&copy.hash)) {
            Some(newest) if at < newest => Found::Older,
            _ => Found::Yes,
        }
    }

    fn brings_in_at(&self, now: Millis) -> Millis {
        now + WAITS + (self.dice)(SPREAD)
    }

    // A saved text that waits for its own batch is what the next copy was made from, so that one goes first.
    pub(super) fn adoption_at(&self) -> Option<Millis> {
        let (Some(_), _) = self.copies.adopting()? else {
            return None;
        };
        let last = self.copies.last;
        let has_seen_the_last = last == 0 || (last <= self.text.position() && self.text.matched());
        (has_seen_the_last && !self.copies.conflict && self.save.is_none()).then_some(self.copies.at)
    }

    pub(super) fn adopt(&mut self, now: Millis, key: &HeldVaultKey) -> Result<Option<Out>, LiveError> {
        let Some((Some(base), copy)) = self.copies.adopting() else {
            return Ok(None);
        };
        let numbered = self.text.state().text;
        let merged = if copy.older {
            None
        } else {
            merge_texts(&base.text, &numbered, &copy.text).ok().flatten()
        };
        let Some(merged) = merged else {
            self.copies.conflict = true;
            return Ok(None);
        };
        let change = Change::between(&numbered, &merged).map_err(LiveError::Text)?;
        let (hash, last) = (copy.hash, self.copies.last);
        let adopts = Some((copy.change_tag.clone(), last));
        self.put_on_its_way(now, key, adopts, |text| text.adopt(&change, hash, last))
    }

    pub(super) fn not_adopted(&mut self, now: Millis, sent: &SentBatch, why: Refused) {
        let (Some((tag, _)), Some((_, copy))) = (&sent.adopts, self.copies.adopting()) else {
            return;
        };
        if *tag != copy.change_tag {
            return;
        }
        self.copies.at = now + ADOPT_AGAIN;
        match why {
            Refused::Adopted { number } => self.copies.last = number,
            Refused::Batch | Refused::MarkTooSoon => self.copies.tries += 1,
            _ => {}
        }
        self.copies.conflict |= self.copies.tries == MOST_ADOPTIONS;
    }

    pub(super) fn too_long_to_adopt(&mut self) {
        self.copies.conflict = true;
    }

    // The next try names the number of the last one, and everyone sees that.
    pub(super) fn saw_adoption(&mut self, now: Millis, came: &Numbered) {
        let Some((_, copy)) = self.copies.adopting() else {
            return;
        };
        if came.head.adopts == Some(Adoption::new(&copy.change_tag, self.copies.last)) {
            self.copies.last = came.number;
            self.copies.at = now + ADOPT_AGAIN + (self.dice)(SPREAD);
        }
    }
}

#[derive(PartialEq, Eq)]
enum Found {
    Yes,
    No,
    Older,
}
