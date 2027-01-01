// What came from the others, and our own batches with their numbers.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use live_text::{Batch, Edit, Incoming, Presence, Writer};
use tablepro_keys::KeysError;
use tablepro_keys::encoding::Version;
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::{Adoption, BatchHead, Empty, Opened, Sender, VaultKey, open_presence};

use super::out::ADOPT_AGAIN;
use super::plan::SPREAD;
use super::{LiveError, LiveSession, Millis, Over, writer};
use crate::api::key_flows::VaultKeyAt;

const MOST_SAVING: usize = live_text::limits::MAX_SAVING;

// A batch as the server shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Numbered {
    pub number: u64,
    pub head: BatchHead,
    pub sealed: Sealed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Received {
    // What the editor has to change.
    Taken {
        edits: Vec<Edit>,
        counted: bool,
        // It is under an older key than the newest here, so someone who is out of the vault by now can have written it.
        under_older_key: bool,
    },
    Known,
    // Some before it are missing: read the log from here on.
    Gap,
    // Nothing goes on before the device has this version. A server can also make one up, so the person can copy their
    // typing and leave.
    NeedsKey(Version),
    // See `over`.
    Over,
}

// What a cursor message says of whoever sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Here {
    Yes,
    Left,
    Unknown,
}

// Since when messages come under a name with nobody's history compared.
#[derive(Default)]
pub(super) struct Uncompared(BTreeMap<Writer, (Option<u64>, Millis)>);

impl LiveSession {
    // In order, ours too. `key` is what the device has of the version the batch is under. An error is the server's
    // doing and changes nothing: read the log again from here.
    pub fn receive(&mut self, now: Millis, came: &Numbered, key: &VaultKeyAt) -> Result<Received, LiveError> {
        if !matches!(self.over, None | Some(Over::Session)) {
            return Ok(Received::Over);
        }
        let next = self.text.position() + 1;
        if came.number != next {
            return Ok(if came.number < next {
                Received::Known
            } else {
                Received::Gap
            });
        }
        let ours = came.head.from.session == self.me.session;
        if ours && came.head.count > self.counted {
            self.over = Some(Over::OldDraft);
            return Ok(Received::Over);
        }
        let under_older_key = came.sealed.kv < self.newest;
        let too_late = self.older_keys_until.is_some_and(|until| came.number > until);
        // After the first batch under the newer key it counts as empty for everyone.
        if under_older_key && too_late && came.sealed.kv >= self.chain.log_kv() {
            self.over = Some(Over::OldKey);
            return Ok(Received::Over);
        }
        let Some(incoming) = self.opened(came, key)? else {
            return Ok(Received::NeedsKey(came.sealed.kv));
        };
        let from = incoming.from;
        let Ok(applied) = self.text.receive(came.number, incoming) else {
            self.over = Some(Over::Log);
            return Ok(Received::Over);
        };
        self.changed_at = now;
        self.marks.bytes += came.sealed.ct.len();
        if ours && self.sending.take_if(|sent| sent.count == came.head.count).is_some() {
            if applied.counted {
                self.going.at = None;
                self.unstored.get_or_insert(now);
            } else {
                self.came_back(now);
            }
        }
        self.look_at_adoption(now, came, applied.saving);
        if let Some(hash) = applied.saving {
            self.saving.retain(|saved| *saved != hash);
            self.saving.push(hash);
            let over = self.saving.len().saturating_sub(MOST_SAVING);
            self.saving.drain(..over);
        }
        if came.head.mark {
            self.marks = super::Marks {
                seen_at: Some(now),
                snapshot_at: self.marks.snapshot_at,
                ..super::Marks::at(came.number)
            };
        }
        for (of, presence) in applied.due {
            self.compare(of, presence);
        }
        if came.head.mark && self.over.is_none() {
            self.keep_snapshot(now, ours);
        }
        self.heard(now, from);
        self.look_for_mark(now);
        Ok(Received::Taken {
            edits: applied.edits,
            counted: applied.counted,
            under_older_key: applied.counted && under_older_key,
        })
    }

    // The chain moves with it, so the merge has to take it right after. None when the key isn't here.
    fn opened(&mut self, came: &Numbered, key: &VaultKeyAt) -> Result<Option<Incoming>, LiveError> {
        let key = match key {
            VaultKeyAt::Held(key) => VaultKey::Held(key.version_key()?),
            VaultKeyAt::NotYet | VaultKeyAt::NeedsUpdate => VaultKey::NotYet,
        };
        let batch = match self.chain.open_batch(|_| key, came.number, &came.head, &came.sealed)? {
            Opened::NeedsKey(_) => return Ok(None),
            Opened::Batch(plaintext) => Batch::read(&plaintext).ok(),
            Opened::Empty(why) => {
                // If it was the last from someone with another history, this one shows it.
                self.cursor.now |= why == Empty::DoesNotOpen;
                None
            }
        };
        Ok(Some(Incoming {
            from: writer(came.head.from),
            count: came.head.count,
            after: came.head.after,
            mark: came.head.mark,
            batch,
        }))
    }

    // Whether the batch would change the text here or right beside it, which an open word of an input method asks.
    pub fn touches(&self, came: &Numbered, key: &VaultKeyAt, range: RangeInclusive<u32>) -> bool {
        let VaultKeyAt::Held(key) = key else {
            return false;
        };
        let Ok(key) = key.version_key() else {
            return false;
        };
        let opened = self
            .chain
            .clone()
            .open_batch(|_| VaultKey::Held(key), came.number, &came.head, &came.sealed);
        let Ok(Opened::Batch(plaintext)) = opened else {
            return false;
        };
        let incoming = Incoming {
            from: writer(came.head.from),
            count: came.head.count,
            after: came.head.after,
            mark: came.head.mark,
            batch: Batch::read(&plaintext).ok(),
        };
        self.text.touches(&incoming, range)
    }

    // The next try names the number of the last one, and everyone sees that.
    fn look_at_adoption(&mut self, now: Millis, came: &Numbered, saving: Option<[u8; 32]>) {
        if saving.is_some() && self.save == saving {
            self.save = None;
        }
        let Some(adopting) = &mut self.adopting else {
            return;
        };
        if saving == Some(adopting.hash) {
            self.adopting = None;
        } else if came.head.adopts == Some(Adoption::new(&adopting.saved.change_tag, adopting.last)) {
            adopting.last = came.number;
            adopting.at = now + ADOPT_AGAIN + (self.dice)(SPREAD);
        }
    }

    // One that doesn't open or read, or is under an older key, says nothing: anyone who can send could make it.
    pub fn cursor(&mut self, now: Millis, from: Sender, sealed: &Sealed, key: &VaultKeyAt) -> Result<Here, LiveError> {
        let VaultKeyAt::Held(key) = key else {
            return Ok(Here::Unknown);
        };
        if self.over.is_some() || from.session == self.me.session {
            return Ok(Here::Unknown);
        }
        let log = self.chain.log();
        let Ok(plaintext) = open_presence(key.version_key()?, log, self.newest, from, sealed) else {
            return Ok(Here::Unknown);
        };
        let Ok(presence) = Presence::read(&plaintext) else {
            return Ok(Here::Unknown);
        };
        let here = if presence.gone { Here::Left } else { Here::Yes };
        let from = writer(from);
        self.compare(from, presence);
        if self.over.is_none() {
            // It may have been the match that a snapshot of this mark waited for.
            self.keep_snapshot(now, false);
        }
        self.heard(now, from);
        Ok(here)
    }

    fn compare(&mut self, from: Writer, presence: Presence) {
        match self.chain.compare(presence.at, &presence.chain) {
            Err(KeysError::Forked) => self.text.forked(from),
            _ => {
                let _ = self.text.meet(from, presence);
            }
        }
        if self.text.split_by().is_some() {
            self.over = Some(Over::Split);
        }
    }

    // The person closed it, or the server didn't hear them for a while.
    pub fn gone(&mut self, session: Sender) {
        self.text.drop_cursor(writer(session));
        self.uncompared.0.remove(&writer(session));
    }

    fn heard(&mut self, now: Millis, from: Writer) {
        if from == writer(self.me) {
            return;
        }
        let compared = self.text.compared_at(from);
        let entry = self.uncompared.0.entry(from).or_insert((compared, now));
        if entry.0 != compared {
            *entry = (compared, now);
        }
        if compared == Some(self.text.position()) {
            entry.1 = now;
        }
    }

    // Since when messages come under this name and none shows that they see the same text. After minutes, say so.
    pub fn uncompared_since(&self, session: Sender) -> Option<Millis> {
        self.uncompared.0.get(&writer(session)).map(|(_, since)| *since)
    }
}
