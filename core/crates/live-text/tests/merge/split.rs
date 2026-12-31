use live_text::limits::FORMAT;
use live_text::{
    Batch, Delivery, Edit, Incoming, Met, Presence, Purpose, ReceiveError, SendError, Session, State, UndoStep, Writer,
};

use crate::rng::Rng;
use crate::support::{hash, meet_due, post, type_at};

const OLD: Writer = Writer(1);
const NEW: Writer = Writer(2);

fn join(id: Writer, at: u64, text: &str) -> Session {
    Session::join(id, hash, FORMAT, at, text).expect("a text that opens")
}

fn mark(after: u64) -> Incoming {
    Incoming {
        from: Writer(9),
        count: after + 1,
        after,
        mark: true,
        batch: Some(Batch {
            mark: true,
            ..Batch::default()
        }),
    }
}

// Someone who was there, and someone who came in at a mark with `text` from the snapshot.
fn old_and_new(text: &str) -> (Session, Session) {
    let mut old = join(OLD, 0, "SELECT 1");
    old.receive(1, mark(0)).expect("the next number");
    (old, join(NEW, 1, text))
}

fn assert_split(session: &mut Session, by: Writer, text: &str) {
    assert_eq!(session.delivery(), Delivery::Split);
    assert_eq!(session.send(Purpose::Typing), Err(SendError::Split));
    // The last word to the other one, who may not know yet.
    let last = session.presence([0; 32]).expect("its text");
    assert_eq!(last.text, hash(session.state().text.as_bytes()));
    assert_eq!(last.selections, []);
    assert_eq!(session.snapshot_text(true), None);
    let next = session.position() + 1;
    assert_eq!(session.receive(next, mark(next - 1)), Err(ReceiveError::Split));
    let state = State::read(&session.state().write()).expect("a state of ours");
    let mut session = Session::restore(state, hash).expect("a state of ours");
    assert_eq!((session.delivery(), session.split_by()), (Delivery::Split, Some(by)));
    // The person can go on typing in their own text.
    assert_eq!(session.text(), text);
    type_at(&mut session, 0, "x");
    assert_eq!(session.text(), format!("x{text}"));
}

#[test]
fn a_wrong_snapshot_shows_with_the_first_cursor_of_either() {
    let (mut old, mut new) = old_and_new("SELECT 2");
    let (first, second) = (old.presence([0; 32]), new.presence([0; 32]));
    assert_eq!(new.meet(OLD, first.expect("nothing waits")), Ok(Met::Different));
    assert_eq!(old.meet(NEW, second.expect("nothing waits")), Ok(Met::Different));
    assert_split(&mut new, OLD, "SELECT 2");
    assert_split(&mut old, NEW, "SELECT 1");
}

// The cursor is for a text the other has not reached. What comes in until then still counts, and whoever wrote that is
// not the one with another text.
#[test]
fn a_cursor_that_waited_names_who_sent_it() {
    let (mut old, mut new) = old_and_new("SELECT 2");
    let mut third = old.clone();
    type_at(&mut third, 0, "x");
    let batch = post(&mut third, Writer(3));
    old.receive(2, batch.clone()).expect("the next number");
    let presence = old.presence([0; 32]).expect("nothing waits");
    assert_eq!(new.meet(OLD, presence), Ok(Met::NotCompared));
    assert_eq!(new.delivery(), Delivery::UpToDate);
    let applied = new.receive(2, batch).expect("the next number");
    assert_eq!(applied.edits.len(), 1);
    let [(from, presence)] = &applied.due[..] else {
        panic!("{:?}", applied.due)
    };
    assert_eq!(new.meet(*from, presence.clone()), Ok(Met::Different));
    assert_split(&mut new, OLD, "xSELECT 2");
}

// Two waited for the same number. The first one matching doesn't clear the second, and the first one that differs is
// named. The session doesn't judge them by the text alone: they come back, so that their chains are compared too.
#[test]
fn each_cursor_that_waited_is_compared() {
    let (mut old, new) = old_and_new("SELECT 1");
    old.receive(2, mark(1)).expect("the next number");
    let right = old.presence([0; 32]).expect("nothing waits");
    let wrong = Presence {
        text: [1; 32],
        ..right.clone()
    };
    for (first, by) in [(&right, Writer(3)), (&wrong, OLD)] {
        let mut new = new.clone();
        assert_eq!(new.meet(OLD, first.clone()), Ok(Met::NotCompared));
        assert_eq!(new.meet(Writer(3), wrong.clone()), Ok(Met::NotCompared));
        let due = new.receive(2, mark(1)).expect("the next number").due;
        assert_eq!(due, [(OLD, first.clone()), (Writer(3), wrong.clone())]);
        assert_eq!((new.delivery(), new.matched()), (Delivery::UpToDate, false));
        let results: Vec<_> = due
            .into_iter()
            .map(|(from, presence)| new.meet(from, presence))
            .collect();
        assert_eq!(results.contains(&Err(ReceiveError::Split)), by == OLD);
        assert_eq!((new.delivery(), new.split_by()), (Delivery::Split, Some(by)));
    }
}

// The log itself never says that a text is wrong, so it stays good for whoever joins again.
#[test]
fn a_joiner_with_a_wrong_snapshot_types_first_and_both_go_on_after_joining_again() {
    let wrong = "SELECT 2";
    let (mut old, mut new) = old_and_new(wrong);
    type_at(&mut new, 8, ";");
    type_at(&mut old, 0, "-- mine\n");
    let batch = post(&mut new, NEW);
    for session in [&mut old, &mut new] {
        assert!(session.receive(2, batch.clone()).expect("the next number").counted);
    }
    let presence = new.presence([0; 32]).expect("nothing waits");
    assert_eq!(old.meet(NEW, presence), Ok(Met::Different));
    assert_split(&mut old, NEW, "-- mine\nSELECT 1;");

    // Both come back by the same snapshot, the wrong one, and by the same batches.
    let (old_again, new_again) = (Writer(11), Writer(12));
    let mut sessions = [old_again, new_again].map(|id| {
        let mut session = join(id, 1, wrong);
        session.receive(2, batch.clone()).expect("the next number");
        session
    });
    let hello = sessions
        .each_mut()
        .map(|session| session.presence([0; 32]).expect("nothing waits"));
    let [first, second] = &mut sessions;
    assert_eq!(first.meet(new_again, hello[1].clone()), Ok(Met::Same));
    assert_eq!(second.meet(old_again, hello[0].clone()), Ok(Met::Same));

    // The person puts their own text back in as an edit, and a new mark and its snapshot are right for everyone.
    first
        .edited(&[Edit::new(0, 9, "-- mine\nSELECT 1;")], &[], UndoStep::New)
        .expect("an edit in the text");
    let batch = post(first, old_again);
    for session in [&mut *first, &mut *second] {
        session.receive(3, batch.clone()).expect("the next number");
        session.receive(4, mark(3)).expect("the next number");
        assert_eq!(session.snapshot_text(false).as_deref(), Some("-- mine\nSELECT 1;"));
    }
}

// Otherwise a newcomer with a wrong text hands it on.
#[test]
fn a_newcomer_writes_no_snapshot_before_its_text_matched_someones() {
    let (mut old, mut new) = old_and_new("SELECT 1");
    assert_eq!(new.snapshot_text(false), None);
    assert_eq!(new.snapshot_text(true).as_deref(), Some("SELECT 1"));
    old.receive(2, mark(1)).expect("the next number");
    let presence = old.presence([0; 32]).expect("nothing waits");
    assert_eq!(new.meet(OLD, presence), Ok(Met::NotCompared));
    assert!(!new.matched());
    let applied = new.receive(2, mark(1)).expect("the next number");
    assert!(!new.matched());
    meet_due(&mut new, applied);
    assert!(new.matched());
    assert_eq!(new.snapshot_text(false).as_deref(), Some("SELECT 1"));
    let state = State::read(&new.state().write()).expect("a state of ours");
    assert!(Session::restore(state, hash).expect("a state of ours").matched());
}

#[test]
fn only_a_text_at_the_same_number_is_a_match() {
    let (mut old, mut new) = old_and_new("SELECT 1");
    let presence = old.presence([0; 32]).expect("nothing waits");

    // It says what it had at 1 itself, so it can compare that later too. Once a mark has passed, the same text says
    // nothing about the history, and another text still says that they differ.
    let edit = Incoming {
        mark: false,
        batch: Some(Batch::default()),
        ..mark(1)
    };
    let other = Presence {
        text: [1; 32],
        ..presence.clone()
    };
    for (next, met) in [(edit, Met::Same), (mark(1), Met::NotCompared)] {
        let mut said = new.clone();
        said.presence([0; 32]).expect("nothing waits");
        said.receive(2, next).expect("the next number");
        let mut split = said.clone();
        assert_eq!(said.meet(OLD, presence.clone()), Ok(met));
        let same = met == Met::Same;
        assert_eq!((said.matched(), said.compared_at(OLD)), (same, same.then_some(1)));
        assert_eq!(split.meet(OLD, other.clone()), Ok(Met::Different));
    }

    let gone = Presence {
        gone: true,
        ..presence.clone()
    };
    assert_eq!(new.meet(NEW, presence.clone()), Ok(Met::NotCompared));
    assert_eq!(new.meet(OLD, gone), Ok(Met::NotCompared));
    assert_eq!(new.meet(OLD, presence.clone()), Ok(Met::NotCompared));
    new.receive(2, mark(1)).expect("the next number");
    let late = Presence {
        count: 2,
        ..presence.clone()
    };
    assert_eq!(new.meet(OLD, late), Ok(Met::NotCompared));
    let other_text = Presence {
        count: 3,
        at: 2,
        text: [1; 32],
        ..presence.clone()
    };
    assert_eq!(new.meet(OLD, other_text), Ok(Met::Different));
    assert!(!new.matched());
    assert_eq!(new.meet(OLD, presence), Err(ReceiveError::Split));
}

// The server lets each message through only after a later mark. Nothing splits, and nothing says that it is one
// history.
#[test]
fn messages_that_all_come_too_late_leave_someone_not_compared() {
    let (mut old, mut new) = old_and_new("SELECT 1");
    let first = old.presence([0; 32]).expect("nothing waits");
    assert_eq!(new.meet(OLD, first), Ok(Met::Same));
    assert_eq!((new.compared_at(OLD), new.compared_at(Writer(3))), (Some(1), None));
    for number in 2..6 {
        let late = old.presence([0; 32]).expect("nothing waits");
        for session in [&mut old, &mut new] {
            session.receive(number, mark(number - 1)).expect("the next number");
        }
        assert_eq!(new.meet(OLD, late), Ok(Met::NotCompared));
        assert_eq!(new.compared_at(OLD), Some(1));
    }
    let in_time = old.presence([0; 32]).expect("nothing waits");
    assert_eq!(new.meet(OLD, in_time), Ok(Met::Same));
    assert_eq!(new.compared_at(OLD), Some(5));
}

// Two histories that end in one text. Only the chain differs, and the session can't see that by itself.
#[test]
fn another_history_with_the_same_text_splits() {
    let (mut old, mut new) = old_and_new("SELECT 1");
    old.receive(2, mark(1)).expect("the next number");
    let presence = old.presence([1; 32]).expect("nothing waits");
    assert_eq!(new.meet(OLD, presence.clone()), Ok(Met::NotCompared));
    assert_eq!(new.receive(2, mark(1)).expect("the next number").due.len(), 1);
    // Nothing goes on before it was compared.
    assert_eq!(new.snapshot_text(true), None);
    assert_eq!(new.receive(3, mark(2)), Err(ReceiveError::NotCompared));
    for left in [false, true] {
        let mut new = new.clone();
        if left {
            new.drop_cursor(OLD);
        } else {
            assert_eq!(new.meet(OLD, presence.clone()), Ok(Met::Same));
        }
        assert_eq!(new.snapshot_text(true).as_deref(), Some("SELECT 1"));
        assert!(new.receive(3, mark(2)).is_ok());
    }
    new.forked(NEW);
    assert_eq!(new.split_by(), None);
    new.forked(OLD);
    new.forked(Writer(3));
    assert_split(&mut new, OLD, "SELECT 1");
}

struct Tab {
    id: Writer,
    session: Session,
    inbox: Vec<(Writer, Presence)>,
}

struct Room {
    rng: Rng,
    log: Vec<Incoming>,
    snapshot: (u64, String),
    tabs: Vec<Tab>,
    next: u128,
    splits: usize,
}

impl Room {
    fn new(seed: u64) -> Self {
        let mut room = Self {
            rng: Rng(seed),
            log: Vec::new(),
            snapshot: (0, "SELECT 1".into()),
            tabs: Vec::new(),
            next: 100,
            splits: 0,
        };
        for _ in 0..4 {
            let tab = room.newcomer();
            room.tabs.push(tab);
        }
        room
    }

    fn newcomer(&mut self) -> Tab {
        self.next += 1;
        let id = Writer(self.next);
        Tab {
            id,
            session: join(id, self.snapshot.0, &self.snapshot.1),
            inbox: Vec::new(),
        }
    }

    fn read(&mut self, index: usize) {
        let session = &mut self.tabs[index].session;
        while let Some(incoming) = self.log.get(session.position() as usize) {
            let number = session.position() + 1;
            let applied = session.receive(number, incoming.clone()).expect("the next number");
            let split = |(from, presence)| session.meet(from, presence) == Ok(Met::Different);
            if applied.due.into_iter().any(split) {
                break;
            }
        }
    }

    fn tell(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        let from = tab.id;
        if let Some(presence) = tab.session.presence([0; 32]) {
            for other in self.tabs.iter_mut().filter(|other| other.id != from) {
                other.inbox.push((from, presence.clone()));
            }
        }
    }

    // Whoever split joins again, reads the log and says hello, and only then looks at what the others say.
    fn turn(&mut self, index: usize) {
        if self.tabs[index].session.delivery() == Delivery::Split {
            self.splits += 1;
            self.tabs[index] = self.newcomer();
        }
        self.read(index);
        self.tell(index);
        let tab = &mut self.tabs[index];
        for (from, presence) in std::mem::take(&mut tab.inbox) {
            if tab.session.delivery() != Delivery::Split && tab.session.meet(from, presence) == Ok(Met::Different) {
                assert_eq!(tab.session.split_by(), Some(from));
            }
        }
        if tab.session.delivery() == Delivery::Split {
            self.tell(index);
        }
    }

    fn write(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        if tab.session.delivery() == Delivery::Split {
            return;
        }
        if self.rng.chance(15) {
            let after = self.log.len() as u64;
            self.log.push(mark(after));
            tab.session.receive(after + 1, mark(after)).expect("the next number");
            let text = tab.session.snapshot_text(true).expect("the text at a mark");
            let text = if self.rng.chance(30) { format!("{text}?") } else { text };
            self.snapshot = (after + 1, text);
        } else {
            type_at(&mut tab.session, 0, "a");
            let batch = post(&mut tab.session, tab.id);
            self.log.push(batch);
        }
    }
}

// Four people and an app that writes a wrong snapshot now and then. Whoever splits joins again from the newest one,
// whatever it says. In the end they all have one text and can type.
#[test]
fn everyone_ends_with_one_text_however_wrong_the_snapshots_were() {
    let mut splits = 0;
    for seed in 0..300 {
        let mut room = Room::new(seed);
        for _ in 0..200 {
            let index = room.rng.below(4);
            if room.rng.chance(5) {
                room.tabs[index] = room.newcomer();
            }
            room.turn(index);
            room.write(index);
        }
        for step in 0..24 {
            room.turn(step % 4);
        }
        let before = room.splits;
        for step in 0..8 {
            room.turn(step % 4);
        }
        assert_eq!(room.splits, before, "seed {seed} never comes to rest");
        let texts: Vec<String> = room.tabs.iter().map(|tab| tab.session.text()).collect();
        assert!(texts.iter().all(|text| *text == texts[0]), "seed {seed}: {texts:?}");
        splits += room.splits;
    }
    assert!(splits > 300, "{splits} splits");
}
