use std::collections::BTreeMap;

use live_text::Edit;
use tablepro_keys::encoding::{KeyPurpose, LiveSessionId, TeamId};
use tablepro_keys::keys::{ScopeKey, Signature};
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};
use uuid::Uuid;

use super::*;
use crate::api::key_flows::VaultKeyAt;

const TEXT: &str = "SELECT 1";
const HOUR: Millis = 3_600_000;

fn no_dice(_: Millis) -> Millis {
    0
}

fn most(below: Millis) -> Millis {
    below - 1
}

fn origin() -> Origin {
    Origin::parse("https://api.tablepro.app").unwrap()
}

fn query() -> QueryPlace {
    QueryPlace {
        vault: TeamId(Uuid::from_u128(1)),
        record_id: "a query".to_owned(),
    }
}

fn name() -> LogName {
    LogName {
        epoch: EpochId(Uuid::from_u128(2)),
        log: LiveLogId(Uuid::from_u128(3)),
        format: 1,
    }
}

fn person(id: u128) -> Sender {
    Sender {
        account: AccountId(Uuid::from_u128(id)),
        session: LiveSessionId(Uuid::from_u128(100 + id)),
    }
}

fn v(version: u32) -> Version {
    Version::new(version).unwrap()
}

// What the server keeps of one log, and how it answers.
struct Server {
    keys: BTreeMap<Version, ScopeKey>,
    log: Vec<Numbered>,
    snapshots: Vec<(SnapshotHead, Sealed)>,
    cursors: Vec<(Sender, Sealed)>,
    last_mark: u64,
    // The last batch that adopted each saved version.
    adopted: BTreeMap<String, u64>,
    now: Millis,
}

impl Server {
    fn new() -> Self {
        let mut server = Self {
            keys: BTreeMap::new(),
            log: Vec::new(),
            snapshots: Vec::new(),
            cursors: Vec::new(),
            last_mark: 0,
            adopted: BTreeMap::new(),
            now: 0,
        };
        server.new_key(1);
        server
    }

    fn new_key(&mut self, version: u32) {
        self.keys.insert(v(version), ScopeKey::generate().unwrap());
    }

    fn key(&self, version: Version) -> HeldVaultKey {
        let key = self.keys[&version].clone();
        let record = VersionRecord {
            key: KeyRef {
                owner: query().vault.0,
                purpose: KeyPurpose::Team,
                version,
            },
            start: Start::Next,
            kid: key.kid().unwrap(),
            signer: AccountId(Uuid::from_u128(1)),
            signer_av: v(1),
            sig: Signature([0; 64]),
        };
        HeldVaultKey { record, key }
    }

    fn newest(&self) -> Version {
        *self.keys.keys().last().unwrap()
    }

    fn starts(&self, id: u128) -> LiveSession {
        LiveSession::start(&origin(), &query(), name(), person(id), TEXT, &[], v(1), no_dice).unwrap()
    }

    fn joins(&self, id: u128) -> LiveSession {
        self.joins_with(id, no_dice)
    }

    fn joins_with(&self, id: u128, dice: Dice) -> LiveSession {
        let (head, sealed) = self.snapshots.last().unwrap();
        let key = self.key(sealed.kv);
        LiveSession::join(
            &origin(),
            &query(),
            name(),
            person(id),
            head,
            sealed,
            &key,
            self.newest(),
            dice,
        )
        .unwrap()
    }

    fn restores(&self, id: u128, draft: &Draft) -> LiveSession {
        let account = person(id).account;
        LiveSession::restore(&origin(), &query(), account, draft, self.newest(), no_dice).unwrap()
    }

    fn numbers(&mut self, session: &mut LiveSession, head: BatchHead, sent: SentBatch) {
        let known = self
            .log
            .iter()
            .any(|batch| batch.head.from == head.from && batch.head.count == head.count);
        let adopted = sent.adopts.as_ref().map(|(tag, before)| {
            let last = self.adopted.get(tag).copied().unwrap_or(0);
            (tag.clone(), *before, last)
        });
        if known {
            session.numbered(head.count);
        } else if let Some((_, _, number)) = adopted.as_ref().filter(|(_, before, last)| before != last) {
            session.refused(self.now, head.count, Refused::Adopted { number: *number });
        } else if head.after < self.last_mark {
            session.refused(self.now, head.count, Refused::Behind { from: self.last_mark });
        } else {
            let number = self.log.len() as u64 + 1;
            if head.mark {
                self.last_mark = number;
            }
            if let Some((tag, ..)) = adopted {
                self.adopted.insert(tag, number);
            }
            self.log.push(Numbered {
                number,
                head,
                sealed: sent.sealed,
            });
            session.numbered(head.count);
        }
    }

    // Everything of theirs that is due goes out, as a runner that reaches the server would do it.
    fn sends(&mut self, session: &mut LiveSession) -> Vec<Due> {
        let mut done = Vec::new();
        while let Some(due) = session.due(self.now) {
            done.push(due);
            assert!(done.len() < 20, "{done:?}");
            if due == Due::Store {
                session.stored();
            } else if due == Due::Again {
                let (head, sent) = session.take_again().unwrap();
                self.numbers(session, head, sent);
            } else {
                match session.take(self.now, &self.key(self.newest())).unwrap() {
                    Some(Out::Batch(head, sent)) => self.numbers(session, head, sent),
                    Some(Out::Cursor { sealed, .. }) => self.cursors.push((session.me, sealed)),
                    Some(Out::Snapshot(head, sealed)) => {
                        if self.snapshots.iter().all(|(kept, _)| kept.number != head.number) {
                            self.snapshots.push((head, sealed));
                        }
                        session.snapshot_there(head.number);
                    }
                    None => {}
                }
            }
        }
        done
    }

    fn shows(&self, session: &mut LiveSession) {
        let newest = session.newest();
        while let Some(batch) = self.log.get(session.text().position() as usize) {
            let key = VaultKeyAt::Held(self.key(batch.sealed.kv));
            match session.receive(self.now, batch, &key).unwrap() {
                Received::Taken { .. } => {}
                other => panic!("{other:?}"),
            }
        }
        session.read_to_end(self.now, self.log.len() as u64, newest);
    }

    fn shows_cursors(&mut self, sessions: &mut [&mut LiveSession]) {
        for (from, sealed) in std::mem::take(&mut self.cursors) {
            let key = VaultKeyAt::Held(self.key(sealed.kv));
            for session in &mut *sessions {
                session.cursor(self.now, from, &sealed, &key).unwrap();
            }
        }
    }

    // Two people who both see the end of the log and have compared.
    fn two(&mut self) -> (LiveSession, LiveSession) {
        let mut ana = self.starts(1);
        self.sends(&mut ana);
        let mut ben = self.joins(2);
        self.shows(&mut ben);
        self.sends(&mut ben);
        self.shows_cursors(&mut [&mut ana, &mut ben]);
        (ana, ben)
    }

    fn later(&mut self, by: Millis) {
        self.now += by;
    }
}

fn types(session: &mut LiveSession, now: Millis, at: u32, text: &str) {
    session
        .typed(now, &[Edit::new(at, 0, text)], &[], UndoStep::New)
        .unwrap();
}

fn batches(server: &Server) -> usize {
    server.log.iter().filter(|batch| !batch.head.mark).count()
}

#[test]
fn what_one_types_the_other_gets_and_both_have_one_text() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    assert!(ana.text().matched() && ben.text().matched());
    server.later(1_000);

    types(&mut ana, server.now, 8, ", 2");
    types(&mut ben, server.now, 0, "-- x\n");
    server.sends(&mut ana);
    server.sends(&mut ben);
    server.shows(&mut ana);
    server.shows(&mut ben);

    assert_eq!(ana.text().text(), "-- x\nSELECT 1, 2");
    assert_eq!(ben.text().text(), ana.text().text());
    assert_eq!(ana.text().delivery(), Delivery::UpToDate);
    assert!(!ana.draft().unwrap().unsent);
}

#[test]
fn nobody_joins_a_log_before_its_first_text_is_there_and_nothing_goes_ahead_of_that() {
    let mut server = Server::new();
    let mut ana = server.starts(1);
    types(&mut ana, 0, 0, "-- x\n");

    assert_eq!(server.sends(&mut ana), [Due::Snapshot, Due::Batch]);

    assert_eq!(server.snapshots[0].0.number, 0);
    let mut ben = server.joins(2);
    server.shows(&mut ben);
    assert_eq!(ben.text().text(), "-- x\nSELECT 1");
}

#[test]
fn typing_waits_its_turn_and_goes_sooner_with_someone_else_there() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(10_000);
    types(&mut ana, server.now, 0, "a");
    server.sends(&mut ana);
    server.shows(&mut ana);
    types(&mut ana, server.now, 0, "b");
    let sent = server.now;

    server.later(499);
    assert!(!server.sends(&mut ana).contains(&Due::Batch));
    assert_eq!(ana.wakes_at(), Some(sent + 500));
    ana.others_have_it_open(false);
    server.later(1_500);
    assert!(!server.sends(&mut ana).contains(&Due::Batch));

    ana.others_have_it_open(true);
    assert!(server.sends(&mut ana).contains(&Due::Batch));
    server.shows(&mut ben);
    assert_eq!(ben.text().text(), "baSELECT 1");
}

#[test]
fn after_a_restart_the_log_is_read_first_and_the_same_bytes_go_again() {
    for landed in [false, true] {
        let mut server = Server::new();
        let (mut ana, mut ben) = server.two();
        server.later(1_000);
        types(&mut ana, server.now, 8, ", 2");
        let Some(Out::Batch(head, sent)) = ana.take(server.now, &server.key(v(1))).unwrap() else {
            panic!("a batch");
        };
        let draft = ana.draft().unwrap();
        assert!(draft.unsent);
        if landed {
            server.numbers(&mut ana, head, sent.clone());
        }
        types(&mut ben, server.now, 0, "-- x\n");
        server.sends(&mut ben);

        let mut again = server.restores(1, &draft);
        assert_eq!(server.sends(&mut again), [], "{landed}");
        server.shows(&mut again);
        let done = server.sends(&mut again);

        assert_eq!(done.contains(&Due::Again), !landed, "{done:?}");
        server.shows(&mut again);
        server.shows(&mut ben);
        assert_eq!(batches(&server), 2);
        let mine = server.log.iter().find(|batch| batch.head.from == person(1)).unwrap();
        assert_eq!(mine.sealed, sent.sealed);
        assert_eq!(again.text().text(), "-- x\nSELECT 1, 2");
        assert_eq!(ben.text().text(), again.text().text());
    }
}

// Someone restored the folder from a backup, and what the draft holds as not sent went out since (0164).
#[test]
fn an_old_draft_never_sends_its_typing_by_itself() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    let old = ana.draft().unwrap();
    server.sends(&mut ana);
    server.shows(&mut ana);
    assert_eq!(batches(&server), 1);

    let mut put_back = server.restores(1, &old);
    let key = VaultKeyAt::Held(server.key(v(1)));
    let received = put_back.receive(server.now, &server.log[0], &key).unwrap();
    put_back.read_to_end(server.now, 1, v(1));

    assert_eq!((received, put_back.over()), (Received::Over, Some(Over::OldDraft)));
    server.later(HOUR);
    assert_eq!(server.sends(&mut put_back), []);
    assert_eq!(batches(&server), 1);
    // The log has the text already, so there is nothing to ask.
    let mut next = server.joins(3);
    server.shows(&mut next);
    assert_eq!(next.take_over(server.now, &put_back, Some(false)), TakenOver::Nothing);

    types(&mut put_back, server.now, 0, "-- x\n");
    let both = TakenOver::Both {
        mine: "-- x\nSELECT 1, 2".to_owned(),
        theirs: "SELECT 1, 2".to_owned(),
    };
    assert_eq!(next.take_over(server.now, &put_back, Some(false)), both);
    assert_eq!(next.text().text(), "SELECT 1, 2");
}

#[test]
fn a_server_that_takes_nothing_now_gets_the_same_bytes_later() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    let Some(Out::Batch(head, sent)) = ana.take(server.now, &server.key(v(1))).unwrap() else {
        panic!("a batch");
    };

    for (wait, due_in) in [(Some(7_000), 7_000), (None, 2_000), (None, 4_000)] {
        ana.refused(server.now, head.count, Refused::Later(wait));
        ana.stored();
        server.later(due_in - 1);
        assert_eq!(ana.due(server.now), None, "{wait:?}");
        server.later(1);
        assert_eq!(ana.due(server.now), Some(Due::Again), "{wait:?}");
        assert_eq!(ana.take_again().unwrap(), (head, sent.clone()));
        assert_eq!(ana.due(server.now), None);
    }
    assert_eq!(ana.text().delivery(), Delivery::OnItsWay);
}

#[test]
fn a_batch_the_server_refused_is_built_again_under_the_next_count() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    let Some(Out::Batch(head, _)) = ana.take(server.now, &server.key(v(1))).unwrap() else {
        panic!("a batch");
    };

    ana.refused(server.now, head.count, Refused::Batch);
    assert!(ana.draft().unwrap().sending.is_none());
    server.later(500);
    server.sends(&mut ana);
    server.shows(&mut ben);

    assert_eq!(server.log[0].head.count, head.count + 1);
    assert_eq!(ben.text().text(), "SELECT 1, 2");
}

#[test]
fn a_batch_under_a_key_the_vault_left_waits_for_the_new_one() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    let old = server.key(v(1));
    let Some(Out::Batch(head, _)) = ana.take(server.now, &old).unwrap() else {
        panic!("a batch");
    };
    server.new_key(2);

    ana.refused(server.now, head.count, Refused::OtherKey(v(2)));
    server.later(500);

    assert_eq!(ana.wants_key(), Some(v(2)));
    assert!(ana.take(server.now, &old).unwrap().is_none());
    server.later(1_000);
    ana.newest_key(server.now, v(2));
    assert_eq!(ana.wants_key(), None);
    server.sends(&mut ana);
    server.shows(&mut ana);
    server.later(1_000);
    server.sends(&mut ana);
    server.shows(&mut ben);
    // The first one under the new key is a mark. From there on nothing under the old one counts.
    assert!(server.log[0].head.mark && server.log[0].sealed.kv == v(2));
    assert_eq!(ben.text().text(), "SELECT 1, 2");
}

// Ben was taken out of the vault, and the server goes on giving his batches numbers.
#[test]
fn a_batch_under_the_old_key_after_the_server_was_asked_with_the_new_one_stops_the_session() {
    for asked in [false, true] {
        let mut server = Server::new();
        let (mut ana, mut ben) = server.two();
        server.later(1_000);
        types(&mut ben, server.now, 0, "a");
        let old = server.key(v(1));
        let Some(Out::Batch(head, sent)) = ben.take(server.now, &old).unwrap() else {
            panic!("a batch");
        };
        server.new_key(2);
        // This read was on its way when the new key came, so it says nothing about it.
        let before = ana.newest();
        ana.newest_key(server.now, v(2));
        ana.read_to_end(server.now, 0, before);
        assert!(ana.asks_for_end());
        if asked {
            ana.read_to_end(server.now, 0, ana.newest());
            assert!(!ana.asks_for_end());
        }
        server.numbers(&mut ben, head, sent);

        let received = ana.receive(server.now, &server.log[0], &VaultKeyAt::Held(old)).unwrap();

        if asked {
            assert_eq!((received, ana.over()), (Received::Over, Some(Over::OldKey)));
            assert_eq!(ana.text().text(), TEXT);
            server.later(HOUR);
            assert!(!server.sends(&mut ana).contains(&Due::Batch));
            // A new session reads that text, so the person sees both also without typing of their own.
            let mut next = server.joins(3);
            server.shows(&mut next);
            assert!(matches!(
                next.take_over(server.now, &ana, Some(false)),
                TakenOver::Both { .. }
            ));
        } else {
            assert!(
                matches!(
                    received,
                    Received::Taken {
                        under_older_key: true,
                        ..
                    }
                ),
                "{received:?}"
            );
            assert_eq!(ana.over(), None);
        }
    }
}

#[test]
fn nothing_goes_on_without_the_key_of_the_next_batch() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.new_key(2);
    ana.newest_key(server.now, v(2));
    server.sends(&mut ana);
    let mark = &server.log[0];

    for missing in [VaultKeyAt::NotYet, VaultKeyAt::NeedsUpdate] {
        let received = ben.receive(server.now, mark, &missing).unwrap();
        assert_eq!(received, Received::NeedsKey(v(2)));
        assert_eq!(ben.text().position(), 0);
    }
    let key = VaultKeyAt::Held(server.key(v(2)));
    let taken = ben.receive(server.now, mark, &key).unwrap();

    assert_eq!(
        taken,
        Received::Taken {
            edits: Vec::new(),
            counted: true,
            under_older_key: false,
        }
    );
}

#[test]
fn batches_come_in_order_and_once() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    for at in 0..2 {
        server.later(1_000);
        types(&mut ana, server.now, at, "x");
        server.sends(&mut ana);
        server.shows(&mut ana);
    }
    let key = VaultKeyAt::Held(server.key(v(1)));

    assert_eq!(ben.receive(0, &server.log[1], &key).unwrap(), Received::Gap);
    server.shows(&mut ben);
    assert_eq!(ben.receive(0, &server.log[0], &key).unwrap(), Received::Known);

    let mut changed = server.log[1].clone();
    changed.number = 3;
    changed.sealed.ct.pop();
    assert!(ben.receive(0, &changed, &key).is_err());
    assert_eq!(ben.text().position(), 2);
}

#[test]
fn a_batch_that_does_not_open_is_answered_with_a_cursor_message() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 0, "x");
    server.sends(&mut ana);
    let mut changed = server.log[0].clone();
    changed.sealed.ct[0] ^= 1;
    let key = VaultKeyAt::Held(server.key(v(1)));

    let received = ben.receive(server.now, &changed, &key).unwrap();

    assert_eq!(
        received,
        Received::Taken {
            edits: Vec::new(),
            counted: false,
            under_older_key: false,
        }
    );
    assert_eq!(ben.due(server.now), Some(Due::Cursor));
    // The server told the two different things, and the message shows it.
    server.shows(&mut ana);
    server.sends(&mut ben);
    server.shows_cursors(&mut [&mut ana]);
    assert_eq!(ana.over(), Some(Over::Split));
    // One more goes out, or the other one never finds out. Then nothing.
    types(&mut ana, server.now, 0, "y");
    server.later(HOUR);
    assert_eq!(server.sends(&mut ana), [Due::Cursor, Due::Store]);
    server.shows_cursors(&mut [&mut ben]);
    assert_eq!(ben.over(), Some(Over::Split));
    assert_eq!(ana.text().text(), "yxSELECT 1");
    let mut next = server.joins(3);
    server.shows(&mut next);
    assert!(matches!(
        next.take_over(server.now, &ana, Some(false)),
        TakenOver::Both { .. }
    ));
}

#[test]
fn everyone_keeps_a_snapshot_at_a_mark_and_one_goes_out() {
    let mut server = Server::new();
    let mut ana = server.starts(1);
    server.sends(&mut ana);
    let mut ben = server.joins_with(2, most);
    server.shows(&mut ben);
    server.sends(&mut ben);
    server.shows_cursors(&mut [&mut ana, &mut ben]);
    server.later(1_000);
    ana.saves(server.now, "SELECT 1");
    server.sends(&mut ana);
    server.shows(&mut ana);
    server.sends(&mut ana);
    server.shows(&mut ana);
    assert!(server.log.last().unwrap().head.mark);
    server.shows(&mut ben);
    let mark = server.now;

    assert_eq!(server.sends(&mut ana), [Due::Snapshot]);
    let there = server.snapshots.last().unwrap().0;
    assert_eq!(there.number, server.log.len() as u64);

    server.later(2_000);
    assert!(!server.sends(&mut ben).contains(&Due::Snapshot));
    let mut silent = server.restores(2, &ben.draft().unwrap());
    server.shows(&mut silent);
    ben.snapshot_there(there.number);
    server.now = mark + 5_000;
    assert!(!server.sends(&mut ben).contains(&Due::Snapshot));
    let joined = server.joins(3);
    assert_eq!(joined.text().text(), "SELECT 1");
    assert_eq!(joined.saving, [sha256(b"SELECT 1")]);
}

#[test]
fn a_mark_is_due_after_enough_of_the_log_and_never_right_after_another() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    for count in 1..=501 {
        server.later(500);
        types(&mut ana, server.now, 0, "x");
        server.sends(&mut ana);
        server.shows(&mut ana);
        if count < 500 {
            assert_eq!(server.last_mark, 0, "{count}");
        }
    }
    server.later(500);
    server.sends(&mut ana);
    let first = server.last_mark;
    assert!((500..=502).contains(&first), "{first}");
    server.shows(&mut ana);
    let marked = server.now;

    ana.saves(server.now, "a text");
    server.sends(&mut ana);
    server.shows(&mut ana);
    assert_eq!(server.last_mark, first);
    server.now = marked + super::plan::MARKS_APART;
    server.sends(&mut ana);
    assert!(server.last_mark > first);
}

#[test]
fn a_few_large_batches_are_enough_for_a_mark() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    let text = "x".repeat(200_000);
    while server.last_mark == 0 {
        server.later(2_000);
        types(&mut ana, server.now, 0, &text);
        server.sends(&mut ana);
        server.shows(&mut ana);
        server.later(2_000);
        let gone = Edit::new(0, 200_000, "");
        ana.typed(server.now, &[gone], &[], UndoStep::New).unwrap();
        server.sends(&mut ana);
        server.shows(&mut ana);
        let sent: usize = server.log.iter().map(|batch| batch.sealed.ct.len()).sum();
        assert!(sent < super::plan::MARK_BYTES + (1 << 20), "{}", server.log.len());
    }
    assert!(server.last_mark < 500);
}

#[test]
fn the_first_mark_under_a_new_key_does_not_wait_for_the_last_one() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 0, "x");
    ana.saves(server.now, "xSELECT 1");
    for _ in 0..2 {
        server.sends(&mut ana);
        server.shows(&mut ana);
    }
    let first = server.last_mark;
    assert!(first > 0);

    server.new_key(2);
    ana.newest_key(server.now, v(2));
    server.sends(&mut ana);

    assert!(server.last_mark > first);
    assert_eq!(server.log.last().unwrap().sealed.kv, v(2));
}

// The vault's key changed between making the log and sending its first text.
#[test]
fn a_first_snapshot_under_a_key_the_vault_left_goes_again_under_the_new_one() {
    let mut server = Server::new();
    let mut ana = server.starts(1);
    let Some(Out::Snapshot(head, _)) = ana.take(0, &server.key(v(1))).unwrap() else {
        panic!("a snapshot");
    };
    server.new_key(2);

    ana.snapshot_refused(0, head.number, Refused::OtherKey(v(2)));

    assert_eq!(ana.wants_key(), Some(v(2)));
    assert!(ana.take(0, &server.key(v(1))).unwrap().is_none());
    ana.newest_key(0, v(2));
    server.later(1_000);
    server.sends(&mut ana);
    assert_eq!(server.snapshots[0].1.kv, v(2));
}

// As after the server came back from a backup.
#[test]
fn a_first_snapshot_refused_for_an_older_key_waits_before_it_goes_again() {
    let mut server = Server::new();
    let mut ana = server.starts(1);
    server.new_key(2);
    ana.newest_key(0, v(2));
    for (older, wait) in [(1, 1_000), (2, 2_000), (1, 4_000)] {
        let Some(Out::Snapshot(head, _)) = ana.take(server.now, &server.key(v(2))).unwrap() else {
            panic!("a snapshot");
        };
        ana.snapshot_refused(server.now, head.number, Refused::OtherKey(v(older)));
        server.later(wait - 1);
        assert_ne!(ana.due(server.now), Some(Due::Snapshot), "{older}");
        server.later(1);
        assert_eq!(ana.due(server.now), Some(Due::Snapshot), "{older}");
    }
}

#[test]
fn a_save_that_comes_back_waits_longer_each_time_and_holds_nothing_else() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    server.sends(&mut ana);
    ana.saves(server.now, "SELECT 1");
    let refusals = [
        (Refused::OtherKey(v(1)), 1_000),
        (Refused::Behind { from: 0 }, 2_000),
        (Refused::Batch, 4_000),
    ];
    for (why, wait) in refusals {
        let Some(Out::Batch(head, _)) = ana.take(server.now, &server.key(v(1))).unwrap() else {
            panic!("a batch");
        };
        ana.refused(server.now, head.count, why);
        server.later(wait - 1);
        assert_ne!(ana.due(server.now), Some(Due::Batch), "{why:?}");
        server.later(1);
        assert_eq!(ana.due(server.now), Some(Due::Batch), "{why:?}");
    }
    let Some(Out::Batch(head, _)) = ana.take(server.now, &server.key(v(1))).unwrap() else {
        panic!("a batch");
    };
    ana.refused(server.now, head.count, Refused::Batch);

    // It would wait for 8 seconds now.
    ana.selected(&[Selection { anchor: 1, head: 1 }]);
    server.later(500);
    let sent = server.sends(&mut ana);
    assert!(sent.contains(&Due::Cursor) && !sent.contains(&Due::Batch), "{sent:?}");
    types(&mut ana, server.now, 8, ", 2");
    server.later(2_000);
    server.sends(&mut ana);
    server.shows(&mut ana);
    assert_eq!(ana.saving, [sha256(b"SELECT 1")]);
    assert_eq!(ana.going.saves_back, 0);
}

#[test]
fn whoever_leaves_waits_for_no_save_that_came_back() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    server.sends(&mut ana);
    ana.saves(server.now, "SELECT 1");
    ana.leave();
    let Some(Out::Batch(head, _)) = ana.take(server.now, &server.key(v(1))).unwrap() else {
        panic!("a batch");
    };
    ana.refused(server.now, head.count, Refused::Batch);
    server.later(500);
    server.sends(&mut ana);
    assert!(ana.has_left());
}

#[test]
fn a_refused_cursor_message_is_followed_by_another_one() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(60_000);
    for (why, wait) in [(Refused::Later(Some(7_000)), 7_500), (Refused::Later(None), 1_500)] {
        let Some(Out::Cursor { .. }) = ana.take(server.now, &server.key(v(1))).unwrap() else {
            panic!("a cursor message");
        };
        ana.cursor_refused(server.now, why);
        server.later(wait - 1);
        assert_ne!(ana.due(server.now), Some(Due::Cursor), "{why:?}");
        server.later(1);
        assert_eq!(ana.due(server.now), Some(Due::Cursor), "{why:?}");
    }

    ana.cursor_refused(server.now, Refused::Over(Over::Session));
    assert_eq!(ana.over(), Some(Over::Session));
}

#[test]
fn nothing_goes_out_over_a_text_from_an_older_key_before_the_person_decided() {
    let mut server = Server::new();
    let mut ana = server.starts(1);
    server.sends(&mut ana);
    server.new_key(2);

    let mut ben = server.joins(2);
    server.shows(&mut ben);
    types(&mut ben, server.now, 0, "x");
    server.later(HOUR);
    let done = server.sends(&mut ben);

    assert!(ben.is_undecided());
    assert!(
        !done.contains(&Due::Batch) && !done.contains(&Due::Snapshot),
        "{done:?}"
    );
    ben.person_decided(server.now);
    server.sends(&mut ben);
    assert!(server.log[0].head.mark);
}

fn saves_outside(server: &Server, sessions: &mut [&mut LiveSession], tag: &str, text: &str) {
    for session in sessions {
        session.saved_copy(server.now, tag.to_owned(), text);
    }
}

// Everything each of them has to say gets to the others, until nothing is left.
fn settles(server: &mut Server, sessions: &mut [&mut LiveSession]) {
    for _ in 0..4 {
        server.later(20_000);
        for session in &mut *sessions {
            server.sends(session);
        }
        for session in &mut *sessions {
            server.shows(session);
        }
        server.shows_cursors(sessions);
    }
}

#[test]
fn a_text_saved_outside_comes_in_once() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    saves_outside(&server, &mut [&mut ana, &mut ben], "first", TEXT);
    saves_outside(&server, &mut [&mut ana, &mut ben], "a tag", "SELECT 1\nFROM t");
    server.sends(&mut ana);
    assert_eq!(batches(&server), 0, "its own batch may be on its way");

    server.later(2_000);
    server.sends(&mut ana);
    let Some(Out::Batch(head, _)) = ben.take(server.now, &server.key(v(1))).unwrap() else {
        panic!("a batch");
    };
    ben.refused(server.now, head.count, Refused::Adopted { number: 1 });
    server.shows(&mut ana);
    server.shows(&mut ben);
    server.later(HOUR);
    server.sends(&mut ana);
    server.sends(&mut ben);

    assert_eq!(batches(&server), 1);
    for session in [&ana, &ben] {
        assert_eq!(session.text().text(), "SELECT 1\nFROM t");
        assert_eq!(session.conflict(), None);
    }
    saves_outside(&server, &mut [&mut ana], "renamed", "SELECT 1\nFROM t");
    server.later(HOUR);
    server.sends(&mut ana);
    assert_eq!(batches(&server), 1);
}

#[test]
fn a_text_saved_outside_that_changed_the_same_line_is_the_person_s_to_pick_from() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    server.sends(&mut ana);
    server.shows(&mut ana);
    saves_outside(&server, &mut [&mut ana], "first", TEXT);
    saves_outside(&server, &mut [&mut ana], "a tag", "SELECT 9");

    server.sends(&mut ana);
    assert_eq!(ana.conflict(), None, "its own batch may be on its way");
    server.later(2_000);
    server.sends(&mut ana);
    assert_eq!(ana.conflict(), Some("SELECT 9"));
    assert_eq!(batches(&server), 1);

    ana.conflict_settled(server.now);
    assert_eq!(ana.conflict(), None);
    server.sends(&mut ana);
    server.shows(&mut ana);
    assert_eq!(ana.saving, [sha256(TEXT.as_bytes()), sha256(b"SELECT 9")]);
}

// The log lives on for days after the last one left, and an app without live editing saves over it.
#[test]
fn a_text_saved_outside_while_nobody_was_there_is_shown_to_whoever_comes_next() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    settles(&mut server, &mut [&mut ana, &mut ben]);
    let draft = ana.draft().unwrap();
    server.later(HOUR);

    for (who, mut session) in [("joins", server.joins(3)), ("goes on", server.restores(1, &draft))] {
        saves_outside(&server, &mut [&mut session], "mina's", "SELECT 9");
        assert_eq!(session.conflict(), None, "{who}: what it still has to read may have it");
        server.shows(&mut session);
        assert_eq!(session.conflict(), Some("SELECT 9"), "{who}");
        assert_eq!(session.text().text(), "SELECT 1, 2", "{who}");
    }

    let mut same = server.joins(4);
    saves_outside(&server, &mut [&mut same], "first", TEXT);
    server.shows(&mut same);
    assert_eq!(same.conflict(), None, "the log began with this one");
}

#[test]
fn a_second_text_saved_outside_does_not_hide_what_the_first_one_changed() {
    let first = "SELECT 9\nFROM t\nLIMIT 1";
    // Made over the first one alone it would fit, and nobody would be asked about the 9.
    let second = "SELECT 9\nFROM t\nLIMIT 2";
    let here = "SELECT 1, 2\nFROM t\nLIMIT 1";
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    saves_outside(&server, &mut [&mut ana, &mut ben], "first", TEXT);
    types(&mut ana, server.now, 8, ", 2\nFROM t\nLIMIT 1");
    settles(&mut server, &mut [&mut ana, &mut ben]);

    saves_outside(&server, &mut [&mut ana, &mut ben], "one", first);
    server.later(2_000);
    server.sends(&mut ana);
    assert_eq!(ana.conflict(), Some(first));
    saves_outside(&server, &mut [&mut ana, &mut ben], "two", second);
    settles(&mut server, &mut [&mut ana, &mut ben]);
    for session in [&ana, &ben] {
        assert_eq!(session.conflict(), Some(second));
        assert_eq!(session.text().text(), here);
    }

    // One of them picks for both.
    ana.conflict_settled(server.now);
    settles(&mut server, &mut [&mut ana, &mut ben]);
    assert_eq!((ana.conflict(), ben.conflict()), (None, None));
}

#[test]
fn texts_saved_outside_one_after_the_other_come_in_one_after_the_other() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    saves_outside(&server, &mut [&mut ana, &mut ben], "first", TEXT);
    types(&mut ben, server.now, 0, "-- b\n");
    settles(&mut server, &mut [&mut ana, &mut ben]);
    saves_outside(&server, &mut [&mut ana, &mut ben], "one", "SELECT 1\nFROM t");
    saves_outside(&server, &mut [&mut ana, &mut ben], "two", "SELECT 1\nFROM t\nLIMIT 2");
    settles(&mut server, &mut [&mut ana, &mut ben]);

    for session in [&ana, &ben] {
        assert_eq!(session.text().text(), "-- b\nSELECT 1\nFROM t\nLIMIT 2");
        assert_eq!(session.conflict(), None);
    }
}

#[test]
fn what_was_saved_here_is_nobody_else_s_text() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    saves_outside(&server, &mut [&mut ana, &mut ben], "first", TEXT);
    // The second save takes the place of the first before that one went out.
    types(&mut ana, server.now, 8, ", 2");
    ana.saves(server.now, "SELECT 1, 2");
    types(&mut ana, server.now, 11, ", 3");
    ana.saves(server.now, "SELECT 1, 2, 3");
    saves_outside(&server, &mut [&mut ana], "one", "SELECT 1, 2");
    saves_outside(&server, &mut [&mut ana], "two", "SELECT 1, 2, 3");
    // Ben gets the saved copy before the batch that names it.
    saves_outside(&server, &mut [&mut ben], "two", "SELECT 1, 2, 3");
    server.sends(&mut ben);
    server.sends(&mut ana);
    server.shows(&mut ben);
    settles(&mut server, &mut [&mut ana, &mut ben]);

    assert_eq!(batches(&server), 1);
    for session in [&ana, &ben] {
        assert_eq!(session.text().text(), "SELECT 1, 2, 3");
        assert_eq!(session.conflict(), None);
    }
}

#[test]
fn going_back_to_an_older_saved_text_outside_is_asked_about() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    saves_outside(&server, &mut [&mut ana, &mut ben], "first", TEXT);
    types(&mut ana, server.now, 8, ", 2");
    ana.saves(server.now, "SELECT 1, 2");
    settles(&mut server, &mut [&mut ana, &mut ben]);
    saves_outside(&server, &mut [&mut ana, &mut ben], "one", "SELECT 1, 2");

    saves_outside(&server, &mut [&mut ana, &mut ben], "restored", TEXT);
    settles(&mut server, &mut [&mut ana, &mut ben]);
    for session in [&ana, &ben] {
        assert_eq!(session.conflict(), Some(TEXT));
        assert_eq!(session.text().text(), "SELECT 1, 2");
    }
}

#[test]
fn a_new_log_that_has_the_newest_saved_text_asks_about_none_before_it() {
    let mut server = Server::new();
    let (mut old, _) = server.two();
    saves_outside(&server, &mut [&mut old], "only in the old log", "SELECT 7");
    saves_outside(&server, &mut [&mut old], "newest", TEXT);

    let mut next = server.joins(3);
    server.shows(&mut next);
    next.goes_on_with_copies(server.now, &old, true);
    assert_eq!(next.conflict(), None);
    saves_outside(&server, &mut [&mut next], "mina's", "SELECT 9");
    server.later(HOUR);
    server.sends(&mut next);
    assert_eq!(next.text().state().text, TEXT);
    server.shows(&mut next);
    assert_eq!(
        next.text().text(),
        "SELECT 9",
        "it is merged from the newest one the log has"
    );
}

// A crash between the save and its batch.
#[test]
fn a_saved_text_the_log_was_not_told_of_is_named_after_a_restart() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    ana.saves(server.now, "SELECT 1, 2");
    for sealed in [false, true] {
        if sealed {
            ana.take(server.now, &server.key(v(1))).unwrap();
        }
        let draft = Draft::read(1, &ana.draft().unwrap().write().unwrap()).unwrap();
        let mut again = server.restores(1, &draft);
        saves_outside(&server, &mut [&mut again], "hers", "SELECT 1, 2");
        server.shows(&mut again);
        assert_eq!(again.conflict(), None, "{sealed}");
        assert_eq!(again.save, Some(sha256(b"SELECT 1, 2")), "{sealed}");
    }
}

#[test]
fn an_ended_session_reads_on_and_the_next_one_takes_its_typing_over() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    let Some(Out::Batch(head, _)) = ana.take(server.now, &server.key(v(1))).unwrap() else {
        panic!("a batch");
    };
    ana.refused(server.now, head.count, Refused::Over(Over::Session));
    types(&mut ben, server.now, 0, "-- x\n");
    server.sends(&mut ben);
    server.later(HOUR);
    assert!(!server.sends(&mut ana).contains(&Due::Again));

    let mut next = server.joins(3);
    server.shows(&mut next);
    assert!(matches!(
        next.take_over(server.now, &ana, Some(false)),
        TakenOver::Both { .. }
    ));
    server.shows(&mut ana);
    assert_eq!(next.take_over(server.now, &ana, Some(false)), TakenOver::Typing);

    server.sends(&mut next);
    server.shows(&mut ben);
    assert_eq!(ben.text().text(), "-- x\nSELECT 1, 2");
}

// An old copy of the draft is put back after another session sent what it holds as typing.
#[test]
fn typing_of_a_session_that_had_ended_before_is_never_sent_by_itself() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 8, ", 2");
    let old = ana.draft().unwrap();
    ana.session_ended();
    let mut next = server.joins(3);
    server.shows(&mut next);
    // The app ran all the time, so it knows that nobody sent it.
    assert_eq!(next.take_over(server.now, &ana, Some(true)), TakenOver::Typing);
    server.sends(&mut next);
    server.shows(&mut ben);
    types(&mut ben, server.now, 0, "-- x\n");
    server.later(HOUR);
    server.sends(&mut ben);
    let sent = batches(&server);

    let mut put_back = server.restores(1, &old);
    put_back.session_ended();
    let mut last = server.joins(5);
    server.shows(&mut last);
    let both = TakenOver::Both {
        mine: "SELECT 1, 2".to_owned(),
        theirs: "-- x\nSELECT 1, 2".to_owned(),
    };
    assert_eq!(last.take_over(server.now, &put_back, Some(true)), both);
    assert_eq!(
        last.take_over(server.now, &put_back, None),
        both,
        "a server that doesn't say"
    );
    server.later(HOUR);
    server.sends(&mut last);
    assert_eq!(batches(&server), sent);
}

// Opened without the server, it stays what the file said however long someone types. A cursor message the server took
// after the log was read to its end changes that.
#[test]
fn a_restored_session_counts_as_restored_until_the_server_confirms_it() {
    let mut server = Server::new();
    let (ana, _) = server.two();
    let draft = ana.draft().unwrap();
    for confirmed in [false, true] {
        let mut again = server.restores(1, &draft);
        again.cursor_taken();
        assert!(again.is_restored(), "it hasn't read the log");
        if confirmed {
            server.shows(&mut again);
            again.cursor_taken();
        }
        server.later(HOUR);
        types(&mut again, server.now, 8, ", 2");
        assert_eq!(again.is_restored(), !confirmed);

        again.session_ended();
        let mut next = server.joins(3);
        server.shows(&mut next);
        let taken = next.take_over(server.now, &again, Some(true));
        assert_eq!(taken == TakenOver::Typing, confirmed, "{taken:?}");
        assert_eq!(matches!(taken, TakenOver::Both { .. }), !confirmed, "{taken:?}");
    }
}

// As above, with a log that was started again in between.
#[test]
fn typing_this_account_may_have_sent_to_the_new_log_is_never_sent_by_itself() {
    let mut before = Server::new();
    let (mut ana, mut ben) = before.two();
    types(&mut ana, before.now, 8, ", 2");
    types(&mut ben, before.now, 0, "-- x\n");
    let old = ana.draft().unwrap();
    let ended = EpochId(Uuid::from_u128(77));
    ana.epoch(ended);
    ben.epoch(ended);

    let mut server = Server::new();
    let mut next = server.starts(3);
    assert!(next.goes_on_from(server.now, &ana, &server.log));
    server.later(HOUR);
    server.sends(&mut next);
    assert_eq!(batches(&server), 1);

    // Someone else's typing goes in by itself, and nobody is asked.
    let mut other = server.joins(4);
    assert_ne!(other.me.account, next.me.account);
    assert!(other.goes_on_from(server.now, &ben, &server.log));
    server.shows(&mut other);
    assert_eq!(other.text().text(), "-- x\nSELECT 1, 2");

    // Nor is this account on another device that ran all the time.
    let mut running = server.joins(6);
    running.me.account = next.me.account;
    assert!(running.goes_on_from(server.now, &ben, &server.log));

    let mut put_back = before.restores(1, &old);
    put_back.epoch(ended);
    types(&mut put_back, server.now, 0, "-- y\n");
    let mut last = server.joins(5);
    last.me.account = next.me.account;
    assert!(!last.goes_on_from(server.now, &put_back, &server.log));
    server.shows(&mut last);
    let both = TakenOver::Both {
        mine: "-- y\nSELECT 1, 2".to_owned(),
        theirs: "SELECT 1, 2".to_owned(),
    };
    assert_eq!(last.take_over(server.now, &put_back, Some(false)), both);
}

#[test]
fn a_log_of_another_epoch_ends_and_a_new_one_from_the_same_text_takes_the_typing() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    types(&mut ana, server.now, 8, ", 2");
    ana.epoch(name().epoch);
    assert_eq!(ana.over(), None);
    ana.epoch(EpochId(Uuid::from_u128(77)));
    assert_eq!(ana.over(), Some(Over::Log));

    let mut same = server.starts(3);
    assert_eq!(same.take_over(server.now, &ana, Some(false)), TakenOver::Typing);
    let other = LiveSession::start(&origin(), &query(), name(), person(4), "SELECT 2", &[], v(1), no_dice);
    let both = other.unwrap().take_over(server.now, &ana, Some(false));
    assert!(matches!(both, TakenOver::Both { .. }));
}

#[test]
fn whoever_leaves_sends_the_rest_and_takes_the_caret_away() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    server.later(100);
    types(&mut ana, server.now, 0, "x");
    ana.leave();
    assert!(!ana.has_left());

    server.sends(&mut ana);
    server.shows(&mut ana);
    server.later(1_000);
    server.sends(&mut ana);

    assert!(ana.has_left());
    server.shows(&mut ben);
    assert_eq!(ben.text().text(), "xSELECT 1");
    server.later(HOUR);
    assert_eq!(ana.due(server.now), None);
}

#[test]
fn a_query_nobody_types_in_costs_a_cursor_message_every_twenty_seconds() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    server.sends(&mut ana);
    let start = server.now;
    let mut sent = 0;

    while let Some(at) = ana.wakes_at().filter(|at| *at <= start + HOUR) {
        server.now = at;
        sent += server.sends(&mut ana).len();
    }

    assert_eq!(sent, 180);
}

#[test]
fn someone_who_is_never_compared_shows_after_a_while() {
    let mut server = Server::new();
    let (mut ana, mut ben) = server.two();
    let since = ana.uncompared_since(person(2)).unwrap();
    for at in 0..5 {
        server.later(60_000);
        types(&mut ben, server.now, at, "x");
        server.sends(&mut ben);
        server.shows(&mut ben);
        server.shows(&mut ana);
        server.cursors.clear();
    }
    assert_eq!(ana.uncompared_since(person(2)), Some(since));

    server.later(20_000);
    server.sends(&mut ben);
    server.shows_cursors(&mut [&mut ana]);
    assert_eq!(ana.uncompared_since(person(2)), Some(server.now));
}

#[test]
fn a_draft_of_a_session_survives_the_file_s_format() {
    let mut server = Server::new();
    let (mut ana, _) = server.two();
    server.later(1_000);
    types(&mut ana, server.now, 0, "x");
    ana.take(server.now, &server.key(v(1))).unwrap();

    let draft = ana.draft().unwrap();
    let read = Draft::read(1, &draft.write().unwrap()).unwrap();

    assert_eq!(read, draft);
    let mut half = read;
    half.sending = None;
    let refused = LiveSession::restore(&origin(), &query(), person(1).account, &half, v(1), no_dice);
    assert!(matches!(refused, Err(LiveError::Draft(StateError::Inconsistent))));
}
