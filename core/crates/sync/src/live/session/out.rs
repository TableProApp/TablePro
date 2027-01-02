// What goes out, and what the server answers.

use live_text::{Outgoing, Presence, Purpose, Refusal, SendError, Session};
use tablepro_keys::encoding::Version;
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::{BatchHead, SnapshotHead, seal_presence};

use super::plan::MARKS_APART;
use super::{Due, LiveError, LiveSession, Millis, Over, SentBatch};
use crate::api::key_flows::HeldVaultKey;

const FIRST_RETRY: Millis = 1_000;
const LAST_RETRY: Millis = 60_000;
pub(super) const ADOPT_AGAIN: Millis = 10_000;

#[derive(Debug)]
pub enum Out {
    // Store `draft()` first, in one write with everything else. If that fails, it doesn't go out.
    Batch(BatchHead, SentBatch),
    // With `store`, the draft first here too: the next run's counts have to be above this one's.
    Cursor { sealed: Sealed, store: bool },
    Snapshot(SnapshotHead, Sealed),
}

// Why the server took something for no number. The runner maps its codes to these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    // It can take nothing now, or didn't answer. The same bytes go again, after this long if it said so.
    Later(Option<Millis>),
    // From here on it is about the batch, and final.
    Behind { from: u64 },
    // The vault's key is another one now.
    OtherKey(Version),
    // Another device brought the saved query in, with this number.
    Adopted { number: u64 },
    MarkTooSoon,
    Batch,
    // And these end the session.
    Over(Over),
}

#[derive(Default)]
pub(super) struct Going {
    // When the batch on its way goes out again. None while the server has it.
    pub(super) at: Option<Millis>,
    tries: u32,
    // When the last new one was made.
    pub(super) last: Option<Millis>,
    pub(super) at_once: bool,
    // The place in the log the server takes the next one from.
    pub(super) from: u64,
    pub(super) no_key_before: Millis,
    // The version the server asked for, if it is past the one the last batch was under.
    pub(super) wants: Option<Version>,
    // The hash of a saved text in the one on its way.
    pub(super) saves: Option<[u8; 32]>,
    // How often in a row one with a saved text came back, and when that text goes again if no typing takes it along.
    pub(super) saves_back: u32,
    pub(super) save_at: Millis,
}

impl Going {
    pub(super) fn again(&mut self) {
        self.at = Some(0);
        self.tries = 0;
    }

    pub(super) fn save_goes_now(&mut self) {
        self.saves_back = 0;
        self.save_at = 0;
    }
}

impl LiveSession {
    // Makes what is due and sealed. None if there is nothing after all, or `key` is too old for this log.
    pub fn take(&mut self, now: Millis, key: &HeldVaultKey) -> Result<Option<Out>, LiveError> {
        if key.version() < self.chain.log_kv() || Some(key.version()) < self.going.wants {
            self.no_key(now, None);
            return Ok(None);
        }
        match self.due(now) {
            Some(Due::Batch) => self.take_batch(now, key),
            Some(Due::Cursor) => self.take_cursor(now, key),
            Some(Due::Snapshot) => self.take_snapshot(key),
            Some(Due::Store | Due::Again) | None => Ok(None),
        }
    }

    // The batch on its way, for `Due::Again`.
    pub fn take_again(&mut self) -> Option<(BatchHead, SentBatch)> {
        let sent = self.sending.clone()?;
        self.going.at = None;
        Some((self.head(&sent), sent))
    }

    // The version to pull before anything can go out.
    pub fn wants_key(&self) -> Option<Version> {
        self.going.wants.filter(|wants| *wants > self.newest)
    }

    // The vault's key can't be sealed with now, such as while a rotation is due.
    pub fn no_key(&mut self, now: Millis, wait: Option<Millis>) {
        self.going.no_key_before = now + wait.unwrap_or(FIRST_RETRY);
    }

    fn take_batch(&mut self, now: Millis, key: &HeldVaultKey) -> Result<Option<Out>, LiveError> {
        if self.marks.due_at.is_some_and(|at| at <= now) {
            // Someone else's may have come in between.
            if self.wants_mark() {
                return self.put_on_its_way(now, key, None, |text| text.send(Purpose::Mark));
            }
            self.marks.due_at = None;
        }
        if self.adoption_at().is_some_and(|at| at <= now) {
            return self.adopt(now, key);
        }
        if self.typing_at().is_none_or(|at| at > now) {
            return Ok(None);
        }
        let purpose = self.save.map_or(Purpose::Typing, Purpose::Saving);
        self.put_on_its_way(now, key, None, |text| text.send(purpose))
    }

    // On a copy, so a seal that fails leaves the session where it was.
    pub(super) fn put_on_its_way(
        &mut self,
        now: Millis,
        key: &HeldVaultKey,
        adopts: Option<(String, u64)>,
        make: impl FnOnce(&mut Session) -> Result<Option<Outgoing>, SendError>,
    ) -> Result<Option<Out>, LiveError> {
        let mut text = self.text.clone();
        let made = match make(&mut text) {
            Ok(Some(made)) => made,
            Ok(None) => {
                self.going.no_key_before = now + FIRST_RETRY;
                return Ok(None);
            }
            Err(SendError::TooLong) if adopts.is_some() => {
                self.too_long_to_adopt();
                return Ok(None);
            }
            Err(error) => {
                self.too_long = error == SendError::TooLong;
                return Ok(None);
            }
        };
        let mut sent = SentBatch {
            count: made.count,
            after: made.after,
            mark: made.batch.mark,
            adopts,
            sealed: Sealed {
                kv: key.version(),
                nonce: [0; 12],
                ct: Vec::new(),
            },
        };
        let head = self.head(&sent);
        sent.sealed = self
            .chain
            .seal_batch(key.version_key()?, &head, made.batch.write().as_bytes())?;
        self.text = text;
        self.counted = made.count;
        self.going = Going {
            last: Some(now),
            from: self.going.from,
            wants: self.going.wants,
            saves_back: self.going.saves_back,
            save_at: self.going.save_at,
            saves: if sent.adopts.is_none() { made.batch.saving } else { None },
            ..Going::default()
        };
        if self.going.saves.is_some() {
            self.save = None;
        }
        self.sending = Some(sent.clone());
        self.unstored.get_or_insert(now);
        Ok(Some(Out::Batch(head, sent)))
    }

    fn take_cursor(&mut self, now: Millis, key: &HeldVaultKey) -> Result<Option<Out>, LiveError> {
        self.cursor.at = Some(now);
        self.cursor.now = false;
        let Some(presence) = self.text.presence(self.chain.chain()) else {
            return Ok(None);
        };
        // After a split one goes out, and no more: the other one has to find out too.
        let last = self.leaving || self.over.is_some();
        let presence = if self.leaving {
            Presence {
                gone: true,
                selections: Vec::new(),
                ..presence
            }
        } else {
            presence
        };
        self.cursor.gone = last;
        self.cursor.said = Some((presence.at, presence.selections.clone()));
        let store = !std::mem::replace(&mut self.cursor.stored, true);
        let sealed = seal_presence(
            key.version_key()?,
            self.chain.log(),
            self.me,
            presence.write().as_bytes(),
        )?;
        Ok(Some(Out::Cursor { sealed, store }))
    }

    fn take_snapshot(&mut self, key: &HeldVaultKey) -> Result<Option<Out>, LiveError> {
        let Some(kept) = &mut self.snapshot else {
            return Ok(None);
        };
        kept.goes_at = None;
        kept.kv = Some(key.version());
        let sealed = kept
            .chain
            .seal_snapshot(key.version_key()?, self.me, kept.body.as_bytes());
        // One that can't be sealed is dropped. The next mark brings another, but nothing takes the place of the first.
        if sealed.is_err() {
            kept.goes_at = Some(0);
            self.snapshot.take_if(|kept| kept.number > 0);
        }
        let (head, sealed) = sealed?;
        Ok(Some(Out::Snapshot(head, sealed)))
    }

    // The batch has its number. It comes in with the others, in order.
    pub fn numbered(&mut self, count: u64) {
        if self.sending.as_ref().is_some_and(|sent| sent.count == count) {
            self.going.at = None;
            self.going.tries = 0;
        }
    }

    pub fn refused(&mut self, now: Millis, count: u64, why: Refused) {
        if self.sending.as_ref().is_none_or(|sent| sent.count != count) {
            return;
        }
        let names_newer = self.sending.as_ref().is_some_and(|sent| match why {
            Refused::OtherKey(version) => version > sent.sealed.kv,
            Refused::Behind { from } => from > sent.after,
            _ => false,
        });
        let refusal = match why {
            Refused::Later(wait) => {
                self.going.at = Some(now + wait.unwrap_or_else(|| backoff(self.going.tries)));
                self.going.tries += 1;
                return;
            }
            // A copy on its way may still get a number, so its text stays on its way.
            Refused::Over(over) => {
                self.going.at = None;
                self.ends(over);
                return;
            }
            Refused::Behind { from } => {
                self.going.from = from;
                Refusal::Behind { from }
            }
            Refused::OtherKey(version) => {
                self.going.wants = Some(version);
                Refusal::ThisBatch
            }
            Refused::Adopted { .. } | Refused::MarkTooSoon | Refused::Batch => Refusal::ThisBatch,
        };
        // A saved text waits for no typing, so it would go again at once. A newer one was never refused.
        if self.going.saves.is_some() && self.save.is_none() && !names_newer {
            self.going.save_at = now + backoff(self.going.saves_back);
            self.going.saves_back += 1;
        }
        self.text.refused(count, refusal);
        let Some(sent) = self.sending.take() else {
            return;
        };
        self.came_back(now);
        if sent.mark {
            self.marks.due_at = (why == Refused::MarkTooSoon).then_some(now + MARKS_APART);
        }
        self.not_adopted(now, &sent, why);
    }

    // Its text is typing again, and so is the hash that was to go with it.
    pub(super) fn came_back(&mut self, now: Millis) {
        self.save = self.save.or(self.going.saves.take());
        self.going.at = None;
        self.going.tries = 0;
        self.unstored.get_or_insert(now);
    }

    // The snapshot has no number of its own, so it is named by the mark's.
    pub fn snapshot_refused(&mut self, now: Millis, number: u64, why: Refused) {
        match why {
            Refused::Over(over) => self.ends(over),
            // It may be the log's first, which nobody can join before, so it goes again under that key.
            Refused::OtherKey(version) => {
                if let Some(kept) = self.snapshot.as_mut().filter(|kept| kept.number == number) {
                    // A server restored from a backup can name an older key, and there is no other to wait for then.
                    let is_newer = Some(version) > kept.kv;
                    kept.goes_at = Some(if is_newer { now } else { now + backoff(kept.tries) });
                    kept.tries = if is_newer { 0 } else { kept.tries + 1 };
                    self.going.wants = self.going.wants.max(Some(version));
                }
            }
            // The first one stays, whatever the server has against it.
            _ => {
                let wait = match why {
                    Refused::Later(wait) => wait,
                    _ if number == 0 => None,
                    _ => {
                        self.snapshot.take_if(|kept| kept.number == number);
                        return;
                    }
                };
                if let Some(kept) = self.snapshot.as_mut().filter(|kept| kept.number == number) {
                    kept.goes_at = Some(now + wait.unwrap_or_else(|| backoff(kept.tries)));
                    kept.tries += 1;
                }
            }
        }
    }

    // Another one goes out in its place. The server never stores a cursor message, so nothing of it can come late.
    pub fn cursor_refused(&mut self, now: Millis, why: Refused) {
        match why {
            Refused::Over(over) => self.ends(over),
            Refused::OtherKey(version) => {
                self.going.wants = self.going.wants.max(Some(version));
                self.cursor.now = true;
            }
            Refused::Later(wait) => {
                self.cursor.now = true;
                self.cursor.at = Some(now + wait.unwrap_or(FIRST_RETRY));
            }
            _ => {}
        }
    }
}

fn backoff(tries: u32) -> Millis {
    (FIRST_RETRY << tries.min(6)).min(LAST_RETRY)
}
