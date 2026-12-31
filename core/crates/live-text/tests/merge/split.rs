use live_text::limits::FORMAT;
use live_text::{Batch, Delivery, Incoming, Purpose, ReceiveError, SendError, Session, State, Writer};

use crate::support::{deliver, hash, post, type_at};

const OLD: Writer = Writer(1);
const NEW: Writer = Writer(2);

// Someone who was there, and someone who came in at a mark with `text` from the snapshot.
fn old_and_new(text: &str) -> (Session, Session) {
    let mut old = Session::join(OLD, hash, FORMAT, 0, "SELECT 1").expect("a text that opens");
    let mark = Incoming {
        from: Writer(9),
        count: 1,
        after: 0,
        batch: Some(Batch {
            mark: true,
            ..Batch::default()
        }),
    };
    old.receive(1, mark).expect("the next number");
    let new = Session::join(NEW, hash, FORMAT, 1, text).expect("a text that opens");
    (old, new)
}

fn assert_split(session: &mut Session, text: &str) {
    assert_eq!(session.delivery(), Delivery::Split);
    assert_eq!(session.send(Purpose::Typing), Err(SendError::Split));
    assert_eq!(session.presence([0; 32]), None);
    assert_eq!(session.snapshot_text(), None);
    let state = State::read(&session.state().write()).expect("a state of ours");
    let mut session = Session::restore(state, hash).expect("a state of ours");
    assert_eq!(session.delivery(), Delivery::Split);
    // The person can go on typing in their own text.
    assert_eq!(session.text(), text);
    type_at(&mut session, 0, "x");
    assert_eq!(session.text(), format!("x{text}"));
}

#[test]
fn a_wrong_snapshot_shows_with_the_first_batch_of_either() {
    let (mut old, mut new) = old_and_new("SELECT 2");
    type_at(&mut old, 8, ";");
    let batch = post(&mut old, OLD);
    assert_eq!(new.receive(2, batch), Err(ReceiveError::Split));
    assert_split(&mut new, "SELECT 2");

    let (mut old, mut new) = old_and_new("SELECT 2");
    type_at(&mut new, 8, ";");
    let batch = post(&mut new, NEW);
    assert_eq!(old.receive(2, batch), Err(ReceiveError::Split));
    assert_split(&mut old, "SELECT 1");
}

#[test]
fn a_wrong_snapshot_shows_with_the_first_cursor_of_either() {
    for old_first in [true, false] {
        let (mut old, mut new) = old_and_new("SELECT 2");
        let (from, one, other) = if old_first {
            (OLD, &mut old, &mut new)
        } else {
            (NEW, &mut new, &mut old)
        };
        let presence = one.presence([0; 32]).expect("nothing waits");
        assert_eq!(other.meet(from, presence), Err(ReceiveError::Split));
        assert_eq!(other.delivery(), Delivery::Split);
    }
}

// The cursor is for a text the other has not reached. What comes in until then still counts.
#[test]
fn a_cursor_that_waited_can_show_it_too() {
    let (mut old, mut new) = old_and_new("SELECT 2");
    let mut third = old.clone();
    type_at(&mut third, 0, "x");
    let mut batch = post(&mut third, Writer(3));
    if let Some(batch) = &mut batch.batch {
        batch.base = None;
    }
    old.receive(2, batch.clone()).expect("the next number");
    let presence = old.presence([0; 32]).expect("nothing waits");
    new.meet(OLD, presence).expect("it waits");
    assert_eq!(new.delivery(), Delivery::UpToDate);
    let applied = new.receive(2, batch).expect("the next number");
    assert_eq!(applied.edits.len(), 1);
    assert_split(&mut new, "xSELECT 2");
}

#[test]
fn the_first_batch_after_a_mark_names_its_text_and_later_ones_do_not() {
    let (mut old, mut new) = old_and_new("SELECT 1");
    let mut named = Vec::new();
    for number in 2..=4 {
        type_at(&mut new, 0, "a");
        let batch = post(&mut new, NEW);
        named.push(
            batch
                .batch
                .as_ref()
                .is_some_and(|batch| batch.base == Some(hash(b"SELECT 1"))),
        );
        deliver(&mut [&mut old, &mut new], number, &batch);
    }
    assert_eq!(named, [true, false, false]);
    assert_eq!(old.text(), "aaaSELECT 1");
}
