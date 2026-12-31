use std::sync::LazyLock;

use live_text::limits::{FORMAT, MAX_MERGED_BYTES, MAX_SAVING, MAX_SNAPSHOT_BYTES};
use live_text::{
    Applied, Batch, Change, Delivery, Edit, Incoming, Met, Outgoing, Presence, Purpose, Session, Snapshot, State,
    UndoStep, Writer,
};
use uuid::Uuid;

use super::{
    Adoption, BatchHead, Compared, LiveChain, LiveLog, MAX_BEHIND, MAX_NUMBER, MAX_SNAPSHOT, MAX_SNAPSHOT_FIELDS,
    Opened, OpenedSnapshot, Sender, SnapshotHead, VaultKey, VersionKey, batch_aad, chain_start, chain_step, live_key,
    open_presence, open_snapshot, presence_aad, presence_key, seal, seal_presence, snapshot_aad,
};
use crate::KeysError;
use crate::body::{parse_sealed, parse_sealed_snapshot, sealed_json};
use crate::crypto;
use crate::encoding::{AccountId, KeyPurpose, LiveLogId, LiveSessionId, Origin, Scope, TeamId, Version};
use crate::envelope::Sealed;
use crate::keys::{ScopeKey, Signature};
use crate::scope_key::{KeyRef, Start, VersionRecord};

const BASE: &str = "SELECT 1";
const QUERY: &str = "6f1c2a9e-0b4d-4c8e-9a51-3d7e2b1f0c44";

fn v(value: u32) -> Version {
    Version::new(value).unwrap()
}

fn key(kv: Version) -> ScopeKey {
    ScopeKey::from_bytes([kv.get() as u8; 32])
}

fn record(vault: u128, kv: u32) -> VersionRecord {
    VersionRecord {
        key: KeyRef {
            owner: Uuid::from_u128(vault),
            purpose: KeyPurpose::Team,
            version: v(kv),
        },
        start: Start::Next,
        kid: key(v(kv)).kid().unwrap(),
        signer: AccountId(Uuid::from_u128(1)),
        signer_av: v(1),
        sig: Signature([0; 64]),
    }
}

fn sealing(kv: u32) -> VersionKey<'static> {
    static KEYS: LazyLock<Vec<ScopeKey>> = LazyLock::new(|| (1..=4).map(|kv| key(v(kv))).collect());
    VersionKey::new(&record(PLACE.vault, kv), &KEYS[kv as usize - 1]).unwrap()
}

struct Ring(Vec<ScopeKey>);

impl Ring {
    fn up_to(kv: u32) -> Self {
        Self((1..=kv).map(|kv| key(v(kv))).collect())
    }

    fn at<'k>(&'k self) -> impl FnOnce(Version) -> VaultKey<'k> {
        self.for_log(&PLACE.log())
    }

    fn for_log<'k>(&'k self, log: &LiveLog) -> impl FnOnce(Version) -> VaultKey<'k> + use<'k> {
        let log = log.clone();
        move |kv| {
            self.0.get(kv.get() as usize - 1).map_or(VaultKey::NotYet, |key| {
                VaultKey::Held(VersionKey::claimed(&log, kv, key))
            })
        }
    }
}

#[derive(Clone, Copy)]
struct Place {
    origin: &'static str,
    vault: u128,
    kind: &'static str,
    record: &'static str,
    log: u128,
    format: u32,
}

const PLACE: Place = Place {
    origin: "https://sync.example.com",
    vault: 1,
    kind: "library_query",
    record: QUERY,
    log: 2,
    format: FORMAT,
};

impl Place {
    fn log(self) -> LiveLog {
        LiveLog::new(
            &Origin::parse(self.origin).unwrap(),
            TeamId(Uuid::from_u128(self.vault)),
            self.kind,
            self.record,
            LiveLogId(Uuid::from_u128(self.log)),
            self.format,
        )
        .unwrap()
    }

    fn others() -> [Self; 6] {
        [
            Self {
                origin: "https://sync.example.org",
                ..PLACE
            },
            Self { vault: 9, ..PLACE },
            Self {
                kind: "library_folder",
                ..PLACE
            },
            Self {
                record: "0b9e4a27-5c1d-4f38-8e62-7a0d3c9b1e55",
                ..PLACE
            },
            Self { log: 9, ..PLACE },
            Self { format: 9, ..PLACE },
        ]
    }
}

fn sender(session: u128) -> Sender {
    Sender {
        account: AccountId(Uuid::from_u128(100 + session)),
        session: LiveSessionId(Uuid::from_u128(session)),
    }
}

fn other_senders() -> [Sender; 2] {
    [
        Sender {
            account: AccountId(Uuid::from_u128(9)),
            ..sender(5)
        },
        Sender {
            session: LiveSessionId(Uuid::from_u128(9)),
            ..sender(5)
        },
    ]
}

fn head(session: u128, count: u64, after: u64) -> BatchHead {
    BatchHead {
        from: sender(session),
        count,
        after,
        mark: false,
        adopts: None,
    }
}

fn adoptions() -> [Option<Adoption>; 3] {
    [("tag", 0), ("tag", 4), ("other", 0)].map(|(tag, before)| Some(Adoption::new(tag, before)))
}

fn mark(session: u128, count: u64, after: u64) -> BatchHead {
    BatchHead {
        mark: true,
        ..head(session, count, after)
    }
}

fn chain() -> LiveChain {
    LiveChain::start(PLACE.log(), BASE, v(1)).unwrap()
}

fn seal_under(chain: &LiveChain, kv: u32, head: &BatchHead) -> Sealed {
    chain.seal_batch(sealing(kv), head, b"text").unwrap()
}

fn verdict(opened: Opened) -> &'static str {
    match opened {
        Opened::Batch(plaintext) => {
            assert_eq!(plaintext.as_slice(), b"text");
            "batch"
        }
        Opened::Empty(empty) => empty.name(),
        Opened::NeedsKey(_) => "needs_key",
    }
}

fn number(chain: &mut LiveChain, kv: u32, head: &BatchHead, sealed: &Sealed) -> &'static str {
    let next = chain.position() + 1;
    let ring = Ring::up_to(kv);
    let find = ring.for_log(&chain.log);
    verdict(chain.open_batch(find, next, head, sealed).unwrap())
}

#[test]
fn a_batch_opens_only_as_it_was_sealed() {
    let mut writer = chain();
    let first = mark(4, 1, 0);
    let sealed = seal_under(&writer, 1, &first);
    assert_eq!(number(&mut writer, 1, &first, &sealed), "batch");
    let second = head(5, 7, 1);
    let sealed = seal_under(&writer, 1, &second);
    let next =
        |mut reader: LiveChain, kv: u32, head: BatchHead, sealed: &Sealed| number(&mut reader, kv, &head, sealed);
    assert_eq!(next(writer.clone(), 1, second, &sealed), "batch");

    for place in Place::others() {
        let moved = LiveChain {
            log: place.log(),
            ..writer.clone()
        };
        assert_eq!(next(moved, 1, second, &sealed), "does_not_open");
    }
    for from in other_senders() {
        assert_eq!(
            next(writer.clone(), 1, BatchHead { from, ..second }, &sealed),
            "does_not_open"
        );
    }
    assert_eq!(
        next(writer.clone(), 1, BatchHead { count: 8, ..second }, &sealed),
        "does_not_open"
    );
    assert_eq!(
        next(writer.clone(), 1, BatchHead { mark: true, ..second }, &sealed),
        "does_not_open"
    );

    for adopts in adoptions() {
        let claimed = BatchHead { adopts, ..second };
        assert_eq!(next(writer.clone(), 1, claimed, &sealed), "does_not_open");
        let adopting = seal_under(&writer, 1, &claimed);
        assert_eq!(next(writer.clone(), 1, claimed, &adopting), "batch");
        assert_eq!(next(writer.clone(), 1, second, &adopting), "does_not_open");
    }

    let mut longer = writer.clone();
    let third = head(6, 1, 1);
    let between = seal_under(&longer, 1, &third);
    assert_eq!(number(&mut longer, 1, &third, &between), "batch");
    assert_eq!(next(longer.clone(), 1, second, &sealed), "batch");
    assert_eq!(
        next(longer, 1, BatchHead { after: 2, ..second }, &sealed),
        "does_not_open"
    );

    let mut told_otherwise = writer.clone();
    told_otherwise.recent[0][0] ^= 1;
    assert_eq!(next(told_otherwise, 1, second, &sealed), "does_not_open");

    let kv = Sealed {
        kv: v(2),
        ..sealed.clone()
    };
    assert_eq!(next(writer.clone(), 2, second, &kv), "does_not_open");
    let mut nonce = sealed.clone();
    nonce.nonce[0] ^= 1;
    assert_eq!(next(writer.clone(), 1, second, &nonce), "does_not_open");
    let mut changed = sealed;
    changed.ct[0] ^= 1;
    assert_eq!(next(writer, 1, second, &changed), "does_not_open");
}

// The swaps above can fail for the key as well as for what is authenticated. These look at each alone.
#[test]
fn every_field_is_in_what_is_authenticated_and_every_place_in_the_keys() {
    let (log, seen, first) = (PLACE.log(), [7; 32], head(5, 7, 1));
    let batch = |log: &LiveLog, kv: u32, head: &BatchHead, seen: &[u8; 32]| batch_aad(log, v(kv), head, seen).unwrap();
    let at = SnapshotHead {
        from: sender(5),
        number: 3,
        log_kv: v(1),
    };
    let snapshot = |log: &LiveLog, kv: u32, head: &SnapshotHead| snapshot_aad(log, v(kv), head).unwrap();
    let presence = |log: &LiveLog, kv: u32, from: Sender| presence_aad(log, v(kv), from).unwrap();

    let mut inputs = vec![
        batch(&log, 1, &first, &seen),
        batch(&log, 2, &first, &seen),
        batch(&log, 1, &BatchHead { count: 8, ..first }, &seen),
        batch(&log, 1, &BatchHead { after: 2, ..first }, &seen),
        batch(&log, 1, &BatchHead { mark: true, ..first }, &seen),
        batch(&log, 1, &first, &[8; 32]),
        snapshot(&log, 1, &at),
        snapshot(&log, 2, &at),
        snapshot(&log, 1, &SnapshotHead { number: 4, ..at }),
        snapshot(&log, 1, &SnapshotHead { log_kv: v(2), ..at }),
        presence(&log, 1, sender(5)),
        presence(&log, 2, sender(5)),
    ];
    for from in other_senders() {
        inputs.push(batch(&log, 1, &BatchHead { from, ..first }, &seen));
        inputs.push(snapshot(&log, 1, &SnapshotHead { from, ..at }));
        inputs.push(presence(&log, 1, from));
    }
    inputs.extend(adoptions().map(|adopts| batch(&log, 1, &BatchHead { adopts, ..first }, &seen)));
    let vault_key = key(v(1));
    let mut keys = vec![
        *live_key(&vault_key, &log).unwrap(),
        *presence_key(&vault_key, &log).unwrap(),
        *live_key(&key(v(2)), &log).unwrap(),
        *presence_key(&key(v(2)), &log).unwrap(),
    ];
    let mut starts = vec![chain_start(&log, BASE).unwrap(), chain_start(&log, "SELECT 2").unwrap()];
    for place in Place::others() {
        let log = place.log();
        inputs.push(batch(&log, 1, &first, &seen));
        inputs.push(snapshot(&log, 1, &at));
        inputs.push(presence(&log, 1, sender(5)));
        keys.push(*live_key(&vault_key, &log).unwrap());
        keys.push(*presence_key(&vault_key, &log).unwrap());
        starts.push(chain_start(&log, BASE).unwrap());
    }
    let all = [inputs.len(), keys.len(), starts.len()];
    inputs.sort_unstable();
    inputs.dedup();
    keys.sort_unstable();
    keys.dedup();
    starts.sort_unstable();
    starts.dedup();
    assert_eq!([inputs.len(), keys.len(), starts.len()], all);
}

#[test]
fn every_field_is_in_the_chain() {
    let (seen, first) = ([7; 32], head(5, 7, 1));
    let body = Sealed {
        kv: v(1),
        nonce: [1; 12],
        ct: vec![2; 80],
    };
    let step = |before: &[u8; 32], number: u64, head: &BatchHead, sealed: &Sealed| {
        chain_step(before, number, head, sealed).unwrap()
    };
    let mut steps = vec![
        step(&seen, 2, &first, &body),
        step(&[8; 32], 2, &first, &body),
        step(&seen, 3, &first, &body),
        step(&seen, 2, &BatchHead { count: 8, ..first }, &body),
        step(&seen, 2, &BatchHead { after: 0, ..first }, &body),
        step(&seen, 2, &BatchHead { mark: true, ..first }, &body),
        step(
            &seen,
            2,
            &first,
            &Sealed {
                kv: v(2),
                ..body.clone()
            },
        ),
        step(
            &seen,
            2,
            &first,
            &Sealed {
                nonce: [2; 12],
                ..body.clone()
            },
        ),
        step(
            &seen,
            2,
            &first,
            &Sealed {
                ct: vec![3; 80],
                ..body.clone()
            },
        ),
    ];
    steps.extend(other_senders().map(|from| step(&seen, 2, &BatchHead { from, ..first }, &body)));
    steps.extend(adoptions().map(|adopts| step(&seen, 2, &BatchHead { adopts, ..first }, &body)));
    let all = steps.len();
    steps.sort_unstable();
    steps.dedup();
    assert_eq!(steps.len(), all);
}

#[test]
fn a_snapshot_opens_only_as_it_was_sealed() {
    let mut writer = chain();
    let first = mark(4, 1, 0);
    let sealed = seal_under(&writer, 1, &first);
    assert_eq!(number(&mut writer, 1, &first, &sealed), "batch");
    let (at, sealed) = writer.seal_snapshot(sealing(2), sender(5), b"text").unwrap();
    assert_eq!((at.number, at.log_kv), (1, v(1)));
    let open = |log: &LiveLog, kv: u32, head: SnapshotHead, sealed: &Sealed| {
        let key = key(v(kv));
        open_snapshot(VersionKey::claimed(log, sealed.kv, &key), log, v(2), &head, sealed)
            .map(|opened| opened.plaintext().to_vec())
    };
    let log = PLACE.log();
    assert_eq!(open(&log, 2, at, &sealed), Ok(b"text".to_vec()));
    let mut wrong = vec![
        open(&log, 1, at, &sealed),
        open(&log, 2, SnapshotHead { number: 2, ..at }, &sealed),
        open(&log, 2, SnapshotHead { log_kv: v(2), ..at }, &sealed),
        open(
            &log,
            2,
            at,
            &Sealed {
                kv: v(3),
                ..sealed.clone()
            },
        ),
    ];
    wrong.extend(other_senders().map(|from| open(&log, 2, SnapshotHead { from, ..at }, &sealed)));
    wrong.extend(Place::others().map(|place| open(&place.log(), 2, at, &sealed)));
    assert!(wrong.iter().all(|opened| *opened == Err(KeysError::Open)), "{wrong:?}");
    let above = SnapshotHead { log_kv: v(3), ..at };
    assert_eq!(open(&log, 2, above, &sealed).unwrap_err().code(), "keys.stale");
    let far = SnapshotHead {
        number: MAX_NUMBER + 1,
        ..at
    };
    assert_eq!(open(&log, 2, far, &sealed).unwrap_err().code(), "keys.encoding");
}

#[test]
fn a_cursor_message_opens_only_as_it_was_sealed_and_under_the_newest_key() {
    let log = PLACE.log();
    let sealed = seal_presence(sealing(2), &log, sender(5), b"text").unwrap();
    let open = |log: &LiveLog, kv: u32, newest: u32, from: Sender, sealed: &Sealed| {
        let key = key(v(kv));
        open_presence(VersionKey::claimed(log, sealed.kv, &key), log, v(newest), from, sealed).map(|text| text.to_vec())
    };
    assert_eq!(open(&log, 2, 2, sender(5), &sealed), Ok(b"text".to_vec()));
    assert_eq!(open(&log, 2, 1, sender(5), &sealed), Ok(b"text".to_vec()));
    let mut wrong = vec![
        open(&log, 1, 2, sender(5), &sealed),
        open(
            &log,
            2,
            2,
            sender(5),
            &Sealed {
                kv: v(3),
                ..sealed.clone()
            },
        ),
    ];
    wrong.extend(other_senders().map(|from| open(&log, 2, 2, from, &sealed)));
    wrong.extend(Place::others().map(|place| open(&place.log(), 2, 2, sender(5), &sealed)));
    assert!(wrong.iter().all(|opened| *opened == Err(KeysError::Open)), "{wrong:?}");
    assert_eq!(open(&log, 2, 3, sender(5), &sealed).unwrap_err().code(), "keys.stale");
}

#[test]
fn one_kind_of_message_never_opens_as_another() {
    let mut reader = chain();
    let log = PLACE.log();
    let first = head(5, 1, 0);
    let cursor = seal_presence(sealing(1), &log, sender(5), b"text").unwrap();
    let (at, snapshot) = reader.seal_snapshot(sealing(1), sender(5), b"text").unwrap();
    let batch = seal_under(&reader, 1, &first);
    for body in [&batch, &snapshot] {
        assert_eq!(
            open_presence(sealing(1), &log, v(1), sender(5), body).unwrap_err(),
            KeysError::Open
        );
    }
    for body in [&batch, &cursor] {
        assert_eq!(
            open_snapshot(sealing(1), &log, v(1), &at, body).unwrap_err(),
            KeysError::Open
        );
    }
    for body in [&cursor, &snapshot] {
        assert_eq!(number(&mut reader, 1, &first, body), "does_not_open");
    }
}

// "I have this open" has no log. Its key is no log's, and nothing else can be made there.
#[test]
fn having_a_query_open_needs_no_log() {
    let origin = Origin::parse(PLACE.origin).unwrap();
    let vault = TeamId(Uuid::from_u128(PLACE.vault));
    let none = LiveLog::none(&origin, vault, PLACE.kind, QUERY).unwrap();
    let sealed = seal_presence(sealing(1), &none, sender(5), b"open").unwrap();
    let open = |log: &LiveLog| open_presence(sealing(1), log, v(1), sender(5), &sealed);
    assert_eq!(open(&none).unwrap().as_slice(), b"open");
    assert_eq!(open(&PLACE.log()).unwrap_err(), KeysError::Open);
    assert_eq!(
        LiveChain::start(none.clone(), "", v(1)).unwrap_err().code(),
        "keys.encoding"
    );
    let at = SnapshotHead {
        from: sender(5),
        number: 3,
        log_kv: v(1),
    };
    assert_eq!(
        open_snapshot(sealing(1), &none, v(1), &at, &sealed).unwrap_err().code(),
        "keys.encoding"
    );
    let named = |id: u128, format: u32| {
        LiveLog::new(
            &origin,
            vault,
            PLACE.kind,
            QUERY,
            LiveLogId(Uuid::from_u128(id)),
            format,
        )
        .is_ok()
    };
    assert_eq!([named(1, 1), named(0, 1), named(1, 0)], [true, false, false]);
}

#[test]
fn the_key_version_never_goes_down_in_a_log() {
    let mut reader = chain();
    let old = head(5, 1, 0);
    let held_back = seal_under(&reader, 1, &old);
    let new = head(6, 1, 0);
    let sealed = seal_under(&reader, 2, &new);
    assert_eq!(number(&mut reader, 2, &new, &sealed), "batch");
    assert_eq!(number(&mut reader, 2, &old, &held_back), "older_key");
    let late = head(5, 2, 2);
    assert_eq!(
        reader.seal_batch(sealing(1), &late, b"text").unwrap_err().code(),
        "keys.stale"
    );
    let sealed = seal_under(&reader, 2, &late);
    assert_eq!(number(&mut reader, 2, &late, &sealed), "batch");
}

// Otherwise anyone could end a log by naming a version far above.
#[test]
fn only_a_batch_that_opens_moves_the_key_version() {
    let mut reader = chain();
    let made_up = Sealed {
        kv: v(3),
        nonce: [0; 12],
        ct: vec![0; 80],
    };
    assert_eq!(number(&mut reader, 3, &head(5, 1, 0), &made_up), "does_not_open");
    let next = head(6, 1, 1);
    let sealed = seal_under(&reader, 1, &next);
    assert_eq!(number(&mut reader, 3, &next, &sealed), "batch");
}

#[test]
fn a_batch_under_a_key_not_here_yet_waits() {
    let mut reader = chain();
    let first = head(5, 1, 0);
    let sealed = seal_under(&reader, 2, &first);
    let before = reader.clone();
    assert_eq!(number(&mut reader, 1, &first, &sealed), "needs_key");
    assert_eq!(reader, before);
    assert_eq!(number(&mut reader, 2, &first, &sealed), "batch");
}

#[test]
fn what_no_writer_makes_moves_nothing() {
    let mut reader = chain();
    let first = head(5, 1, 0);
    let sealed = seal_under(&reader, 1, &first);
    let before = reader.clone();
    let ring = Ring::up_to(1);
    let short = Sealed {
        ct: vec![0; 79],
        ..sealed.clone()
    };
    let far = BatchHead {
        count: MAX_NUMBER + 1,
        ..first
    };
    let tries = [
        (2, first, &sealed, "keys.session"),
        (0, first, &sealed, "keys.session"),
        (1, first, &short, "keys.encoding"),
        (1, far, &sealed, "keys.encoding"),
        (
            1,
            BatchHead {
                after: MAX_NUMBER + 1,
                ..first
            },
            &sealed,
            "keys.encoding",
        ),
    ];
    for (at, head, sealed, code) in tries {
        assert_eq!(
            reader.open_batch(ring.at(), at, &head, sealed).unwrap_err().code(),
            code
        );
    }
    let far_back = BatchHead {
        adopts: Some(Adoption::new("tag", MAX_NUMBER + 1)),
        ..first
    };
    assert_eq!(
        reader.open_batch(ring.at(), 1, &far_back, &sealed).unwrap_err().code(),
        "keys.encoding"
    );
    assert_eq!(reader, before);
    assert_eq!(
        reader.seal_batch(sealing(1), &far, b"text").unwrap_err().code(),
        "keys.encoding"
    );
    assert_eq!(
        reader.seal_batch(sealing(1), &head(5, 1, 1), b"text").unwrap_err(),
        KeysError::Session
    );
}

// The seal is good, so a member made it. An error would stop everyone at this number for good.
#[test]
fn wrong_padding_inside_a_good_seal_is_an_empty_batch() {
    let mut reader = chain();
    let first = head(5, 1, 0);
    let aad = batch_aad(&reader.log, v(1), &first, &reader.chain()).unwrap();
    let subkey = live_key(&key(v(1)), &reader.log).unwrap();
    let ct = crypto::aes_seal(&subkey, &[3; 12], &aad, &[0; 64]).unwrap();
    let sealed = Sealed {
        kv: v(1),
        nonce: [3; 12],
        ct,
    };
    assert_eq!(number(&mut reader, 1, &first, &sealed), "does_not_open");
}

#[test]
fn the_window_is_the_one_the_merge_has() {
    assert_eq!(MAX_BEHIND, live_text::limits::MAX_BEHIND);
    assert_eq!(MAX_NUMBER, live_text::limits::MAX_NUMBER);
    assert_eq!(MAX_SNAPSHOT, MAX_SNAPSHOT_BYTES);
    let mut reader = chain();
    let slow = head(5, 1, 0);
    let sealed = seal_under(&reader, 1, &slow);
    for count in 1..=MAX_BEHIND as u64 {
        let next = head(6, count, count - 1);
        let sealed = seal_under(&reader, 1, &next);
        assert_eq!(number(&mut reader, 1, &next, &sealed), "batch");
    }
    let mut later = reader.clone();
    assert_eq!(number(&mut reader, 1, &slow, &sealed), "batch");
    let next = head(6, 501, 500);
    let one_more = seal_under(&later, 1, &next);
    assert_eq!(number(&mut later, 1, &next, &one_more), "batch");
    assert_eq!(number(&mut later, 1, &slow, &sealed), "behind");
    assert_eq!(later.recent.len(), MAX_BEHIND + 1);
}

#[test]
fn a_snapshot_is_taken_at_a_mark_only() {
    let mut writer = chain();
    let take = |writer: &LiveChain, kv: u32| {
        writer
            .seal_snapshot(sealing(kv), sender(5), b"text")
            .map(|(head, _)| head)
    };
    assert_eq!(take(&writer, 1).unwrap().number, 0);
    let first = head(5, 1, 0);
    let sealed = seal_under(&writer, 1, &first);
    number(&mut writer, 1, &first, &sealed);
    assert_eq!(take(&writer, 1).unwrap_err(), KeysError::Session);
    let second = mark(5, 2, 1);
    let sealed = seal_under(&writer, 2, &second);
    number(&mut writer, 2, &second, &sealed);
    assert_eq!(take(&writer, 2).unwrap().number, 2);
    assert_eq!(take(&writer, 1).unwrap_err().code(), "keys.stale");
}

#[test]
fn a_newcomer_checks_the_snapshot_it_joins_from() {
    let at = |number: u64| SnapshotHead {
        from: sender(5),
        number,
        log_kv: v(1),
    };
    let start = chain().chain();
    let join = |head: SnapshotHead, number: u64, chain: [u8; 32], text: &str| {
        LiveChain::join_at(PLACE.log(), &head, number, chain, text)
    };
    assert_eq!(join(at(0), 0, start, BASE), Ok(chain()));
    assert_eq!(join(at(0), 0, start, "SELECT 2").unwrap_err(), KeysError::Forked);
    assert_eq!(join(at(0), 0, [1; 32], BASE).unwrap_err(), KeysError::Forked);
    assert_eq!(join(at(3), 4, [1; 32], BASE).unwrap_err().code(), "keys.mismatch");
    let joined = join(at(3), 3, [1; 32], BASE).unwrap();
    assert_eq!((joined.position(), joined.chain()), (3, [1; 32]));
}

#[test]
fn a_cursor_message_shows_two_histories() {
    let (mut one, mut two) = (chain(), chain());
    for (chain, session) in [(&mut one, 5), (&mut two, 6)] {
        let first = head(session, 1, 0);
        let sealed = seal_under(chain, 1, &first);
        assert_eq!(number(chain, 1, &first, &sealed), "batch");
    }
    assert_eq!(one.compare(1, &one.chain()), Ok(Compared::Same));
    assert_eq!(one.compare(1, &two.chain()), Err(KeysError::Forked));
    assert_eq!(one.compare(2, &two.chain()), Ok(Compared::Later));
    // The next batch of either counts as empty for the other, and the two never agree again.
    let second = head(5, 2, 1);
    let sealed = seal_under(&one, 1, &second);
    assert_eq!(number(&mut one, 1, &second, &sealed), "batch");
    assert_eq!(number(&mut two, 1, &second, &sealed), "does_not_open");
    assert_eq!(two.compare(2, &one.chain()), Err(KeysError::Forked));
    assert_eq!(two.compare(0, &one.recent[0]), Ok(Compared::Same));

    let third = mark(5, 3, 2);
    let sealed = seal_under(&one, 1, &third);
    assert_eq!(number(&mut one, 1, &third, &sealed), "batch");
    assert_eq!(one.compare(2, &two.chain()), Ok(Compared::TooOld));
}

#[test]
fn a_batch_that_has_seen_more_than_there_is_does_not_open() {
    let mut writer = chain();
    let mut reader = writer.clone();
    let first = head(5, 1, 0);
    let sealed = seal_under(&writer, 1, &first);
    number(&mut writer, 1, &first, &sealed);
    let second = head(5, 2, 1);
    let sealed = seal_under(&writer, 1, &second);
    assert_eq!(number(&mut reader, 1, &second, &sealed), "does_not_open");
}

// The batch under a key version of another suite. Its record says so, not the server.
#[test]
fn a_key_version_of_another_suite_is_not_for_this_log() {
    let mut reader = chain();
    let first = head(5, 1, 0);
    let sealed = seal_under(&reader, 2, &first);
    let opened = reader.open_batch(|_| VaultKey::OtherSuite, 1, &first, &sealed).unwrap();
    assert_eq!(verdict(opened), "other_suite");
    assert_eq!((reader.position(), reader.log_kv), (1, v(1)));
    let next = head(5, 2, 1);
    let sealed = seal_under(&reader, 1, &next);
    assert_eq!(number(&mut reader, 1, &next, &sealed), "batch");
}

// Whoever seals a mark can tell the server it is none. Everyone has to end up with the same text all the same.
#[test]
fn a_mark_that_is_one_only_inside_or_only_outside_is_empty() {
    let ring = Ring::up_to(1);
    let (mut one, mut two) = (Device::new(5), Device::new(6));
    let slow = two.write(1, 0, "b");
    for (inside, outside) in [(true, false), (false, true)] {
        let at = one.chain.position();
        let head = BatchHead {
            mark: outside,
            ..head(9, at + 1, at)
        };
        let body: &[u8] = if inside {
            br#"{"v":1,"c":[],"mark":true}"#
        } else {
            br#"{"v":1,"c":[[0,0,"z"]]}"#
        };
        let batch = (head, one.chain.seal_batch(sealing(1), &head, body).unwrap());
        for device in [&mut one, &mut two] {
            assert!(!device.read(&ring, &batch));
            assert_eq!(device.text.snapshot_text(true).is_some(), outside);
        }
    }
    for device in [&mut one, &mut two] {
        assert!(!device.read(&ring, &slow));
        assert_eq!(device.text.state().text, BASE);
    }
    assert_eq!(one.chain, two.chain);
}

// A batch can call itself an adoption and bring in something else. It counts as what it is, and since the saved text's
// hash did not come with it, the text can still be brought in.
#[test]
fn an_adoption_counts_as_its_content_says() {
    let ring = Ring::up_to(1);
    let saved = "-- saved\nSELECT 1";
    let hash = sha256(saved.as_bytes());
    let bodies = [
        (r#"{"v":1,"c":[[0,0,"z"]]}"#, false),
        (
            r#"{"v":1,"c":[],"saving":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#,
            false,
        ),
        (r#"{"v":1,"c":[],"mark":true}"#, true),
    ];
    for (body, mark) in bodies {
        let (mut one, mut two) = (Device::new(5), Device::new(6));
        let claimed = BatchHead {
            mark,
            adopts: Some(Adoption::new("tag", 0)),
            ..head(9, 1, 0)
        };
        let sealed = one.chain.seal_batch(sealing(1), &claimed, body.as_bytes()).unwrap();
        for device in [&mut one, &mut two] {
            let applied = device.take(&ring, &(claimed, sealed.clone()));
            assert!(applied.counted, "{body}");
            assert_ne!(applied.saving, Some(hash), "{body}");
            assert_eq!(device.text.snapshot_text(true).is_some(), mark);
        }
        let now = one.text.state().text;
        let change = Change::between(&now, saved).unwrap();
        let presence = two.text.presence(two.chain.chain()).unwrap();
        assert_eq!(one.text.meet(Writer(6), presence), Ok(Met::Same));
        let outgoing = one.text.adopt(&change, hash, 1).unwrap().unwrap();
        let (retry, _) = one.seal(1, &outgoing);
        let retry = BatchHead {
            adopts: Some(Adoption::new("tag", 1)),
            ..retry
        };
        let body = outgoing.batch.write();
        let sealed = one.chain.seal_batch(sealing(1), &retry, body.as_bytes()).unwrap();
        for device in [&mut one, &mut two] {
            let applied = device.take(&ring, &(retry, sealed.clone()));
            assert_eq!((applied.counted, applied.saving), (true, Some(hash)));
            assert_eq!(device.text.text(), saved);
        }
    }
}

// The server moves its window at each mark it numbers, and can't tell noise from a good one.
#[test]
fn a_mark_that_does_not_open_moves_the_window() {
    let ring = Ring::up_to(3);
    let (mut one, mut two) = (Device::new(5), Device::new(6));
    let slow = two.write(1, 0, "b");
    let noise = Sealed {
        kv: v(3),
        nonce: [0; 12],
        ct: vec![0; 80],
    };
    for device in [&mut one, &mut two] {
        assert!(!device.read(&ring, &(mark(9, 1, 0), noise.clone())));
        assert_eq!(device.chain.recent.len(), 1);
    }
    let (head, sealed) = one.snapshot(1);
    assert_eq!((head.number, head.log_kv), (1, v(1)));
    let mut late = Device::join(7, &head, &sealed, &ring);
    let next = one.write(1, 0, "a");
    for device in [&mut one, &mut two, &mut late] {
        assert!(!device.read(&ring, &slow));
        assert!(device.read(&ring, &next));
        assert_eq!(device.text.state().text, "aSELECT 1");
    }
    assert_eq!(one.chain, two.chain);
    assert_eq!(one.chain, late.chain);
}

#[test]
fn a_stored_chain_goes_on_where_it_was() {
    let mut writer = chain();
    let bytes = |chain: &LiveChain| LiveChain::from_bytes(PLACE.log(), chain.position(), &chain.to_bytes().unwrap());
    assert_eq!(bytes(&writer), Ok(writer.clone()));
    for count in 1..=3 {
        let next = head(5, count, count - 1);
        let sealed = seal_under(&writer, 2, &next);
        number(&mut writer, 2, &next, &sealed);
        assert_eq!(bytes(&writer), Ok(writer.clone()));
    }
    let good = writer.to_bytes().unwrap();
    assert_eq!(good.len(), 46 + 4 * 32);
    let read = |position: u64, bytes: &[u8]| LiveChain::from_bytes(PLACE.log(), position, bytes);
    let changed = |at: usize, value: u8| {
        let mut bytes = good.clone();
        bytes[at] = value;
        read(u64::from_be_bytes(*bytes[33..].first_chunk().unwrap()), &bytes).is_ok()
    };
    assert_eq!(
        [changed(0, 1), changed(0, 2), changed(33, 1)],
        [true, false, false],
        "a format, a number"
    );
    assert_eq!(
        [changed(40, 3), changed(40, 2)],
        [true, false],
        "more hashes than numbers"
    );
    assert_eq!([changed(44, 1), changed(44, 0)], [true, false], "a version");
    assert_eq!([changed(45, 1), changed(45, 2)], [true, false], "undecided or not");
    let mut long = good.clone();
    long[39] = 9;
    let far = (9 << 8) + 3;
    long.resize(46 + 32 * (MAX_BEHIND + 1), 0);
    assert!(read(far, &long).is_ok());
    long.resize(46 + 32 * (MAX_BEHIND + 2), 0);
    assert!(read(far, &long).is_err());
    for cut in 0..good.len() {
        let kept = read(3, &good[..cut]);
        assert_eq!(kept.is_ok(), cut > 46 && (cut - 46).is_multiple_of(32), "{cut} bytes");
    }
    for position in [2, 4] {
        assert_eq!(read(position, &good).unwrap_err().code(), "keys.mismatch");
    }
    for place in Place::others() {
        let moved = LiveChain::from_bytes(place.log(), 3, &good);
        assert_eq!(moved.unwrap_err().code(), "keys.mismatch");
    }
}

// The server of these tests: it numbers what it is given and shows the same log to everyone.
type Numbered = (BatchHead, Sealed);

struct Device {
    chain: LiveChain,
    text: Session,
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    crypto::sha256(bytes)
}

impl Device {
    fn new(session: u128) -> Self {
        Self {
            chain: chain(),
            text: Session::join(Writer(session), sha256, FORMAT, 0, BASE).unwrap(),
        }
    }

    fn join(session: u128, head: &SnapshotHead, sealed: &Sealed, ring: &Ring) -> Self {
        let vault_key = VersionKey::claimed(&PLACE.log(), sealed.kv, &ring.0[sealed.kv.get() as usize - 1]);
        let newest = v(ring.0.len() as u32);
        let opened = open_snapshot(vault_key, &PLACE.log(), newest, head, sealed).unwrap();
        let mut joined = Self::join_from(session, opened);
        joined.chain.person_decided();
        joined
    }

    fn join_from(session: u128, opened: OpenedSnapshot) -> Self {
        let snapshot = Snapshot::read(opened.plaintext()).unwrap();
        let chain = LiveChain::join(opened, snapshot.at, snapshot.chain, &snapshot.text).unwrap();
        let text = Session::join(Writer(session), sha256, FORMAT, snapshot.at, &snapshot.text).unwrap();
        Self { chain, text }
    }

    fn me(&self) -> u128 {
        self.text.state().me.0
    }

    fn seal(&self, kv: u32, outgoing: &Outgoing) -> Numbered {
        let head = BatchHead {
            from: sender(self.me()),
            count: outgoing.count,
            after: outgoing.after,
            mark: outgoing.batch.mark,
            adopts: None,
        };
        let plaintext = outgoing.batch.write();
        (
            head,
            self.chain.seal_batch(sealing(kv), &head, plaintext.as_bytes()).unwrap(),
        )
    }

    fn write(&mut self, kv: u32, at: u32, text: &str) -> Numbered {
        self.text.edited(&[Edit::new(at, 0, text)], &[], UndoStep::New).unwrap();
        let outgoing = self.text.send(Purpose::Typing).unwrap().unwrap();
        self.seal(kv, &outgoing)
    }

    fn mark(&mut self, kv: u32) -> Numbered {
        let outgoing = self.text.send(Purpose::Mark).unwrap().unwrap();
        self.seal(kv, &outgoing)
    }

    // Whether it counted.
    fn read(&mut self, ring: &Ring, numbered: &Numbered) -> bool {
        self.take(ring, numbered).counted
    }

    fn take(&mut self, ring: &Ring, (head, sealed): &Numbered) -> Applied {
        let number = self.chain.position() + 1;
        let batch = match self.chain.open_batch(ring.at(), number, head, sealed).unwrap() {
            Opened::Batch(plaintext) => Batch::read(&plaintext).ok(),
            Opened::Empty(_) => None,
            Opened::NeedsKey(kv) => panic!("no key at {kv}"),
        };
        let incoming = Incoming {
            from: Writer(head.from.session.0.as_u128()),
            count: head.count,
            after: head.after,
            mark: head.mark,
            batch,
        };
        self.text.receive(number, incoming).unwrap()
    }

    fn snapshot(&self, kv: u32) -> (SnapshotHead, Sealed) {
        let snapshot = Snapshot {
            at: self.chain.position(),
            chain: self.chain.chain(),
            text: self.text.snapshot_text(true).unwrap(),
            saving: Vec::new(),
        };
        self.chain
            .seal_snapshot(sealing(kv), sender(self.me()), snapshot.write().as_bytes())
            .unwrap()
    }
}

// The number is not sealed in, since its writer can't know it. So a replayed batch opens, and the merge counts it as
// empty: it would pass a batch of its own session.
#[test]
fn a_replayed_batch_changes_nothing() {
    let ring = Ring::up_to(1);
    let (mut one, mut two) = (Device::new(5), Device::new(6));
    let first = one.write(1, 0, "a");
    let second = two.write(1, 8, "b");
    for device in [&mut one, &mut two] {
        assert!(device.read(&ring, &first));
        assert!(device.read(&ring, &second));
        let before = device.text.text();
        for replayed in [&first, &second, &first] {
            assert!(!device.read(&ring, replayed));
        }
        assert_eq!(device.text.text(), before);
    }
    assert_eq!(one.text.text(), two.text.text());
    assert_eq!(one.chain, two.chain);
    let cut = one.mark(1);
    for device in [&mut one, &mut two] {
        assert!(device.read(&ring, &cut));
    }
    let (head, sealed) = one.snapshot(1);
    let mut late = Device::join(7, &head, &sealed, &ring);
    for device in [&mut one, &mut two, &mut late] {
        assert!(!device.read(&ring, &first));
        assert_eq!(device.text.text(), "aSELECT 1b");
    }
}

// A newcomer can't open what was written before its mark. If the others could, a batch from before it under a newer
// key would raise the version for them alone, and they would refuse what the newcomer takes.
#[test]
fn a_newcomer_and_the_others_reach_the_same_verdicts() {
    let ring = Ring::up_to(3);
    let (mut one, mut two) = (Device::new(5), Device::new(6));
    let first = one.write(1, 0, "a");
    for device in [&mut one, &mut two] {
        assert!(device.read(&ring, &first));
    }
    let slow = two.write(3, 0, "never");
    let cut = one.mark(2);
    for device in [&mut one, &mut two] {
        assert!(device.read(&ring, &cut));
    }
    let (head, sealed) = one.snapshot(3);
    assert_eq!((head.number, head.log_kv, sealed.kv), (2, v(2), v(3)));
    let mut late = Device::join(7, &head, &sealed, &ring);

    let after = one.write(2, 0, "b");
    let under_the_old_key = {
        let mut stopped = Device::new(8);
        stopped.chain = LiveChain {
            log_kv: v(1),
            ..late.chain.clone()
        };
        stopped.text = Session::join(Writer(8), sha256, FORMAT, 2, "aSELECT 1").unwrap();
        stopped.write(1, 0, "old")
    };
    for device in [&mut one, &mut two, &mut late] {
        assert!(!device.read(&ring, &slow));
        assert!(!device.read(&ring, &under_the_old_key));
        assert!(device.read(&ring, &after));
        assert_eq!(device.text.state().text, "baSELECT 1");
        assert_eq!(device.chain.log_kv, v(2));
    }
    assert_eq!(one.chain, late.chain);
    assert_eq!(one.chain, two.chain);
}

// What a server can do with batches of two honest people, a member who writes nonsense among them. Everyone who was
// told one history has one text, newcomers too.
#[test]
fn everyone_with_one_chain_has_one_text() {
    let ring = Ring::up_to(4);
    let mut state = 88_172_645_463_325_252_u64;
    let mut below = move |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    let mut empties = 0;
    for run in 0..60_u128 {
        let mut devices = vec![Device::new(5), Device::new(6)];
        let mut log: Vec<Numbered> = Vec::new();
        let mut late: Vec<Numbered> = Vec::new();
        let mut kv = 1;
        for step in 0..60_u128 {
            if below(12) == 0 && kv < 4 {
                kv += 1;
            }
            let index = below(devices.len());
            let device = &mut devices[index];
            let sent = match below(10) {
                0 => log.get(below(log.len() + 1)).cloned(),
                1 => log.get(below(log.len() + 1)).cloned().map(|(mut head, mut sealed)| {
                    match below(5) {
                        0 => head.after = below(log.len() + 1) as u64,
                        1 => head.from = sender(below(9) as u128),
                        2 => head.mark = !head.mark,
                        3 => sealed.kv = v(1 + below(4) as u32),
                        _ => sealed.ct[0] ^= 1,
                    }
                    (head, sealed)
                }),
                2 => match device.text.send(Purpose::Mark) {
                    Ok(Some(outgoing)) => Some(device.seal(kv, &outgoing)),
                    _ => None,
                },
                _ => {
                    device.text.edited(&[Edit::new(0, 0, "x")], &[], UndoStep::New).unwrap();
                    match device.text.send(Purpose::Typing) {
                        Ok(Some(outgoing)) => Some(device.seal(kv, &outgoing)),
                        Ok(None) => None,
                        Err(_) => {
                            device.text.resume();
                            None
                        }
                    }
                }
            };
            late.extend(sent);
            if late.is_empty() || below(3) == 0 {
                continue;
            }
            let batch = late.remove(below(late.len()));
            let counted: Vec<bool> = devices.iter_mut().map(|device| device.read(&ring, &batch)).collect();
            assert!(
                counted.iter().all(|one| *one == counted[0]),
                "run {run}, step {step}: {counted:?}"
            );
            empties += usize::from(!counted[0]);
            log.push(batch.clone());
            if batch.0.mark && devices.len() < 12 && devices[0].text.snapshot_text(true).is_some() {
                let (head, sealed) = devices[0].snapshot(kv);
                devices.push(Device::join(1000 + step, &head, &sealed, &ring));
            }
        }
        let first = &devices[0];
        for device in &devices {
            assert_eq!(device.chain, first.chain, "run {run}");
            assert_eq!(device.text.state().text, first.text.state().text, "run {run}");
        }
    }
    assert!(empties > 200, "{empties} empty batches");
}

#[test]
fn a_cursor_of_the_merge_goes_through() {
    let ring = Ring::up_to(1);
    let (mut one, mut two) = (Device::new(5), Device::new(6));
    let first = one.write(1, 0, "a");
    for device in [&mut one, &mut two] {
        assert!(device.read(&ring, &first));
    }
    let presence = one.text.presence(one.chain.chain()).unwrap();
    let sealed = seal_presence(sealing(1), &PLACE.log(), sender(5), presence.write().as_bytes()).unwrap();
    let opened = open_presence(sealing(1), &PLACE.log(), v(1), sender(5), &sealed).unwrap();
    let read = Presence::read(&opened).unwrap();
    assert_eq!(two.chain.compare(read.at, &read.chain), Ok(Compared::Same));
    assert_eq!(two.text.meet(Writer(5), read), Ok(Met::Same));
}

#[test]
fn debug_never_prints_a_plaintext() {
    let mut reader = chain();
    let first = head(5, 1, 0);
    let sealed = seal_under(&reader, 1, &first);
    let ring = Ring::up_to(1);
    let (at, snapshot) = reader.seal_snapshot(sealing(1), sender(5), b"SECRET").unwrap();
    let opened = reader.open_batch(ring.at(), 1, &first, &sealed).unwrap();
    assert_eq!(format!("{opened:?}"), "Batch(redacted)");
    let opened = open_snapshot(sealing(1), &PLACE.log(), v(1), &at, &snapshot).unwrap();
    let printed = format!("{opened:?}");
    assert!(
        !printed.contains("SECRET") && !printed.contains("83, 69, 67"),
        "{printed}"
    );
    let printed = format!("{:?}", chain());
    assert!(!printed.contains(&format!("{:?}", chain().chain())[1..30]), "{printed}");
}

// A pair that doesn't belong together would seal a batch that is empty for everyone.
#[test]
fn a_key_seals_only_under_its_own_version_and_in_its_own_vault() {
    let (one, two) = (key(v(1)), key(v(2)));
    assert_eq!(
        VersionKey::new(&record(PLACE.vault, 2), &one).unwrap_err(),
        KeysError::Kid
    );
    let elsewhere = VersionKey::new(&record(9, 2), &two).unwrap();
    let own = VersionKey::new(&record(PLACE.vault, 2), &two).unwrap();
    let chain = chain();
    let tries = |key: VersionKey<'_>| {
        [
            chain.seal_batch(key, &head(5, 1, 0), b"text").map(|sealed| sealed.kv),
            chain
                .seal_snapshot(key, sender(5), b"text")
                .map(|(_, sealed)| sealed.kv),
            seal_presence(key, chain.log(), sender(5), b"text").map(|sealed| sealed.kv),
        ]
    };
    assert_eq!(tries(own), [Ok(v(2)), Ok(v(2)), Ok(v(2))]);
    for refused in tries(elsewhere) {
        assert_eq!(refused.unwrap_err().code(), "keys.mismatch");
    }

    // Opened with the wrong pair, a batch would be empty for this device alone.
    let first = head(5, 1, 0);
    let batch = chain.seal_batch(own, &first, b"text").unwrap();
    let (at, snapshot) = chain.seal_snapshot(own, sender(5), b"text").unwrap();
    let cursor = seal_presence(own, chain.log(), sender(5), b"text").unwrap();
    let opens = |key: VersionKey<'_>| {
        let mut reader = chain.clone();
        let codes = [
            reader
                .open_batch(|_| VaultKey::Held(key), 1, &first, &batch)
                .map(|_| ()),
            open_snapshot(key, chain.log(), v(2), &at, &snapshot).map(|_| ()),
            open_presence(key, chain.log(), v(2), sender(5), &cursor).map(|_| ()),
        ]
        .map(|opened| opened.map_err(|error| error.code()));
        (codes, reader.position())
    };
    assert_eq!(opens(own), ([Ok(()); 3], 1));
    for wrong in [elsewhere, sealing(1)] {
        assert_eq!(opens(wrong), ([Err("keys.mismatch"); 3], 0));
    }
}

// Someone out of the vault can make up a log under the key they had. Right after a key change an honest snapshot is
// under that key too, so it opens and says so.
#[test]
fn a_snapshot_under_an_older_key_opens_and_says_so() {
    let made_up = Device::new(5);
    let (head, sealed) = made_up.snapshot(1);
    let open = |newest: u32| open_snapshot(sealing(1), &PLACE.log(), v(newest), &head, &sealed).unwrap();
    assert!(!open(1).is_under_older_key());
    let opened = open(2);
    assert!(opened.is_under_older_key());
    let mut joined = Device::join_from(7, opened);
    let first = joined.write(2, 0, "a");
    assert!(joined.read(&Ring::up_to(2), &first));
}

// Its snapshot under the new key would take the warning away for whoever joins next.
#[test]
fn a_device_that_was_warned_hands_nothing_on_before_the_person_decides() {
    let (head, sealed) = Device::new(5).snapshot(1);
    let open = |newest: u32| open_snapshot(sealing(1), &PLACE.log(), v(newest), &head, &sealed).unwrap();
    assert!(!Device::join_from(7, open(1)).chain.is_undecided());
    let joined = Device::join_from(7, open(2)).chain;
    let mut stored = LiveChain::from_bytes(PLACE.log(), 0, &joined.to_bytes().unwrap()).unwrap();
    let edit = BatchHead {
        mark: false,
        ..mark(7, 1, 0)
    };
    let tries = |chain: &LiveChain| {
        [
            chain.seal_snapshot(sealing(2), sender(7), b"text").map(|_| ()),
            chain.seal_batch(sealing(2), &mark(7, 1, 0), b"text").map(|_| ()),
            chain.seal_batch(sealing(2), &edit, b"text").map(|_| ()),
        ]
    };
    for chain in [&joined, &stored] {
        assert!(chain.is_undecided());
        assert_eq!(tries(chain), [Err(KeysError::Session), Err(KeysError::Session), Ok(())]);
    }
    stored.person_decided();
    assert_eq!(tries(&stored), [Ok(()), Ok(()), Ok(())]);
}

// Each control character takes six bytes in the JSON, and base64 adds a third.
#[test]
fn the_largest_snapshot_goes_through() {
    let snapshot = Snapshot {
        at: 0,
        chain: chain().chain(),
        text: "\u{1}".repeat(MAX_MERGED_BYTES),
        saving: vec![[255; 32]; MAX_SAVING],
    };
    let plaintext = snapshot.write();
    assert!(plaintext.len() <= MAX_SNAPSHOT, "{}", plaintext.len());
    let open = |plaintext: &[u8]| {
        let (head, sealed) = chain().seal_snapshot(sealing(1), sender(5), plaintext)?;
        let fields = sealed_json(&sealed);
        assert_eq!(parse_sealed(fields.as_bytes()).unwrap_err().code(), "keys.encoding");
        let read = parse_sealed_snapshot(fields.as_bytes())?;
        open_snapshot(sealing(1), &PLACE.log(), v(1), &head, &read)
    };
    let opened = open(plaintext.as_bytes()).unwrap();
    assert_eq!(Snapshot::read(opened.plaintext()), Ok(snapshot));
    assert!(open(&vec![b'a'; MAX_SNAPSHOT]).is_ok());
    assert_eq!(open(&vec![b'a'; MAX_SNAPSHOT + 1]).unwrap_err().code(), "keys.encoding");
    let long = " ".repeat(MAX_SNAPSHOT_FIELDS + 1);
    assert_eq!(
        parse_sealed_snapshot(long.as_bytes()).unwrap_err(),
        KeysError::encoding("JSON longer than its limit")
    );
}

// The server gives two people different histories that end in one text, and shows a cursor message ahead of its batch.
#[test]
fn a_cursor_message_that_waited_still_has_its_chain_compared() {
    let ring = Ring::up_to(1);
    let (mut one, mut two) = (Device::new(5), Device::new(6));
    let (first, second) = (one.write(1, 0, "a"), Device::new(9).write(1, 0, "a"));
    assert!(one.read(&ring, &first));
    let presence = one.text.presence(one.chain.chain()).unwrap();
    assert_eq!(two.chain.compare(presence.at, &presence.chain), Ok(Compared::Later));
    assert_eq!(two.text.meet(Writer(5), presence.clone()), Ok(Met::NotCompared));
    let applied = two.take(&ring, &second);
    assert_eq!(one.text.text(), two.text.text());
    assert_eq!(applied.due, [(Writer(5), presence.clone())]);
    assert!(!two.text.matched());
    assert_eq!(two.chain.compare(presence.at, &presence.chain), Err(KeysError::Forked));
    two.text.forked(Writer(5));
    assert_eq!(two.text.delivery(), Delivery::Split);
    assert_eq!(two.text.snapshot_text(true), None);
    let state = State::read(&two.text.state().write()).unwrap();
    assert_eq!(Session::restore(state, sha256).unwrap().split_by(), Some(Writer(5)));
}

// The server holds each message back until its reader has passed a later mark. Neither side ever sees the difference.
#[test]
fn messages_held_back_past_a_mark_are_never_compared() {
    let ring = Ring::up_to(1);
    let (mut one, mut two) = (Device::new(5), Device::new(6));
    let (first, second) = (one.write(1, 0, "a"), two.write(1, 0, "b"));
    assert!(one.read(&ring, &first));
    assert!(two.read(&ring, &second));
    let presence = one.text.presence(one.chain.chain()).unwrap();
    let cut = two.mark(1);
    assert!(two.read(&ring, &cut));
    assert_eq!(two.chain.compare(presence.at, &presence.chain), Ok(Compared::TooOld));
    assert_eq!(two.text.meet(Writer(5), presence), Ok(Met::NotCompared));
    assert_eq!((two.text.compared_at(Writer(5)), two.text.matched()), (None, false));
}

#[test]
fn a_vault_is_a_team_scope_with_its_own_id() {
    let aad = presence_aad(&PLACE.log(), v(1), sender(5)).unwrap();
    let scope = Scope::Team(TeamId(Uuid::from_u128(1))).bytes();
    assert!(aad.windows(scope.len()).any(|part| part == scope));
    let sealed = seal(&[1; 32], v(1), &aad, b"text", [0; 12]).unwrap();
    assert_eq!(sealed.ct.len(), 64 + 16);
}
