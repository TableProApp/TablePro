// What one query's task and the app share. The app's thread is the only one that takes what others typed, so the text
// in the editor and the text here are never two (0164).

use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::{Duration, Instant};

use live_text::{Change, Delivery, Edit, Selection};
use tablepro_keys::encoding::{AccountId, LiveSessionId, TeamId, Version};
use tablepro_keys::live::Sender;

use super::people::{People, colors};
use crate::api::key_flows::VaultKeyAt;
use crate::live::{LiveSession, Millis, Numbered, Over, Received, TakenOver};

// The app's thread gets the rest with the next signal.
const AT_ONCE: Duration = Duration::from_millis(30);
// From here on the editor gets the difference, not each batch.
const AS_ONE: usize = 8;
const UNCOMPARED: Millis = 3 * 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivePhase {
    Together,
    // It reads what the others typed. Nothing of ours goes out before.
    CatchingUp,
    Offline,
    // This device has no key for what came.
    WaitingForKey,
    // With `again`, `join_again` goes on from the text as it is. Without it, the query has to be opened again.
    Stopped { code: &'static str, again: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LivePerson {
    pub account: AccountId,
    pub session: LiveSessionId,
    // 0 to 7.
    pub color: u8,
    pub selections: Vec<Selection>,
    // For minutes nothing has shown that they see the same text.
    pub uncompared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveState {
    pub phase: LivePhase,
    // Something typed here is only on this device.
    pub unsent: bool,
    pub too_long: bool,
    // The server sent our typing back twice. `resume` tries again.
    pub sending_stopped: bool,
    // The text came under an older key than the vault has now, so someone who is out of it can have made it.
    pub undecided: bool,
    // This text is the log's word alone: nobody is here who has the same.
    pub unconfirmed: bool,
    pub conflict: bool,
    // The code of the last draft that could not be written.
    pub not_stored: Option<&'static str>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub people: Vec<LivePerson>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTaken {
    // For the editor, one after the other. The edits of each are all in the text before it.
    pub steps: Vec<Vec<Edit>>,
    // What the person had, where the log has another text. It goes in a tab of its own, and then `kept` is called.
    // Nothing goes out before that.
    pub mine: Option<String>,
    // The others changed the query while this device couldn't hear them, and there was typing here.
    pub changed_while_away: bool,
    // One of these came under an older key.
    pub under_older_key: bool,
    pub state: LiveState,
}

pub(super) struct Came {
    pub(super) batch: Numbered,
    pub(super) key: Arc<VaultKeyAt>,
}

// A session that takes the place of one that is over, as soon as the app takes it.
pub(super) struct Next {
    pub(super) session: LiveSession,
    pub(super) batches: VecDeque<Came>,
    pub(super) end: (u64, Version),
    pub(super) had_ended: Option<bool>,
    pub(super) started: bool,
}

pub(super) struct State {
    pub(super) vault: TeamId,
    pub(super) session: LiveSession,
    pub(super) next: Option<Next>,
    pub(super) inbox: VecDeque<Came>,
    // The last number the inbox ever had.
    pub(super) queued_to: u64,
    // The log's end as the last read said it, with the newest key from before.
    pub(super) end: Option<(u64, Version)>,
    pub(super) wants_read: bool,
    pub(super) needs_key: Option<Version>,
    // Whether the stream follows the query, and whether the last call got no answer.
    pub(super) up: bool,
    pub(super) away: bool,
    pub(super) stopped: Option<(&'static str, bool)>,
    pub(super) person_code: Option<&'static str>,
    pub(super) asked_again: bool,
    pub(super) rejoined: Vec<Millis>,
    pub(super) people: People,
    pub(super) fixes: Vec<Vec<Edit>>,
    pub(super) mine: Option<String>,
    pub(super) waits_for_kept: bool,
    pub(super) attached: bool,
    pub(super) leaving: Option<Millis>,
    pub(super) typed_while_away: bool,
    pub(super) not_stored: Option<&'static str>,
    pub(super) started: bool,
}

// What one pass over the inbox brought.
#[derive(Default)]
pub(super) struct Brought {
    pub(super) steps: Vec<Vec<Edit>>,
    pub(super) under_older_key: bool,
    pub(super) more: bool,
}

impl State {
    pub(super) fn new(vault: TeamId, session: LiveSession, started: bool) -> Self {
        Self {
            vault,
            queued_to: session.text().position(),
            session,
            next: None,
            inbox: VecDeque::new(),
            end: None,
            wants_read: false,
            needs_key: None,
            up: false,
            away: false,
            stopped: None,
            person_code: None,
            asked_again: false,
            rejoined: Vec::new(),
            people: People::default(),
            fixes: Vec::new(),
            mine: None,
            waits_for_kept: false,
            attached: false,
            leaving: None,
            typed_while_away: false,
            not_stored: None,
            started,
        }
    }

    // False when some before them are missing.
    pub(super) fn queue(&mut self, came: impl IntoIterator<Item = Came>) -> bool {
        for came in came {
            if came.batch.number > self.queued_to + 1 {
                return false;
            }
            if came.batch.number == self.queued_to + 1 {
                self.queued_to += 1;
                self.inbox.push_back(came);
            }
        }
        true
    }

    pub(super) fn read_from_here(&mut self) {
        self.inbox.clear();
        self.queued_to = self.session.text().position();
        self.wants_read = true;
    }

    // With a word open in an input method, `word` is its place. One batch at a time then, since each moves it.
    pub(super) fn receive(&mut self, now: Millis, word: Option<&RangeInclusive<u32>>) -> Brought {
        let began = Instant::now();
        let mut brought = Brought::default();
        let mut taken = 0;
        while let Some(came) = self.inbox.front() {
            let waits = word.is_some_and(|word| {
                taken == 1 || self.session.touches(&came.batch, &came.key, word.clone())
            });
            if waits || (self.attached && began.elapsed() > AT_ONCE) {
                brought.more = taken > 0;
                break;
            }
            match self.session.receive(now, &came.batch, &came.key) {
                Ok(Received::Taken {
                    edits, under_older_key, ..
                }) => {
                    let from = came.batch.head.from;
                    if from.session != self.session.id() {
                        self.people.saw(from, now);
                    }
                    brought.under_older_key |= under_older_key;
                    if !edits.is_empty() {
                        brought.steps.push(edits);
                    }
                }
                Ok(Received::Known) => {}
                Ok(Received::NeedsKey(version)) => {
                    self.needs_key = Some(version);
                    break;
                }
                Ok(Received::Gap) => {
                    self.read_from_here();
                    break;
                }
                Ok(Received::Over) => {
                    self.inbox.clear();
                    break;
                }
                Err(error) => {
                    tracing::warn!(code = error.code(), "a live batch was not taken");
                    self.read_from_here();
                    break;
                }
            }
            self.needs_key = None;
            self.inbox.pop_front();
            taken += 1;
        }
        self.look_at_the_end(now);
        brought
    }

    pub(super) fn look_at_the_end(&mut self, now: Millis) {
        if let Some((number, newest)) = self.end {
            self.session.read_to_end(now, number, newest);
            if self.session.text().position() >= number {
                self.end = None;
                self.session.others_have_it_open(!self.people.is_empty());
            }
        }
    }

    pub(super) fn can_switch(&self) -> bool {
        self.next.is_some() && self.inbox.is_empty() && self.needs_key.is_none()
    }

    // The new session goes on with the typing of the old one. Returns what the editor has to change.
    pub(super) fn switch(&mut self, now: Millis) -> Vec<Edit> {
        let Some(next) = self.next.take() else {
            return Vec::new();
        };
        let before = self.session.text().text();
        let old = std::mem::replace(&mut self.session, next.session);
        let batches: Vec<Numbered> = next.batches.iter().map(|came| came.batch.clone()).collect();
        let goes_on = self.session.goes_on_from(now, &old, &batches);
        self.queued_to = batches.last().map_or(self.session.text().position(), |last| last.number);
        (self.inbox, self.end) = (next.batches, Some(next.end));
        self.started = next.started;
        self.people = People::default();
        let attached = std::mem::replace(&mut self.attached, false);
        self.receive(now, None);
        self.attached = attached;
        if !goes_on
            && let TakenOver::Both { mine, .. } = self.session.take_over(now, &old, next.had_ended)
        {
            self.mine = Some(mine);
            self.waits_for_kept = true;
        }
        self.wants_read = true;
        difference(&before, &self.session.text().text())
    }

    pub(super) fn take(&mut self, now: Millis, word: Option<&RangeInclusive<u32>>) -> (LiveTaken, bool) {
        let mut steps = std::mem::take(&mut self.fixes);
        let before = (self.inbox.len() > AS_ONE).then(|| self.session.text().text());
        let mut brought = self.receive(now, word);
        if let Some(before) = before
            && brought.steps.len() > 1
        {
            brought.steps = vec![difference(&before, &self.session.text().text())];
        }
        let changed = !brought.steps.is_empty();
        steps.append(&mut brought.steps);
        if word.is_none() && self.can_switch() {
            let edits = self.switch(now);
            if !edits.is_empty() {
                steps.push(edits);
            }
        }
        let changed_while_away = changed && self.typed_while_away;
        if changed || self.session.is_caught_up() {
            self.typed_while_away = false;
        }
        let taken = LiveTaken {
            steps,
            mine: self.mine.take(),
            changed_while_away,
            under_older_key: brought.under_older_key,
            state: self.shown(now),
        };
        (taken, brought.more)
    }

    pub(super) fn saw(&mut self, who: Sender, now: Millis) {
        self.people.saw(who, now);
        self.session.others_have_it_open(true);
    }

    pub(super) fn left(&mut self, who: Sender) -> bool {
        let was_here = self.people.left(who);
        self.session.gone(who);
        self.session.others_have_it_open(!self.people.is_empty());
        was_here
    }

    // True if someone was shown until now.
    pub(super) fn drop_silent(&mut self, now: Millis) -> bool {
        let silent = self.people.take_silent(now);
        for who in &silent {
            self.left(*who);
        }
        !silent.is_empty()
    }

    fn phase(&self) -> LivePhase {
        if let Some((code, again)) = self.stopped {
            LivePhase::Stopped { code, again }
        } else if self.away {
            LivePhase::Offline
        } else if self.needs_key.is_some() {
            LivePhase::WaitingForKey
        } else if self.session.is_caught_up() && self.session.over().is_none() {
            LivePhase::Together
        } else {
            LivePhase::CatchingUp
        }
    }

    pub(super) fn shown(&self, now: Millis) -> LiveState {
        let text = self.session.text();
        let me = self.session.account();
        let colors = colors(self.vault, self.people.all().map(|who| who.account).chain([me]));
        let mut people: Vec<LivePerson> = self
            .people
            .all()
            .map(|who| LivePerson {
                account: who.account,
                session: who.session,
                color: colors.get(&who.account).copied().unwrap_or_default(),
                selections: text
                    .cursors()
                    .find(|(writer, _)| writer.0 == who.session.0.as_u128())
                    .map(|(_, selections)| selections.to_vec())
                    .unwrap_or_default(),
                uncompared: self
                    .session
                    .uncompared_since(who)
                    .is_some_and(|since| now.saturating_sub(since) > UNCOMPARED),
            })
            .collect();
        people.sort_by_key(|person| (person.account.0, person.session.0));
        LiveState {
            phase: self.phase(),
            unsent: text.delivery() != Delivery::UpToDate,
            too_long: self.session.is_too_long(),
            sending_stopped: text.delivery() == Delivery::Stopped,
            undecided: self.session.is_undecided(),
            unconfirmed: !self.started && people.is_empty() && self.session.is_caught_up() && !text.matched(),
            conflict: self.session.conflict().is_some(),
            not_stored: self.not_stored,
            can_undo: text.can_undo(),
            can_redo: text.can_redo(),
            people,
        }
    }

    // Whether the old session still has to read what the server numbered for it, or nothing it has may count (0164).
    pub(super) fn old_reads_on(&self, had_ended: Option<bool>) -> bool {
        self.session.over() == Some(Over::Session) && !(self.session.is_restored() && had_ended.unwrap_or(true))
    }
}

pub(super) fn difference(before: &str, after: &str) -> Vec<Edit> {
    if before == after {
        return Vec::new();
    }
    Change::between(before, after).map_or_else(
        |_| {
            let length = u32::try_from(before.encode_utf16().count()).unwrap_or(u32::MAX);
            vec![Edit::new(0, length, after)]
        },
        |change| change.edits(),
    )
}
