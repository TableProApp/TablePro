use live_text::limits::{FORMAT, MAX_CURSORS, MAX_NUMBER};
use live_text::{Edit, Heard, Incoming, Met, Presence, Selection, Session, State, UndoStep, Writer};

use crate::rng::Rng;
use crate::support::{deliver, hash, meet, meet_due, post, replace, type_at};

fn join(id: u128, text: &str) -> Session {
    Session::join(Writer(id), hash, FORMAT, 0, text).expect("a text that opens")
}

fn span(anchor: u32, head: u32) -> Selection {
    Selection { anchor, head }
}

fn after_remote(text: &str, selection: Selection, at: u32, delete: u32, insert: &str) -> Selection {
    let (mut mine, mut theirs) = (join(1, text), join(2, text));
    mine.select(&[selection]);
    replace(&mut theirs, at, delete, insert);
    let batch = post(&mut theirs, Writer(2));
    mine.receive(1, batch).expect("the next number");
    mine.selections()[0]
}

#[test]
fn a_selection_keeps_its_text_and_a_caret_stays_before_what_is_put_at_it() {
    let text = "SELECT 1\nSELECT x";
    assert_eq!(after_remote(text, span(9, 15), 0, 0, "-- a\n"), span(14, 20));
    assert_eq!(after_remote(text, span(15, 9), 0, 0, "-- a\n"), span(20, 14));
    assert_eq!(after_remote(text, span(9, 15), 9, 0, "ab"), span(11, 17));
    assert_eq!(after_remote(text, span(9, 15), 15, 0, "ab"), span(9, 15));
    assert_eq!(after_remote(text, span(9, 9), 9, 0, "ab"), span(9, 9));
    assert_eq!(after_remote(text, span(9, 15), 11, 2, "ab"), span(9, 15));
    assert_eq!(after_remote(text, span(9, 15), 7, 10, "ab"), span(9, 9));
    assert_eq!(after_remote(text, span(17, 17), 0, 17, ""), span(0, 0));
}

#[test]
fn a_cursor_for_a_newer_text_waits_for_it() {
    let (mut mine, mut theirs) = (join(1, "ab"), join(2, "ab"));
    type_at(&mut theirs, 2, "cd");
    let batch = post(&mut theirs, Writer(2));
    theirs.receive(1, batch.clone()).expect("the next number");
    let cursor = theirs.presence([0; 32]).expect("nothing waits");
    assert_eq!((cursor.at, &cursor.selections[..]), (1, &[span(4, 4)][..]));
    assert_eq!(mine.meet(Writer(2), cursor), Ok(Met::NotCompared));
    assert_eq!(mine.cursors().count(), 0);
    let batch = Incoming {
        batch: batch.batch.map(|mut batch| {
            batch.selections.clear();
            batch
        }),
        ..batch
    };
    type_at(&mut mine, 0, "x");
    let applied = mine.receive(1, batch).expect("the next number");
    assert_eq!(mine.cursors().count(), 0);
    meet_due(&mut mine, applied);
    assert_eq!(mine.cursors().collect::<Vec<_>>(), [(Writer(2), &[span(5, 5)][..])]);
    mine.drop_cursor(Writer(2));
    assert_eq!(mine.cursors().count(), 0);
}

#[test]
fn typing_brings_its_caret_and_presence_waits_for_the_typing() {
    let (mut mine, mut theirs) = (join(1, "ab"), join(2, "ab"));
    type_at(&mut theirs, 1, "XY");
    assert_eq!(theirs.presence([0; 32]), None);
    let batch = post(&mut theirs, Writer(2));
    assert_eq!(theirs.presence([0; 32]), None);
    type_at(&mut mine, 0, "--");
    deliver(&mut [&mut mine, &mut theirs], 1, &batch);
    let presence = theirs.presence([7; 32]).expect("nothing waits");
    assert_eq!((presence.at, presence.chain), (1, [7; 32]));
    assert_eq!(presence.selections, [span(3, 3)]);
    assert_eq!(mine.text(), "--aXYb");
    assert_eq!(mine.cursors().collect::<Vec<_>>(), [(Writer(2), &[span(5, 5)][..])]);
}

#[test]
fn a_caret_that_comes_with_typing_moves_past_what_was_numbered_before() {
    let (mut mine, mut theirs) = (join(1, "ab"), join(2, "ab"));
    type_at(&mut mine, 0, "--");
    type_at(&mut theirs, 1, "XY");
    let (first, second) = (post(&mut mine, Writer(1)), post(&mut theirs, Writer(2)));
    deliver(&mut [&mut mine, &mut theirs], 1, &first);
    deliver(&mut [&mut mine, &mut theirs], 2, &second);
    assert_eq!(mine.text(), "--aXYb");
    assert_eq!(mine.cursors().collect::<Vec<_>>(), [(Writer(2), &[span(5, 5)][..])]);
}

// The server can show one again as often as it likes, also after its writer left.
#[test]
fn an_old_cursor_message_is_left_out() {
    let (mut mine, mut theirs) = (join(1, "abcd"), join(2, "abcd"));
    theirs.select(&[span(1, 1)]);
    let old = theirs.presence([0; 32]).expect("nothing waits");
    theirs.select(&[span(3, 3)]);
    let new = theirs.presence([0; 32]).expect("nothing waits");
    assert_eq!((old.count, new.count), (1, 2));
    assert_eq!(mine.meet(Writer(2), new.clone()), Ok(Met::Same));
    for again in [&old, &new] {
        assert_eq!(mine.meet(Writer(2), again.clone()), Ok(Met::NotCompared));
        assert_eq!(mine.cursors().collect::<Vec<_>>(), [(Writer(2), &[span(3, 3)][..])]);
    }
    mine.drop_cursor(Writer(2));
    assert_eq!(mine.meet(Writer(2), new), Ok(Met::NotCompared));
    assert_eq!(mine.cursors().count(), 0);
}

// It waits for a text that isn't here, and the person leaves meanwhile. Shown again, it is an old one.
#[test]
fn a_message_that_waited_does_not_come_back_after_its_writer_left() {
    let (mut mine, mut theirs) = (join(1, "ab"), join(2, "ab"));
    type_at(&mut theirs, 2, "c");
    let batch = post(&mut theirs, Writer(2));
    let second = {
        deliver(&mut [&mut theirs], 1, &batch);
        theirs.presence([0; 32]).expect("nothing waits");
        theirs.presence([0; 32]).expect("nothing waits")
    };
    let first = Presence {
        count: 1,
        ..second.clone()
    };
    assert_eq!(mine.meet(Writer(2), second.clone()), Ok(Met::NotCompared));
    assert_eq!(mine.meet(Writer(2), first), Ok(Met::NotCompared));
    let mut there = mine.clone();
    let due = there.receive(1, batch.clone()).expect("the next number").due;
    assert_eq!(due, [(Writer(2), second.clone())]);
    mine.drop_cursor(Writer(2));
    assert_eq!(mine.meet(Writer(2), second), Ok(Met::NotCompared));
    assert_eq!(mine.receive(1, batch).expect("the next number").due, []);
}

// Someone leaves right after typing, and the message is here before the batch.
#[test]
fn a_caret_goes_at_once_when_its_writer_leaves() {
    let mut mine = join(1, "ab");
    meet(&mut mine, Writer(2), 0, vec![span(1, 1)]);
    assert_eq!(mine.cursors().count(), 1);
    let gone = Presence {
        count: u64::from(u32::MAX),
        at: 1,
        chain: [0; 32],
        text: [0; 32],
        selections: Vec::new(),
        gone: true,
    };
    assert_eq!(mine.meet(Writer(2), gone), Ok(Met::NotCompared));
    assert_eq!(mine.cursors().count(), 0);
}

#[test]
fn a_session_that_starts_again_counts_on_above_all_it_said() {
    let (mut mine, mut theirs) = (join(1, "ab"), join(2, "ab"));
    let mut last = 0;
    for _ in 0..3 {
        let first = theirs.presence([0; 32]).expect("nothing waits");
        let stored = theirs.state().write();
        let second = theirs.presence([0; 32]).expect("nothing waits");
        assert!(first.count > last && second.count > first.count);
        last = second.count;
        for presence in [first, second] {
            assert_eq!(mine.meet(Writer(2), presence), Ok(Met::Same));
        }
        assert_eq!(theirs.state().write(), stored);
        theirs = Session::restore(State::read(&stored).expect("a state of ours"), hash).expect("a state of ours");
        assert_eq!(theirs.state().write(), stored);
    }
}

#[test]
fn a_session_with_no_count_left_says_nothing_more() {
    let mut state = join(1, "ab").state();
    state.said = MAX_NUMBER;
    let mut session = Session::restore(state.clone(), hash).expect("a state of ours");
    assert_eq!(session.presence([0; 32]), None);
    state.said += 1;
    assert!(Session::restore(state, hash).is_err());
}

#[test]
fn the_list_of_counts_does_not_grow_for_good() {
    let mut heard = Heard::default();
    assert!(!heard.is_new(Writer(0), 0));
    let most = 16 * MAX_CURSORS as u128;
    for id in 0..=most {
        assert!(heard.is_new(Writer(id), 1));
        assert!(!heard.is_new(Writer(id), 1));
    }
    assert!(!heard.is_new(Writer(most), 1));
    assert!(heard.is_new(Writer(0), 1), "the first one had to make room");
}

// A message that comes late, for an old text, has to end where one that came in time was moved to.
#[test]
fn a_late_cursor_ends_where_an_early_one_was_moved_to() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let base = "SELECT id FROM people";
        let (mut early, mut late, mut writer) = (join(1, base), join(2, base), join(3, base));
        let at = rng.below(10) as u64;
        let mut cursor = Vec::new();
        for number in 1..=20 {
            if number == at + 1 {
                let length = writer.text().len();
                let (anchor, head) = (rng.between(0, length) as u32, rng.between(0, length) as u32);
                cursor = vec![span(anchor, head)];
                meet(&mut early, Writer(9), at, cursor.clone());
            }
            let length = writer.text().len();
            let start = rng.between(0, length);
            let edit = Edit::new(start as u32, rng.below(4).min(length - start) as u32, "xy");
            writer.edited(&[edit], &[], UndoStep::New).expect("an edit in the text");
            let batch = post(&mut writer, Writer(3));
            deliver(&mut [&mut early, &mut late, &mut writer], number, &batch);
        }
        meet(&mut late, Writer(9), at, cursor);
        assert_eq!(
            early.cursors().collect::<Vec<_>>(),
            late.cursors().collect::<Vec<_>>(),
            "seed {seed}"
        );
    }
}

#[test]
fn cursors_nobody_can_place_are_left_out() {
    let mut mine = join(1, "😀");
    meet(&mut mine, Writer(2), 0, vec![span(0, 99)]);
    meet(&mut mine, Writer(1), 0, vec![span(0, 0)]);
    assert_eq!(mine.cursors().count(), 0);
    meet(&mut mine, Writer(2), 0, vec![span(1, 1)]);
    assert_eq!(mine.cursors().collect::<Vec<_>>(), [(Writer(2), &[span(0, 0)][..])]);
    for id in 0..2 * MAX_CURSORS as u128 {
        meet(&mut mine, Writer(id + 10), 0, vec![span(0, 0)]);
        meet(&mut mine, Writer(id + 1000), 5, vec![span(0, 0)]);
    }
    assert!(mine.cursors().count() <= MAX_CURSORS);
}

// An editor with a word open in an input method asks first, and a batch can wait until the word is done.
#[test]
fn a_batch_can_be_asked_whether_it_touches_a_word() {
    let (mut mine, mut theirs) = (join(1, "one two three"), join(2, "one two three"));
    replace(&mut theirs, 4, 3, "2");
    let batch = post(&mut theirs, Writer(2));
    type_at(&mut mine, 0, "-- ");
    let before = mine.state();
    for (word, touches) in [
        (7..=10, true),
        (10..=12, true),
        (0..=7, true),
        (0..=6, false),
        (11..=16, false),
    ] {
        assert_eq!(mine.touches(&batch, word.clone()), touches, "{word:?}");
    }
    assert_eq!(mine.state(), before);
    let ours = post(&mut mine, Writer(1));
    assert!(!mine.touches(&ours, 0..=16));
}

#[test]
fn selections_in_one_message_move_as_each_would_alone() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let (mut mine, mut theirs) = (join(1, "abcdefgh"), join(2, "abcdefgh"));
        let all: Vec<Selection> = (0..5).map(|_| span(rng.below(9) as u32, rng.below(9) as u32)).collect();
        for (id, selection) in (10..).zip(&all) {
            meet(&mut mine, Writer(id), 0, vec![*selection]);
        }
        meet(&mut mine, Writer(9), 0, all);
        for number in 1..=4 {
            let length = theirs.text().len();
            let start = rng.between(0, length);
            replace(&mut theirs, start as u32, rng.below(4).min(length - start) as u32, "xy");
            let batch = post(&mut theirs, Writer(2));
            deliver(&mut [&mut mine, &mut theirs], number, &batch);
        }
        let mut cursors = mine.cursors().filter(|(writer, _)| *writer != Writer(2));
        let together = cursors.next().expect("the message with all of them").1;
        let alone: Vec<Selection> = cursors.map(|(_, selections)| selections[0]).collect();
        assert_eq!(together, alone, "seed {seed}");
    }
}
