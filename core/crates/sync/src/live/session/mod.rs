// One live session between the merge (`live-text`), its seals (`tablepro_keys::live`) and whoever runs it (0164). No
// I/O and no clock: the runner says what time it is, hands over what came, and does what `due` says. The merge and the
// chain move together or not at all.

mod came;
mod copies;
mod error;
mod out;
mod plan;

use live_text::{Change, Delivery, Edit, EditError, Selection, Session, Snapshot, State, StateError, UndoStep, Writer};
use sha2::{Digest, Sha256};
use tablepro_keys::KeysError;
use tablepro_keys::encoding::{AccountId, LiveLogId, LiveSessionId, Origin, Version};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::{BatchHead, LiveChain, LiveLog, Sender, SnapshotHead, open_snapshot};
use tablepro_records::Kind;

pub use self::came::{Here, Numbered, Received};
use self::copies::Copies;
pub use self::error::LiveError;
use self::out::Going;
pub use self::out::{Out, Refused};
pub use self::plan::Due;
use self::plan::{CursorClock, KeptSnapshot, Marks};
use super::draft::{Draft, SentBatch};
use super::store::QueryPlace;
use crate::api::ids::EpochId;
use crate::api::key_flows::HeldVaultKey;

// From any clock that never goes back.
pub type Millis = u64;

// A random number below the one it gets, so devices that see the same thing don't all act at once.
pub type Dice = fn(Millis) -> Millis;

// The log a session is in, as the server named it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogName {
    pub epoch: EpochId,
    pub log: LiveLogId,
    pub format: u32,
}

// Why the session is over. The editor keeps its text, and the way on is a new session that takes this one's typing
// over (`take_over`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    // Someone has another text for the same place, or was told another history.
    Split,
    // It ended, it is from another epoch, or this device was away for too long.
    Log,
    // The server takes nothing from this session any more. It still reads, up to where the server ended it.
    Session,
    // This person or device may not edit together here any more.
    Person,
    // The server numbered a batch under a key the vault had left by then. Someone who is out of the vault can have
    // written it.
    OldKey,
    // The stored draft was an old one: the log has batches of this session it doesn't know. What it holds as not sent
    // may be in the text already.
    OldDraft,
}

// What became of the typing of a session that is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakenOver {
    Nothing,
    // It goes out as this session's own. The editor has to change this much to show the log's text with it.
    Typing,
    // Show both. What the person picks goes in as an edit.
    Both { mine: String, theirs: String },
}

pub struct LiveSession {
    me: Sender,
    name: LogName,
    text: Session,
    chain: LiveChain,
    // The hashes of the last saved texts in this log, the newest last.
    saving: Vec<[u8; 32]>,
    sending: Option<SentBatch>,
    going: Going,
    // The highest count this session has used.
    counted: u64,
    // Whether it has read the log to its end since it last lost touch. Nothing goes out before.
    caught_up: bool,
    // Read from the draft file, and the server hasn't confirmed it since. Another session may have sent its typing.
    restored: bool,
    over: Option<Over>,
    // Whether anyone else has the query open. True until the runner knows better.
    others: bool,
    // The vault's newest version this device holds.
    newest: Version,
    // The log's last number when the server was asked with that version here. An honest one numbers nothing under an
    // older key after it. None until it was asked.
    older_keys_until: Option<u64>,
    too_long: bool,
    leaving: bool,
    save: Option<[u8; 32]>,
    copies: Copies,
    marks: Marks,
    snapshot: Option<KeptSnapshot>,
    cursor: CursorClock,
    // Since when what is on the disk is behind.
    unstored: Option<Millis>,
    // When the text last changed.
    changed_at: Millis,
    uncompared: came::Uncompared,
    dice: Dice,
}

impl LiveSession {
    // For whoever makes the log. The snapshot at 0 is due at once: nobody else can join before. `saving` are the hashes
    // of saved texts this one has in it, as the log before said.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is another thing the server or the device says"
    )]
    pub fn start(
        origin: &Origin,
        query: &QueryPlace,
        name: LogName,
        me: Sender,
        text: &str,
        saving: &[[u8; 32]],
        newest: Version,
        dice: Dice,
    ) -> Result<Self, LiveError> {
        let session = Session::open(writer(me), sha256, text).map_err(LiveError::Text)?;
        let chain = LiveChain::start(live_log(origin, query, name)?, text, newest)?;
        let mut started = Self::over_log(me, name, session, chain, newest, dice);
        started.caught_up = true;
        started.has_saved(sha256(text.as_bytes()));
        for hash in saving {
            started.has_saved(*hash);
        }
        started.older_keys_until = Some(0);
        started.cursor.now = true;
        started.keep_snapshot(0, true);
        Ok(started)
    }

    // `key` is the one the snapshot is under. If it `is_undecided`, the person decides before anything goes out.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is another thing the server or the device says"
    )]
    pub fn join(
        origin: &Origin,
        query: &QueryPlace,
        name: LogName,
        me: Sender,
        head: &SnapshotHead,
        sealed: &Sealed,
        key: &HeldVaultKey,
        newest: Version,
        dice: Dice,
    ) -> Result<Self, LiveError> {
        let log = live_log(origin, query, name)?;
        let opened = match open_snapshot(key.version_key()?, &log, newest, head, sealed) {
            Err(KeysError::Open | KeysError::Encoding { .. }) => return Err(LiveError::Snapshot),
            opened => opened?,
        };
        let snapshot = Snapshot::read(opened.plaintext()).map_err(|_| LiveError::Snapshot)?;
        let session =
            Session::join(writer(me), sha256, name.format, snapshot.at, &snapshot.text).map_err(LiveError::Join)?;
        let chain = LiveChain::join(opened, snapshot.at, snapshot.chain, &snapshot.text)?;
        let mut joined = Self::over_log(me, name, session, chain, newest, dice);
        joined.saving = snapshot.saving;
        // It is there already.
        joined.marks.snapshot_at = Some(snapshot.at);
        Ok(joined)
    }

    // It reads the log to its end before anything goes out. An old draft shows there.
    pub fn restore(
        origin: &Origin,
        query: &QueryPlace,
        account: AccountId,
        draft: &Draft,
        newest: Version,
        dice: Dice,
    ) -> Result<Self, LiveError> {
        let name = LogName {
            epoch: draft.epoch,
            log: draft.log,
            format: draft.format,
        };
        let me = Sender {
            account,
            session: draft.session,
        };
        let state = State::read(&draft.state).map_err(LiveError::Draft)?;
        let (position, floor, counted) = (state.position, state.floor, state.count);
        let on_its_way = state.sent.as_ref().map(|sent| (sent.count, sent.after, sent.mark));
        let sealed = draft
            .sending
            .as_ref()
            .map(|sending| (sending.count, sending.after, sending.mark));
        if on_its_way != sealed || state.me != writer(me) {
            return Err(LiveError::Draft(StateError::Inconsistent));
        }
        let session = Session::restore(state, sha256).map_err(LiveError::Draft)?;
        let chain = LiveChain::from_bytes(live_log(origin, query, name)?, position, &draft.chain)?;
        let mut restored = Self::over_log(me, name, session, chain, newest, dice);
        restored.restored = true;
        restored.saving.clone_from(&draft.saving);
        restored.save = draft.save;
        restored.sending.clone_from(&draft.sending);
        restored.going.again();
        restored.counted = counted;
        restored.marks.at = floor;
        if restored.text.split_by().is_some() {
            restored.over = Some(Over::Split);
        }
        Ok(restored)
    }

    fn over_log(me: Sender, name: LogName, text: Session, chain: LiveChain, newest: Version, dice: Dice) -> Self {
        let marks = Marks::at(text.position());
        Self {
            me,
            name,
            text,
            chain,
            saving: Vec::new(),
            sending: None,
            going: Going::default(),
            counted: 0,
            caught_up: false,
            restored: false,
            over: None,
            others: true,
            newest,
            older_keys_until: None,
            too_long: false,
            leaving: false,
            save: None,
            copies: Copies::default(),
            marks,
            snapshot: None,
            cursor: CursorClock::default(),
            unstored: None,
            changed_at: 0,
            uncompared: came::Uncompared::default(),
            dice,
        }
    }

    // For what the app shows: the text, its delivery, the cursors.
    pub fn text(&self) -> &Session {
        &self.text
    }

    pub fn name(&self) -> LogName {
        self.name
    }

    pub fn over(&self) -> Option<Over> {
        self.over
    }

    // No longer than the others take. The text is only on this device until it is shorter.
    pub fn is_too_long(&self) -> bool {
        self.too_long
    }

    // The text came under an older key, so someone who is out of the vault can have made it.
    pub fn is_undecided(&self) -> bool {
        self.chain.is_undecided()
    }

    pub fn person_decided(&mut self, now: Millis) {
        self.chain.person_decided();
        self.unstored.get_or_insert(now);
        self.look_for_mark(now);
    }

    // Returns what the editor has to correct.
    pub fn typed(
        &mut self,
        now: Millis,
        edits: &[Edit],
        selections: &[Selection],
        step: UndoStep,
    ) -> Result<Vec<Edit>, EditError> {
        let corrections = self.text.edited(edits, selections, step)?;
        if !edits.is_empty() {
            self.changed(now);
        }
        Ok(corrections)
    }

    // An input method's text came in with `UndoStep::None` and now it stays.
    pub fn accepted(&mut self, ranges: &[(u32, u32)], joined: bool) -> Result<(), EditError> {
        self.text.accepted(ranges, joined)
    }

    pub fn selected(&mut self, selections: &[Selection]) {
        self.text.select(selections);
    }

    pub fn undo(&mut self, now: Millis) -> Option<Vec<Edit>> {
        let edits = self.text.undo()?;
        self.changed(now);
        Some(edits)
    }

    pub fn redo(&mut self, now: Millis) -> Option<Vec<Edit>> {
        let edits = self.text.redo()?;
        self.changed(now);
        Some(edits)
    }

    fn changed(&mut self, now: Millis) {
        self.too_long = false;
        self.changed_at = now;
        self.unstored.get_or_insert(now);
    }

    // The person asks for it after `Delivery::Stopped`.
    pub fn resume(&mut self) {
        self.text.resume();
        self.going.save_goes_now();
    }

    // The text is about to be saved. What was typed goes first, with the hash of the saved text, and then a mark. The
    // save waits for neither.
    pub fn saves(&mut self, now: Millis, text: &str) {
        let hash = sha256(text.as_bytes());
        self.save = Some(hash);
        self.going.save_goes_now();
        self.copies.saved_here(hash);
        self.unstored.get_or_insert(now);
        self.marks.after_save = true;
        self.look_for_mark(now);
    }

    // Somebody else has the query open, or nobody does any more.
    pub fn others_have_it_open(&mut self, others: bool) {
        if others && !self.others {
            self.going.at_once = true;
            self.cursor.now = true;
        }
        self.others = others;
    }

    // The device has a newer key of the vault. The first one that does puts a mark under it.
    pub fn newest_key(&mut self, now: Millis, version: Version) {
        if version > self.newest {
            self.newest = version;
            self.older_keys_until = None;
        }
        self.look_for_mark(now);
    }

    // The vault's newest version here, to go with the next read of the log.
    pub fn newest(&self) -> Version {
        self.newest
    }

    // Whether to ask the server for the log although the stream is up: from that answer on, older keys are over.
    pub fn asks_for_end(&self) -> bool {
        self.older_keys_until.is_none() && self.over.is_none()
    }

    // The stream broke or the device slept. It reads on from `text().position()`, and until `caught_up` it sends nothing
    // but a start it still owes.
    pub fn lost_touch(&mut self) {
        self.caught_up = false;
        self.others = true;
        self.going.again();
        self.start_goes_now();
    }

    // The log's newest number, as the read that had no more after it said, and `newest` from before it was asked for.
    pub fn read_to_end(&mut self, now: Millis, number: u64, newest: Version) {
        if newest == self.newest {
            self.older_keys_until.get_or_insert(number);
        }
        if !self.caught_up && self.text.position() >= number {
            self.caught_up = true;
            self.cursor.now = true;
            self.look_for_mark(now);
            self.look_at_copies(now);
        }
    }

    // Each answer about a log and each of its events names the epoch. In another one this log has ended.
    pub fn epoch(&mut self, epoch: EpochId) {
        if epoch != self.name.epoch {
            self.ends(Over::Log);
        }
    }

    pub fn log_ended(&mut self) {
        self.ends(Over::Log);
    }

    // The server took a cursor message, so it hadn't ended this session. A number for a batch doesn't say that: a batch
    // that went out before gets its number again, also after the session ended.
    pub fn cursor_taken(&mut self) {
        if self.caught_up {
            self.restored = false;
        }
    }

    // Whether it is still only what the draft file said.
    pub fn is_restored(&self) -> bool {
        self.restored
    }

    // The server said it about something other than the batch on its way.
    pub fn session_ended(&mut self) {
        self.ends(Over::Session);
    }

    // What already keeps it from going on stays the reason: after a split no text is taken over by itself.
    pub(in crate::live) fn ends(&mut self, over: Over) {
        if matches!(self.over, None | Some(Over::Session)) {
            self.over = Some(over);
        }
    }

    // The person leaves. Typing goes at once, then a last cursor message that takes the caret away.
    pub fn leave(&mut self) {
        self.leaving = true;
        self.going.at_once = true;
    }

    // Nothing of theirs waits here, so the row in the draft file can go.
    pub fn has_left(&self) -> bool {
        // The query itself is saved, so nobody waits for one that came back.
        let said_all = self.cursor.gone && (self.save.is_none() || self.going.saves_back > 0);
        self.leaving && self.text.delivery() == Delivery::UpToDate && (said_all || self.over.is_some())
    }

    // Written before anything that `take` made goes out, and when `Due::Store` says so.
    pub fn draft(&self) -> Result<Draft, LiveError> {
        let state = self.text.state();
        Ok(Draft {
            epoch: self.name.epoch,
            log: self.name.log,
            format: self.name.format,
            session: self.me.session,
            unsent: has_typing(&state),
            state: state.write(),
            chain: self.chain.to_bytes()?,
            saving: self.saving.clone(),
            save: self.save.or(self.going.saves),
            sending: self.sending.clone(),
        })
    }

    // Said as the draft is made, not once it is on the disk: typing may come in between.
    pub fn stored(&mut self) {
        self.unstored = None;
    }

    pub fn not_stored(&mut self, now: Millis) {
        self.unstored = Some(now);
    }

    pub fn is_stored(&self) -> bool {
        self.unstored.is_none()
    }

    pub fn is_caught_up(&self) -> bool {
        self.caught_up
    }

    pub fn account(&self) -> AccountId {
        self.me.account
    }

    pub fn id(&self) -> LiveSessionId {
        self.me.session
    }

    // What `old` still has as typing, now that this session has read as far as the server said. Only a log that ended
    // by itself and a session the server ended leave typing that can't be in the text yet. Nobody has typed in this one
    // before. `had_ended` is the server's word that `old` had ended before this session named it, and none counts as
    // yes. If `old` is restored too, a session the draft doesn't know may have sent the typing (0164). It doesn't read
    // on then, so that what it shows is what the person had.
    pub fn take_over(&mut self, now: Millis, old: &Self, had_ended: Option<bool>) -> TakenOver {
        let had_ended = had_ended.unwrap_or(true);
        let mine = old.text.text();
        let theirs = self.text.text();
        // What the others had typed may be only here. After `OldKey` the log may have text the person never saw.
        let only_typing_counts = !matches!(old.over, Some(Over::Split | Over::Log | Over::OldKey));
        if mine == theirs || (only_typing_counts && !has_typing(&old.text.state())) {
            return TakenOver::Nothing;
        }
        let same_place = match old.over {
            Some(Over::Session) => {
                !(old.restored && had_ended) && old.name == self.name && old.text.position() == self.text.position()
            }
            Some(Over::Log) => self.text.position() == 0,
            _ => false,
        };
        if same_place && self.takes_typing(now, old) {
            return TakenOver::Typing;
        }
        TakenOver::Both { mine, theirs }
    }

    // After a log ended: `old`'s typing goes in at number 0, before this session reads `batches`, all that the new log
    // has. False says that it didn't: read them, then `take_over`. If `old` is restored, a batch from this account may
    // be that typing, sent before an old copy of the draft was put back (0164).
    pub fn goes_on_from(&mut self, now: Millis, old: &Self, batches: &[Numbered]) -> bool {
        let may_have_it = old.restored && batches.iter().any(|batch| batch.head.from.account == self.me.account);
        old.over == Some(Over::Log) && self.text.position() == 0 && !may_have_it && self.takes_typing(now, old)
    }

    fn takes_typing(&mut self, now: Millis, old: &Self) -> bool {
        let numbered = old.text.state().text;
        if numbered != self.text.text() {
            return false;
        }
        let Ok(typing) = Change::between(&numbered, &old.text.text()) else {
            return false;
        };
        self.typed(now, &typing.edits(), &[], UndoStep::New).is_ok()
    }

    // This text has all of that saved one.
    fn has_saved(&mut self, hash: [u8; 32]) {
        self.saving.retain(|saved| *saved != hash);
        self.saving.push(hash);
        let over = self.saving.len().saturating_sub(live_text::limits::MAX_SAVING);
        self.saving.drain(..over);
    }

    pub(in crate::live) fn saving(&self) -> &[[u8; 32]] {
        &self.saving
    }

    fn head(&self, sent: &SentBatch) -> BatchHead {
        sent.head(self.me.account, self.me.session)
    }
}

// Without the text: it is the person's query.
impl std::fmt::Debug for LiveSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveSession")
            .field("name", &self.name)
            .field("position", &self.text.position())
            .field("caught_up", &self.caught_up)
            .field("over", &self.over)
            .finish_non_exhaustive()
    }
}

fn has_typing(state: &State) -> bool {
    !state.unsent.is_empty() || state.sent.as_ref().is_some_and(|sent| !sent.change.is_empty())
}

fn writer(of: Sender) -> Writer {
    Writer(of.session.0.as_u128())
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn live_log(origin: &Origin, query: &QueryPlace, name: LogName) -> Result<LiveLog, LiveError> {
    let kind = Kind::LibraryQuery.as_str();
    Ok(LiveLog::new(
        origin,
        query.vault,
        kind,
        &query.record_id,
        name.log,
        name.format,
    )?)
}

#[cfg(test)]
mod tests;
