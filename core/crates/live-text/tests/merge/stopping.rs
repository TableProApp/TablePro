use live_text::limits::{FORMAT, MAX_BEHIND};
use live_text::{Batch, Delivery, Incoming, JoinError, Purpose, ReadError, SendError, Session, StateError, Writer};

use crate::support::{apply, deliver, post, type_at, units};

const ME: Writer = Writer(1);
const OTHER: Writer = Writer(2);

fn session(me: Writer, text: &str) -> Session {
    Session::join(me, FORMAT, 0, text).expect("a text that opens")
}

fn mark(after: u64) -> Incoming {
    let batch = Batch {
        mark: true,
        ..Batch::default()
    };
    Incoming {
        from: OTHER,
        after,
        batch: Some(batch),
    }
}

// A server that numbers a batch written before a mark. Everyone takes it as empty.
fn post_behind_a_mark(mine: &mut Session, theirs: &mut Session) {
    let after = mine.position();
    let batch = post(mine, ME);
    assert_eq!(batch.after, after);
    deliver(&mut [mine, theirs], after + 1, &mark(after));
    for session in [mine, theirs] {
        let applied = session.receive(after + 2, batch.clone()).expect("the next number");
        assert!(!applied.counted);
        assert_eq!(applied.edits, []);
    }
}

#[test]
fn a_batch_that_came_back_is_built_again_on_the_text_as_it_is_now() {
    let (mut mine, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
    type_at(&mut mine, 2, "!");
    post_behind_a_mark(&mut mine, &mut theirs);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("ab!", "ab"));
    assert_eq!(mine.delivery(), Delivery::Waiting);

    type_at(&mut theirs, 0, "-- ");
    let batch = post(&mut theirs, OTHER);
    deliver(&mut [&mut mine, &mut theirs], 3, &batch);
    let again = post(&mut mine, ME);
    assert_eq!(again.after, 3);
    deliver(&mut [&mut mine, &mut theirs], 4, &again);
    assert_eq!(mine.text(), "-- ab!");
    assert_eq!(theirs.text(), "-- ab!");
    assert_eq!(mine.delivery(), Delivery::UpToDate);
}

#[test]
fn after_two_in_a_row_nothing_more_goes_out_and_the_text_stays() {
    let (mut mine, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
    type_at(&mut mine, 2, "!");
    post_behind_a_mark(&mut mine, &mut theirs);
    post_behind_a_mark(&mut mine, &mut theirs);
    assert_eq!(mine.delivery(), Delivery::Stopped);
    assert_eq!(mine.send(Purpose::Typing), Err(SendError::Stopped));
    assert_eq!(mine.send(Purpose::Saving([0; 32])), Err(SendError::Stopped));

    type_at(&mut mine, 3, "?");
    type_at(&mut theirs, 0, "x");
    let batch = post(&mut theirs, OTHER);
    let mut editor = units(&mine.text());
    apply(
        &mut editor,
        &mine.receive(5, batch.clone()).expect("the next number").edits,
    );
    deliver(&mut [&mut theirs], 5, &batch);
    assert_eq!(mine.text(), "xab!?");
    assert_eq!(editor, units("xab!?"));
    assert_eq!(mine.delivery(), Delivery::Stopped);

    // Taking the text back leaves nothing to send, so typing can start over.
    while mine.undo().is_some() {}
    assert_eq!((mine.text(), mine.delivery()), (theirs.text(), Delivery::UpToDate));
    type_at(&mut mine, 0, "y");
    let batch = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 6, &batch);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("yxab", "yxab"));
}

// The log is what everyone has. If it holds something else under our name, our text waits to go out again.
#[test]
fn a_batch_of_ours_with_other_contents_counts_as_the_log_has_it() {
    let (mut mine, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
    type_at(&mut mine, 2, "!");
    post(&mut mine, ME);
    let mut twin = session(ME, "ab");
    type_at(&mut twin, 0, "?");
    let other = post(&mut twin, ME);
    deliver(&mut [&mut mine, &mut theirs], 1, &other);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("?ab!", "?ab"));
    let batch = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 2, &batch);
    assert_eq!(theirs.text(), "?ab!");
}

#[test]
fn a_batch_that_counts_starts_the_count_over() {
    let (mut mine, mut theirs) = (session(ME, ""), session(OTHER, ""));
    for number in [3, 6, 9] {
        type_at(&mut mine, 0, "a");
        post_behind_a_mark(&mut mine, &mut theirs);
        let batch = post(&mut mine, ME);
        deliver(&mut [&mut mine, &mut theirs], number, &batch);
    }
    assert_eq!(theirs.text(), "aaa");
}

#[test]
fn after_a_refusal_the_next_batch_waits_for_the_text_the_server_asks_for() {
    let (mut mine, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
    type_at(&mut mine, 2, "!");
    post(&mut mine, ME);
    mine.refused(2);
    type_at(&mut theirs, 0, "x");
    let batch = post(&mut theirs, OTHER);
    assert_eq!(mine.send(Purpose::Typing), Ok(None));
    deliver(&mut [&mut mine, &mut theirs], 1, &batch);
    assert_eq!(mine.send(Purpose::Typing), Ok(None));
    deliver(&mut [&mut mine, &mut theirs], 2, &mark(1));
    let batch = post(&mut mine, ME);
    assert_eq!(batch.after, 2);
    deliver(&mut [&mut mine, &mut theirs], 3, &batch);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("xab!", "xab!"));
}

#[test]
fn refusals_that_ask_for_nothing_newer_stop_it_too() {
    let mut mine = session(ME, "");
    type_at(&mut mine, 0, "a");
    for _ in 0..2 {
        post(&mut mine, ME);
        mine.refused(0);
    }
    assert_eq!(mine.delivery(), Delivery::Stopped);
    assert_eq!(mine.send(Purpose::Typing), Err(SendError::Stopped));
    assert_eq!(mine.text(), "a");
}

#[test]
fn a_batch_counts_up_to_500_behind() {
    for (between, counts) in [(MAX_BEHIND, true), (MAX_BEHIND + 1, false)] {
        let (mut mine, mut theirs, mut late) = (session(ME, ""), session(OTHER, ""), session(Writer(3), ""));
        type_at(&mut mine, 0, "z");
        let batch = post(&mut mine, ME);
        for number in 1..=between as u64 {
            type_at(&mut theirs, 0, "a");
            let batch = post(&mut theirs, OTHER);
            deliver(&mut [&mut mine, &mut theirs, &mut late], number, &batch);
        }
        for session in [&mut mine, &mut theirs, &mut late] {
            let applied = session
                .receive(between as u64 + 1, batch.clone())
                .expect("the next number");
            assert_eq!(applied.counted, counts);
        }
        assert_eq!(theirs.text(), late.text());
        assert_eq!(theirs.text().contains('z'), counts);
        assert_eq!(mine.delivery() == Delivery::UpToDate, counts);
        assert!(mine.text().contains('z'));
    }
}

#[test]
fn an_app_that_does_not_know_the_log_s_format_does_not_join() {
    let newer = FORMAT + 1;
    assert_eq!(
        Session::join(ME, newer, 0, "SELECT 1").err(),
        Some(JoinError::UnknownFormat)
    );
    assert_eq!(
        Session::join(ME, FORMAT, u64::MAX, "").err(),
        Some(JoinError::BadPosition)
    );
    let mut state = session(ME, "SELECT 1").state();
    state.format = newer;
    assert_eq!(Session::restore(state).err(), Some(StateError::UnknownFormat));
}

#[test]
fn a_batch_in_another_format_is_empty_for_everyone_in_the_log() {
    let known = br#"{"v":1,"c":[[0,0,"x"]]}"#;
    assert!(Batch::read(known).is_ok());
    for other in [
        &br#"{"v":2,"c":[[0,0,"x"]]}"#[..],
        br#"{"v":1,"c":[[0,0,"x"]],"new":1}"#,
        br#"{"v":1,"c":[[0,0,"x",2]]}"#,
    ] {
        assert!(matches!(Batch::read(other), Err(ReadError::Malformed { .. })));
    }
}

#[test]
fn numbers_come_in_order() {
    let mut mine = session(ME, "");
    assert_eq!(mine.receive(2, mark(0)).map_err(|error| error.expected), Err(1));
    assert_eq!(mine.receive(0, mark(0)).map_err(|error| error.expected), Err(1));
    assert_eq!(mine.position(), 0);
}

#[test]
fn a_snapshot_is_taken_at_a_mark_only() {
    let (mut mine, mut theirs) = (session(ME, "a"), session(OTHER, "a"));
    type_at(&mut mine, 1, "b");
    let batch = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 1, &batch);
    assert_eq!(theirs.snapshot_text(), None);
    type_at(&mut theirs, 2, "typing");
    assert!(theirs.send(Purpose::Mark).expect("a mark").expect("a mark").batch.mark);
    theirs.receive(2, mark(1)).expect("the next number");
    assert_eq!(theirs.snapshot_text().as_deref(), Some("ab"));
    assert_eq!(theirs.delivery(), Delivery::Waiting);
}
