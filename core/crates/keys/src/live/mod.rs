// The keys and messages of live editing (ADR 0164, Encryption): batches, snapshots and cursor messages, sealed under
// keys that come from the vault's key, and the chain of hashes that shows when a server tells two people different
// histories. The plaintexts are live-text's, and this module does not read them.
//
// Every device has to reach the same verdict on a numbered batch, also one that joined at a snapshot. So a verdict
// rests only on what came since the last mark.

pub mod draft;

use std::collections::VecDeque;
use std::fmt;

use uuid::Uuid;
use zeroize::Zeroizing;

use crate::KeysError;
use crate::check::check_not_below;
use crate::crypto::{self, NONCE_LEN};
use crate::encoding::{AccountId, Frame, Label, LiveLogId, LiveSessionId, Origin, Scope, TeamId, Version};
use crate::envelope::{Sealed, check_sealed_len};
use crate::keys::ScopeKey;
use crate::padding;
use crate::record_id::check_record_id;
use crate::scope_key::VersionRecord;

// How far behind its writer may be. live-text has the same limit.
pub const MAX_BEHIND: usize = 500;

// The largest integer every JSON reader keeps.
pub const MAX_NUMBER: u64 = (1 << 53) - 1;

// One snapshot before it is sealed. live-text has the same limit.
pub const MAX_SNAPSHOT: usize = 6 * (512 << 10) + 4096;

// The same one as the JSON of its sealed fields. Base64 and the padding make it 4.2 MB.
pub const MAX_SNAPSHOT_FIELDS: usize = 4_500_000;

const CHAIN_FORMAT: u8 = 1;

// What each key, message and chain of one log is bound to. The scope's id is the vault's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLog {
    origin: Origin,
    vault: TeamId,
    kind: String,
    record_id: String,
    log: LiveLogId,
    format: u32,
}

impl LiveLog {
    pub fn new(
        origin: &Origin,
        vault: TeamId,
        kind: &str,
        record_id: &str,
        log: LiveLogId,
        format: u32,
    ) -> Result<Self, KeysError> {
        if log.0.is_nil() || format == 0 {
            return Err(KeysError::encoding("a log without an id or a format"));
        }
        Self::named(origin, vault, kind, record_id, log, format)
    }

    // Stands in for the log in "I have this open", which people say with no session running.
    pub fn none(origin: &Origin, vault: TeamId, kind: &str, record_id: &str) -> Result<Self, KeysError> {
        Self::named(origin, vault, kind, record_id, LiveLogId(Uuid::nil()), 0)
    }

    fn named(
        origin: &Origin,
        vault: TeamId,
        kind: &str,
        record_id: &str,
        log: LiveLogId,
        format: u32,
    ) -> Result<Self, KeysError> {
        check_record_id(record_id)?;
        Ok(Self {
            origin: origin.clone(),
            vault,
            kind: kind.to_owned(),
            record_id: record_id.to_owned(),
            log,
            format,
        })
    }

    fn check_is_one(&self) -> Result<(), KeysError> {
        if self.log.0.is_nil() {
            return Err(KeysError::encoding("no log, only its place"));
        }
        Ok(())
    }

    // Tells a stored chain from another log's. It never leaves the device.
    fn fingerprint(&self) -> Result<[u8; 32], KeysError> {
        self.frame(Label::LiveLog)
            .finish()
            .map(|context| crypto::sha256(&context))
    }

    pub(crate) fn frame(&self, label: Label) -> Frame {
        let mut frame = Frame::new(label);
        frame
            .origin(&self.origin)
            .scope(Scope::Team(self.vault))
            .lp(self.kind.as_bytes())
            .lp(self.record_id.as_bytes())
            .id(self.log.0)
            .u32(self.format);
        frame
    }
}

// Who a message is from. The server refuses a session id from anyone but its owner, and a name in here is a label: a
// member who works with the server can use another's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sender {
    pub account: AccountId,
    pub session: LiveSessionId,
}

// The writer says that the batch brings in a query that was saved outside the log. The server numbers one for each saved
// version, and a retry names it. What is inside decides what the batch counts as: it brought the text in only if it
// counted with that text's hash in `saving`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Adoption {
    tag: [u8; 32],
    before: u64,
}

impl Adoption {
    // `change_tag` is the saved record's, and `before` the number of the last batch that adopted it, 0 for the first.
    pub fn new(change_tag: &str, before: u64) -> Self {
        Self {
            tag: crypto::sha256(change_tag.as_bytes()),
            before,
        }
    }
}

// What the server reads of a batch, besides the clear fields of `Sealed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchHead {
    pub from: Sender,
    pub count: u64,
    pub after: u64,
    pub mark: bool,
    pub adopts: Option<Adoption>,
}

impl BatchHead {
    // Read from the front, it can end in one way only, so nothing after it can pass for a part of it.
    fn put(&self, frame: &mut Frame) {
        frame.id(self.from.account.0).id(self.from.session.0);
        frame.u64(self.count).u64(self.after).u8(self.mark.into());
        frame.u8(self.adopts.is_some().into());
        if let Some(adoption) = &self.adopts {
            frame.lp(&adoption.tag).u64(adoption.before);
        }
    }
}

// What the server reads of a snapshot. `log_kv` is the newest key version of the batches up to `number`: without it a
// newcomer would take a batch under an older key that the others refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotHead {
    pub from: Sender,
    pub number: u64,
    pub log_kv: Version,
}

// The vault's key with the version it is of. Under another version's number, a batch would be empty for everyone, or
// for this device alone.
#[derive(Debug, Clone, Copy)]
pub struct VersionKey<'k> {
    key: &'k ScopeKey,
    kv: Version,
    scope: Scope,
}

impl<'k> VersionKey<'k> {
    // `record` is one the device has verified.
    pub fn new(record: &VersionRecord, key: &'k ScopeKey) -> Result<Self, KeysError> {
        record.check_key(key)?;
        Ok(Self {
            key,
            kv: record.key.version,
            scope: record.key.scope(),
        })
    }

    // For tests and vectors, with no record to check the key against.
    #[cfg(test)]
    pub(crate) fn claimed(log: &LiveLog, kv: Version, key: &'k ScopeKey) -> Self {
        Self {
            key,
            kv,
            scope: Scope::Team(log.vault),
        }
    }

    fn check_opens(&self, log: &LiveLog, sealed: &Sealed) -> Result<(), KeysError> {
        self.check_is_for(log)?;
        if self.kv != sealed.kv {
            return Err(KeysError::Mismatch {
                what: "a key is of another version than the message",
            });
        }
        Ok(())
    }

    fn check_is_for(&self, log: &LiveLog) -> Result<(), KeysError> {
        if self.scope != Scope::Team(log.vault) {
            return Err(KeysError::Mismatch {
                what: "a key is of another vault than the log",
            });
        }
        Ok(())
    }
}

pub(crate) fn live_key(key: &ScopeKey, log: &LiveLog) -> Result<Zeroizing<[u8; 32]>, KeysError> {
    crypto::hkdf32(key.expose(), &log.frame(Label::LiveKey).finish()?)
}

pub(crate) fn presence_key(key: &ScopeKey, log: &LiveLog) -> Result<Zeroizing<[u8; 32]>, KeysError> {
    crypto::hkdf32(key.expose(), &log.frame(Label::PresenceKey).finish()?)
}

fn message(log: &LiveLog, label: Label, kv: Version, from: Sender) -> Frame {
    let mut aad = log.frame(label);
    aad.u32(kv.get()).id(from.account.0).id(from.session.0);
    aad
}

// `seen` is the chain at `head.after`, so a batch opens only for someone with the history its writer had.
pub(crate) fn batch_aad(log: &LiveLog, kv: Version, head: &BatchHead, seen: &[u8; 32]) -> Result<Vec<u8>, KeysError> {
    let mut aad = log.frame(Label::Live);
    aad.u32(kv.get());
    head.put(&mut aad);
    aad.lp(seen);
    aad.finish()
}

pub(crate) fn snapshot_aad(log: &LiveLog, kv: Version, head: &SnapshotHead) -> Result<Vec<u8>, KeysError> {
    let mut aad = message(log, Label::LiveSnapshot, kv, head.from);
    aad.u64(head.number).u32(head.log_kv.get());
    aad.finish()
}

pub(crate) fn presence_aad(log: &LiveLog, kv: Version, from: Sender) -> Result<Vec<u8>, KeysError> {
    message(log, Label::Presence, kv, from).finish()
}

pub(crate) fn seal(
    subkey: &[u8; 32],
    kv: Version,
    aad: &[u8],
    plaintext: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<Sealed, KeysError> {
    let ct = crypto::aes_seal(subkey, &nonce, aad, &padding::pad(plaintext)?)?;
    Ok(Sealed { kv, nonce, ct })
}

pub(crate) fn open(subkey: &[u8; 32], aad: &[u8], sealed: &Sealed) -> Result<Zeroizing<Vec<u8>>, KeysError> {
    let padded = crypto::aes_open(subkey, &sealed.nonce, aad, &sealed.ct)?;
    Ok(Zeroizing::new(padding::unpad(&padded)?.to_vec()))
}

// `base` is the text the log starts from.
pub(crate) fn chain_start_input(log: &LiveLog, base: &str) -> Result<Vec<u8>, KeysError> {
    log.check_is_one()?;
    let mut input = log.frame(Label::LiveLog);
    input.lp(&crypto::sha256(base.as_bytes()));
    input.finish()
}

// chain(0).
pub(crate) fn chain_start(log: &LiveLog, base: &str) -> Result<[u8; 32], KeysError> {
    chain_start_input(log, base).map(|input| crypto::sha256(&input))
}

// Everything the server says of the batch, whether it opens or not.
pub(crate) fn chain_input(
    before: &[u8; 32],
    number: u64,
    head: &BatchHead,
    sealed: &Sealed,
) -> Result<Vec<u8>, KeysError> {
    let mut input = Frame::new(Label::LiveChain);
    input.reserve(sealed.ct.len() + 256);
    input.lp(before).u64(number);
    head.put(&mut input);
    input.u32(sealed.kv.get()).lp(&sealed.nonce).lp(&sealed.ct);
    input.finish()
}

// chain(number).
pub(crate) fn chain_step(
    before: &[u8; 32],
    number: u64,
    head: &BatchHead,
    sealed: &Sealed,
) -> Result<[u8; 32], KeysError> {
    chain_input(before, number, head, sealed).map(|input| crypto::sha256(&input))
}

// Why a numbered batch counts as empty for everyone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
    // Written before the last mark, or more than MAX_BEHIND batches ago.
    Behind,
    // Under an older key than a batch before it: its writer may be out of the vault by now.
    OlderKey,
    // Under a key version of another suite than the log's.
    OtherSuite,
    // Changed, moved, under another name, or written on another history. Send a cursor message at once: if it was the
    // last of these, it shows.
    DoesNotOpen,
}

impl Empty {
    pub fn name(self) -> &'static str {
        match self {
            Self::Behind => "behind",
            Self::OlderKey => "older_key",
            Self::OtherSuite => "other_suite",
            Self::DoesNotOpen => "does_not_open",
        }
    }
}

// The merge gets the head's `mark` with either of the first two: it moves the window in both crates.
pub enum Opened {
    Batch(Zeroizing<Vec<u8>>),
    // Give the merge no batch under this number.
    Empty(Empty),
    // The chain has not moved. Ask again with the key: whoever has it may read the batch.
    NeedsKey(Version),
}

// What the device has of the vault's key at one version. Both the key and its suite come from a version record it has
// verified (ADR 0056), never from what came with the batch.
#[derive(Clone, Copy)]
pub enum VaultKey<'k> {
    Held(VersionKey<'k>),
    // No verified record of it yet, or no key that opens.
    NotYet,
    // Its record names another suite than the log's.
    OtherSuite,
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Batch(_) => f.write_str("Batch(redacted)"),
            Self::Empty(empty) => write!(f, "Empty({empty:?})"),
            Self::NeedsKey(kv) => write!(f, "NeedsKey({kv})"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compared {
    Same,
    // This device has not come that far. Compare again when it has.
    Later,
    // From before the last mark, or too long ago to say.
    TooOld,
}

// One device's place in a log: the chain from the last mark on, and the newest key version a batch was under. Store it
// in the same write as live-text's `State`, since each is of no use at another place than the other.
#[derive(Clone, PartialEq, Eq)]
pub struct LiveChain {
    log: LiveLog,
    position: u64,
    log_kv: Version,
    // The last one is the chain at `position`, the first the one at the last mark or MAX_BEHIND batches back.
    recent: VecDeque<[u8; 32]>,
    // Joined from a snapshot under an older key, and the person hasn't decided about its text.
    undecided: bool,
}

// The first of these hashes comes from the query alone, so they aren't printed.
impl fmt::Debug for LiveChain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveChain")
            .field("position", &self.position)
            .field("log_kv", &self.log_kv)
            .field("recent", &self.recent.len())
            .field("undecided", &self.undecided)
            .finish_non_exhaustive()
    }
}

impl LiveChain {
    // For whoever makes the log. `kv` is the vault's version then, and the snapshot at 0 goes up under it.
    pub fn start(log: LiveLog, base: &str, kv: Version) -> Result<Self, KeysError> {
        let start = chain_start(&log, base)?;
        Ok(Self::at_mark(log, 0, start, kv))
    }

    // `number`, `chain` and `text` are what the snapshot says inside.
    pub fn join(snapshot: OpenedSnapshot, number: u64, chain: [u8; 32], text: &str) -> Result<Self, KeysError> {
        let undecided = snapshot.under_older_key;
        let joined = Self::join_at(snapshot.log, &snapshot.head, number, chain, text)?;
        Ok(Self { undecided, ..joined })
    }

    // Whether the text is from a snapshot under an older key and the person hasn't decided about it. Until then this
    // device seals no mark and no snapshot: the next one to join would get the text under the new key, with no warning.
    pub fn is_undecided(&self) -> bool {
        self.undecided
    }

    // The person has seen the difference to the saved query and picked a text.
    pub fn person_decided(&mut self) {
        self.undecided = false;
    }

    // `head` has to come from a snapshot that opened.
    pub(crate) fn join_at(
        log: LiveLog,
        head: &SnapshotHead,
        number: u64,
        chain: [u8; 32],
        text: &str,
    ) -> Result<Self, KeysError> {
        if number != head.number {
            return Err(KeysError::Mismatch {
                what: "a snapshot is of another number than its head says",
            });
        }
        if number == 0 && chain != chain_start(&log, text)? {
            return Err(KeysError::Forked);
        }
        Ok(Self::at_mark(log, number, chain, head.log_kv))
    }

    fn at_mark(log: LiveLog, position: u64, chain: [u8; 32], log_kv: Version) -> Self {
        Self {
            log,
            position,
            log_kv,
            recent: VecDeque::from([chain]),
            undecided: false,
        }
    }

    pub fn log(&self) -> &LiveLog {
        &self.log
    }

    pub fn position(&self) -> u64 {
        self.position
    }

    // The newest key version of a batch that opened. Nothing goes out under an older one.
    pub fn log_kv(&self) -> Version {
        self.log_kv
    }

    // For a cursor message or a snapshot at `position`.
    pub fn chain(&self) -> [u8; 32] {
        self.recent.back().copied().unwrap_or_default()
    }

    fn at(&self, number: u64) -> Option<&[u8; 32]> {
        let back = usize::try_from(self.position.checked_sub(number)?).ok()?;
        self.recent.get(self.recent.len().checked_sub(back + 1)?)
    }

    // Store what comes back in the same write as the chain and live-text's `State`. After a mark it can't be sealed
    // again.
    pub fn seal_batch(&self, key: VersionKey<'_>, head: &BatchHead, plaintext: &[u8]) -> Result<Sealed, KeysError> {
        self.seal_batch_with(key, head, plaintext, crypto::random_array()?)
    }

    pub(crate) fn seal_batch_with(
        &self,
        key: VersionKey<'_>,
        head: &BatchHead,
        plaintext: &[u8],
        nonce: [u8; NONCE_LEN],
    ) -> Result<Sealed, KeysError> {
        key.check_is_for(&self.log)?;
        check_not_below(self.log_kv, key.kv)?;
        check_head(head)?;
        if head.mark && self.undecided {
            return Err(KeysError::Session);
        }
        let seen = self.at(head.after).ok_or(KeysError::Session)?;
        let aad = batch_aad(&self.log, key.kv, head, seen)?;
        seal(&*live_key(key.key, &self.log)?, key.kv, &aad, plaintext, nonce)
    }

    // The next numbered batch, ours too. An error is the server's doing, such as a gap or a body no writer makes, and
    // leaves the chain where it was. Whatever a member can write ends in `Opened`, or it would end the log for good.
    pub fn open_batch<'k>(
        &mut self,
        key: impl FnOnce(Version) -> VaultKey<'k>,
        number: u64,
        head: &BatchHead,
        sealed: &Sealed,
    ) -> Result<Opened, KeysError> {
        if number != self.position + 1 {
            return Err(KeysError::Session);
        }
        check_head(head)?;
        check_sealed_len(&sealed.ct)?;
        let next = chain_step(&self.chain(), number, head, sealed)?;
        let opened = match self.at(head.after) {
            // Its writer was told of batches this device never got.
            None if head.after > self.position => Opened::Empty(Empty::DoesNotOpen),
            None => Opened::Empty(Empty::Behind),
            Some(_) if sealed.kv < self.log_kv => Opened::Empty(Empty::OlderKey),
            Some(seen) => match key(sealed.kv) {
                VaultKey::NotYet => return Ok(Opened::NeedsKey(sealed.kv)),
                VaultKey::OtherSuite => Opened::Empty(Empty::OtherSuite),
                VaultKey::Held(key) => {
                    key.check_opens(&self.log, sealed)?;
                    let aad = batch_aad(&self.log, sealed.kv, head, seen)?;
                    match open(&*live_key(key.key, &self.log)?, &aad, sealed) {
                        Ok(plaintext) => Opened::Batch(plaintext),
                        // Padding that is wrong inside a good seal is a member's doing too.
                        Err(KeysError::Open | KeysError::Encoding { .. }) => Opened::Empty(Empty::DoesNotOpen),
                        Err(error) => return Err(error),
                    }
                }
            },
        };
        self.position = number;
        self.recent.push_back(next);
        if matches!(opened, Opened::Batch(_)) {
            self.log_kv = sealed.kv;
        }
        // Also when it doesn't open: the server can't tell, and refuses what was written before it from then on.
        if head.mark {
            self.recent = VecDeque::from([next]);
        }
        if self.recent.len() > MAX_BEHIND + 1 {
            self.recent.pop_front();
        }
        Ok(opened)
    }

    // The text at `position`, which has to be a mark or the start of the log. Seal it before the next batch goes in. It
    // can be sent later.
    pub fn seal_snapshot(
        &self,
        key: VersionKey<'_>,
        from: Sender,
        plaintext: &[u8],
    ) -> Result<(SnapshotHead, Sealed), KeysError> {
        self.seal_snapshot_with(key, from, plaintext, crypto::random_array()?)
    }

    pub(crate) fn seal_snapshot_with(
        &self,
        key: VersionKey<'_>,
        from: Sender,
        plaintext: &[u8],
        nonce: [u8; NONCE_LEN],
    ) -> Result<(SnapshotHead, Sealed), KeysError> {
        key.check_is_for(&self.log)?;
        check_not_below(self.log_kv, key.kv)?;
        if plaintext.len() > MAX_SNAPSHOT {
            return Err(KeysError::encoding("a snapshot longer than anyone reads"));
        }
        if self.recent.len() != 1 || self.undecided {
            return Err(KeysError::Session);
        }
        let head = SnapshotHead {
            from,
            number: self.position,
            log_kv: self.log_kv,
        };
        let aad = snapshot_aad(&self.log, key.kv, &head)?;
        let sealed = seal(&*live_key(key.key, &self.log)?, key.kv, &aad, plaintext, nonce)?;
        Ok((head, sealed))
    }

    // What a cursor message says of the chain at `number`. `keys.forked` when the server told its sender another
    // history, or the sender lies.
    pub fn compare(&self, number: u64, chain: &[u8; 32]) -> Result<Compared, KeysError> {
        if number > self.position {
            return Ok(Compared::Later);
        }
        match self.at(number) {
            None => Ok(Compared::TooOld),
            Some(ours) if ours == chain => Ok(Compared::Same),
            Some(_) => Err(KeysError::Forked),
        }
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, KeysError> {
        let mut out = Vec::with_capacity(46 + 32 * self.recent.len());
        out.push(CHAIN_FORMAT);
        out.extend_from_slice(&self.log.fingerprint()?);
        out.extend_from_slice(&self.position.to_be_bytes());
        out.extend_from_slice(&self.log_kv.get().to_be_bytes());
        out.push(self.undecided.into());
        out.extend(self.recent.iter().flatten());
        Ok(out)
    }

    // `position` is that of the `State` stored with it.
    pub fn from_bytes(log: LiveLog, position: u64, bytes: &[u8]) -> Result<Self, KeysError> {
        const DAMAGED: KeysError = KeysError::Encoding {
            what: "a stored chain is damaged or in a later format",
        };
        let (format, rest) = bytes.split_first().ok_or(DAMAGED)?;
        let (fingerprint, rest) = rest.split_first_chunk::<32>().ok_or(DAMAGED)?;
        let (at, rest) = rest.split_first_chunk::<8>().ok_or(DAMAGED)?;
        let (log_kv, rest) = rest.split_first_chunk::<4>().ok_or(DAMAGED)?;
        let (undecided, rest) = rest.split_first().ok_or(DAMAGED)?;
        let (recent, []) = rest.as_chunks::<32>() else {
            return Err(DAMAGED);
        };
        let at = u64::from_be_bytes(*at);
        let kept = recent.len();
        if *format != CHAIN_FORMAT
            || *undecided > 1
            || at > MAX_NUMBER
            || kept == 0
            || kept > MAX_BEHIND + 1
            || kept as u64 > at + 1
        {
            return Err(DAMAGED);
        }
        if *fingerprint != log.fingerprint()? || at != position {
            return Err(KeysError::Mismatch {
                what: "a stored chain is of another log or another place in it",
            });
        }
        Ok(Self {
            log,
            position,
            log_kv: Version::new(u32::from_be_bytes(*log_kv))?,
            recent: recent.iter().copied().collect(),
            undecided: *undecided == 1,
        })
    }
}

fn check_head(head: &BatchHead) -> Result<(), KeysError> {
    let before = head.adopts.map_or(0, |adoption| adoption.before);
    if head.count.max(head.after).max(before) > MAX_NUMBER {
        return Err(KeysError::encoding("a number past 2^53-1"));
    }
    Ok(())
}

// A snapshot that opened, with the head that was authenticated with it. Read the plaintext, then join with it.
pub struct OpenedSnapshot {
    log: LiveLog,
    head: SnapshotHead,
    under_older_key: bool,
    plaintext: Zeroizing<Vec<u8>>,
}

impl OpenedSnapshot {
    pub fn plaintext(&self) -> &[u8] {
        &self.plaintext
    }

    // Someone who is out of the vault by now can have made it, and the log after it. Right after a key change an honest
    // one is under the older key too, so it isn't refused: show the difference to the saved query first.
    pub fn is_under_older_key(&self) -> bool {
        self.under_older_key
    }
}

impl fmt::Debug for OpenedSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedSnapshot")
            .field("head", &self.head)
            .field("under_older_key", &self.under_older_key)
            .finish_non_exhaustive()
    }
}

// `newest` is the vault's newest version this device holds.
pub fn open_snapshot(
    key: VersionKey<'_>,
    log: &LiveLog,
    newest: Version,
    head: &SnapshotHead,
    sealed: &Sealed,
) -> Result<OpenedSnapshot, KeysError> {
    log.check_is_one()?;
    check_sealed_len(&sealed.ct)?;
    check_not_below(head.log_kv, sealed.kv)?;
    if head.number > MAX_NUMBER {
        return Err(KeysError::encoding("a number past 2^53-1"));
    }
    key.check_opens(log, sealed)?;
    let plaintext = open(&*live_key(key.key, log)?, &snapshot_aad(log, sealed.kv, head)?, sealed)?;
    Ok(OpenedSnapshot {
        log: log.clone(),
        head: *head,
        under_older_key: sealed.kv < newest,
        plaintext,
    })
}

pub fn seal_presence(key: VersionKey<'_>, log: &LiveLog, from: Sender, plaintext: &[u8]) -> Result<Sealed, KeysError> {
    key.check_is_for(log)?;
    let aad = presence_aad(log, key.kv, from)?;
    let nonce = crypto::random_array()?;
    seal(&*presence_key(key.key, log)?, key.kv, &aad, plaintext, nonce)
}

// `newest` is the vault's newest version this device holds. A cursor message is in no log, so unlike a batch it can be
// refused for its key by what this device alone knows. One that is refused or does not open says nothing about the
// history: it isn't compared, and nothing stops.
pub fn open_presence(
    key: VersionKey<'_>,
    log: &LiveLog,
    newest: Version,
    from: Sender,
    sealed: &Sealed,
) -> Result<Zeroizing<Vec<u8>>, KeysError> {
    check_sealed_len(&sealed.ct)?;
    check_not_below(newest, sealed.kv)?;
    key.check_opens(log, sealed)?;
    open(
        &*presence_key(key.key, log)?,
        &presence_aad(log, sealed.kv, from)?,
        sealed,
    )
}

#[cfg(test)]
mod tests;
