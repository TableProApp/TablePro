use live_text::limits::{FORMAT, MAX_BEHIND, MAX_EDITS, MAX_PLACING};
use live_text::{
    Batch, Change, Delivery, Edit, Incoming, JoinError, Met, Purpose, ReadError, ReceiveError, Refusal, SendError,
    Session, State, StateError, UndoStep, Writer,
};

use crate::support::{apply, deliver, hash, post, type_at, units};

const ME: Writer = Writer(1);
const OTHER: Writer = Writer(2);

fn session(me: Writer, text: &str) -> Session {
    Session::join(me, hash, FORMAT, 0, text).expect("a text that opens")
}

fn mark(after: u64) -> Incoming {
    let batch = Batch {
        mark: true,
        ..Batch::default()
    };
    Incoming {
        from: OTHER,
        count: 0,
        after,
        mark: true,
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
    mine.refused(1, Refusal::Behind { from: 2 });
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
    for count in 1..=2 {
        post(&mut mine, ME);
        mine.refused(count, Refusal::Behind { from: 0 });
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
        Session::join(ME, hash, newer, 0, "SELECT 1").err(),
        Some(JoinError::UnknownFormat)
    );
    assert_eq!(
        Session::join(ME, hash, FORMAT, u64::MAX, "").err(),
        Some(JoinError::BadPosition)
    );
    let mut state = session(ME, "SELECT 1").state();
    state.format = newer;
    assert_eq!(Session::restore(state, hash).err(), Some(StateError::UnknownFormat));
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
    assert_eq!(
        mine.receive(2, mark(0)).map_err(ReceiveError::code),
        Err("live_text.out_of_order")
    );
    assert_eq!(
        mine.receive(0, mark(0)).map_err(ReceiveError::code),
        Err("live_text.out_of_order")
    );
    let error = ReceiveError::OutOfOrder { expected: 1 };
    assert_eq!(mine.receive(2, mark(0)), Err(error));
    assert_eq!(mine.position(), 0);
}

#[test]
fn a_snapshot_is_taken_at_a_mark_only() {
    let (mut mine, mut theirs) = (session(ME, "a"), session(OTHER, "a"));
    type_at(&mut mine, 1, "b");
    let batch = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 1, &batch);
    assert_eq!(theirs.snapshot_text(true), None);
    type_at(&mut theirs, 2, "typing");
    assert!(theirs.send(Purpose::Mark).expect("a mark").expect("a mark").batch.mark);
    theirs.receive(2, mark(1)).expect("the next number");
    assert_eq!(theirs.snapshot_text(true).as_deref(), Some("ab"));
    assert_eq!(theirs.delivery(), Delivery::Waiting);
}

// Writes are paused, or the server is busy. That says nothing about the batch.
#[test]
fn a_server_that_says_later_never_stops_the_sending() {
    let (mut mine, mut theirs) = (session(ME, ""), session(OTHER, ""));
    type_at(&mut mine, 0, "abc");
    let batch = post(&mut mine, ME);
    let on_its_way = mine.state();
    for _ in 0..10 {
        mine.refused(batch.count, Refusal::Later);
        assert_eq!(mine.state(), on_its_way);
        assert_eq!(mine.send(Purpose::Typing), Ok(None));
    }
    deliver(&mut [&mut mine, &mut theirs], 1, &batch);
    assert_eq!((mine.delivery(), theirs.text().as_str()), (Delivery::UpToDate, "abc"));

    type_at(&mut mine, 3, "d");
    for delivery in [Delivery::Waiting, Delivery::Stopped] {
        let batch = post(&mut mine, ME);
        mine.refused(batch.count, Refusal::Later);
        mine.refused(batch.count, Refusal::ThisBatch);
        assert_eq!(mine.delivery(), delivery);
    }
}

// The person lost their role with a batch on its way. Whether it got a number shows once the old session has read to
// where the server ended it, so a new one can send what is left without sending anything twice.
#[test]
fn a_new_session_takes_over_what_the_ended_one_did_not_get_in() {
    for numbered in [true, false] {
        let (mut old, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
        deliver(&mut [&mut old, &mut theirs], 1, &mark(0));
        type_at(&mut old, 2, "!");
        let batch = post(&mut old, ME);
        type_at(&mut old, 3, "?");
        old.refused(batch.count, Refusal::Later);
        assert_eq!(old.send(Purpose::Typing), Ok(None));

        type_at(&mut theirs, 0, "x");
        let mut log = vec![post(&mut theirs, OTHER)];
        log.extend(numbered.then_some(batch));
        let mut new = Session::join(Writer(3), hash, FORMAT, 1, "ab").expect("a text that opens");
        for (number, incoming) in (2..).zip(&log) {
            deliver(&mut [&mut old, &mut theirs, &mut new], number, incoming);
        }
        assert_eq!(old.text(), "xab!?");
        assert_eq!(old.delivery() == Delivery::OnItsWay, !numbered);
        assert_eq!(new.text(), old.state().text);
        let left = Change::between(&old.state().text, &old.text()).expect("texts of ours");
        new.edited(&left.edits(), &[], UndoStep::New)
            .expect("an edit in the text");
        let batch = post(&mut new, Writer(3));
        deliver(&mut [&mut new, &mut theirs], 2 + log.len() as u64, &batch);
        assert_eq!((new.text().as_str(), theirs.text().as_str()), ("xab!?", "xab!?"));
    }
}

// It came too soon, and typing goes on without it. Then it comes in all the same: the server had lost its own answer,
// or lied.
#[test]
fn a_refused_mark_that_got_a_number_after_all_does_no_harm() {
    let (mut mine, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
    let refused = mine.send(Purpose::Mark).expect("a mark").expect("a mark");
    mine.refused(refused.count, Refusal::ThisBatch);
    assert_eq!(mine.delivery(), Delivery::UpToDate);
    type_at(&mut mine, 2, "!");
    let batch = post(&mut mine, ME);
    assert!(batch.count > refused.count);
    let late = Incoming {
        from: ME,
        count: refused.count,
        ..mark(refused.after)
    };
    deliver(&mut [&mut mine, &mut theirs], 1, &late);
    assert_eq!((mine.text().as_str(), mine.delivery()), ("ab!", Delivery::OnItsWay));
    assert_eq!(mine.snapshot_text(true).as_deref(), Some("ab"));
    deliver(&mut [&mut mine, &mut theirs], 2, &batch);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("ab!", "ab"));
    let again = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 3, &again);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("ab!", "ab!"));
}

// The server only sees that it is a mark, and refuses what was written before it. So the devices have to go by the
// same.
#[test]
fn a_mark_that_is_noise_moves_the_window_too() {
    let (mut mine, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
    type_at(&mut mine, 2, "!");
    let batch = post(&mut mine, ME);
    let edit = Batch {
        change: Change::from_edits(2, &[Edit::new(0, 0, "z")]).expect("an edit in the text"),
        ..Batch::default()
    };
    for (number, noise) in [(1, None), (2, Some(edit))] {
        let noise = Incoming {
            batch: noise,
            ..mark(number - 1)
        };
        for session in [&mut mine, &mut theirs] {
            assert!(!session.receive(number, noise.clone()).expect("the next number").counted);
            assert_eq!(session.snapshot_text(true).as_deref(), Some("ab"));
        }
    }
    let mut late = Session::join(Writer(3), hash, FORMAT, 2, "ab").expect("a text that opens");
    for session in [&mut mine, &mut theirs, &mut late] {
        assert!(!session.receive(3, batch.clone()).expect("the next number").counted);
    }
    assert_eq!((mine.text().as_str(), late.text().as_str()), ("ab!", "ab"));
    assert_eq!((mine.state().floor, late.state().history), (2, theirs.state().history));
}

#[test]
fn a_mark_the_server_was_not_told_of_is_empty_and_moves_nothing() {
    let (mut mine, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
    type_at(&mut mine, 2, "!");
    let batch = post(&mut mine, ME);
    let hidden = Incoming { mark: false, ..mark(0) };
    for session in [&mut mine, &mut theirs] {
        assert!(!session.receive(1, hidden.clone()).expect("the next number").counted);
        assert_eq!(session.snapshot_text(true), None);
        assert!(session.receive(2, batch.clone()).expect("the next number").counted);
        assert_eq!(session.text(), "ab!");
    }
}

// Two tabs, or a member's own app, with one session id. The server has to keep that from happening.
#[test]
fn a_batch_under_our_id_that_we_did_not_send_is_someone_else_s() {
    let (mut mine, mut theirs) = (session(ME, ""), session(OTHER, ""));
    type_at(&mut mine, 0, "abc");
    let batch = post(&mut mine, ME);
    let mut twin = session(ME, "");
    type_at(&mut twin, 0, "x");
    let mut other = post(&mut twin, ME);
    other.count = 9;
    deliver(&mut [&mut mine, &mut theirs], 1, &other);
    assert_eq!(mine.delivery(), Delivery::OnItsWay);
    // Ours was written before it, so it comes back and goes out again.
    deliver(&mut [&mut mine, &mut theirs], 2, &batch);
    assert_eq!(theirs.text(), "x");
    let again = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 3, &again);
    assert_eq!((mine.text().len(), mine.text()), (4, theirs.text()));
}

#[test]
fn a_late_refusal_of_an_earlier_batch_says_nothing_about_this_one() {
    let (mut mine, mut theirs) = (session(ME, ""), session(OTHER, ""));
    type_at(&mut mine, 0, "abc");
    let first = post(&mut mine, ME);
    mine.refused(first.count, Refusal::Behind { from: 1 });
    deliver(&mut [&mut mine, &mut theirs], 1, &mark(0));
    let second = post(&mut mine, ME);
    mine.refused(first.count, Refusal::Behind { from: 1 });
    assert_eq!(mine.delivery(), Delivery::OnItsWay);
    deliver(&mut [&mut mine, &mut theirs], 2, &second);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("abc", "abc"));
    assert_eq!(mine.delivery(), Delivery::UpToDate);
}

#[test]
fn taking_everything_back_while_a_batch_is_on_its_way_starts_the_count_over() {
    let mut mine = session(ME, "");
    type_at(&mut mine, 0, "a");
    for count in 1..=2 {
        post(&mut mine, ME);
        if count == 2 {
            mine.undo();
        }
        mine.refused(count, Refusal::Behind { from: 0 });
    }
    assert_eq!((mine.text().as_str(), mine.delivery()), ("", Delivery::UpToDate));
    type_at(&mut mine, 0, "b");
    assert_eq!(mine.delivery(), Delivery::Waiting);
}

#[test]
fn a_stop_outlives_a_restart_and_ends_when_the_person_asks() {
    let (mut mine, mut theirs) = (session(ME, "ab"), session(OTHER, "ab"));
    type_at(&mut mine, 2, "!");
    post_behind_a_mark(&mut mine, &mut theirs);
    post_behind_a_mark(&mut mine, &mut theirs);
    let state = State::read(&mine.state().write()).expect("a state of ours");
    let mut mine = Session::restore(state, hash).expect("a state of ours");
    assert_eq!(mine.send(Purpose::Typing), Err(SendError::Stopped));
    mine.resume();
    let batch = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 5, &batch);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("ab!", "ab!"));
}

// The first part alone would be over 512 KiB, so what goes away goes first.
#[test]
fn a_long_change_in_parts_never_makes_the_text_too_long() {
    let base = "a".repeat(300_000);
    let (mut mine, mut theirs) = (session(ME, &base), session(OTHER, &base));
    let edits = [Edit::new(0, 0, &"b".repeat(290_000)), Edit::new(5_000, 295_000, "")];
    mine.edited(&edits, &[], UndoStep::New).expect("an edit in the text");
    let mut number = 0;
    while mine.delivery() != Delivery::UpToDate {
        number += 1;
        let batch = post(&mut mine, ME);
        for session in [&mut mine, &mut theirs] {
            assert!(session.receive(number, batch.clone()).expect("the next number").counted);
        }
    }
    assert_eq!(number, 3);
    assert!(mine.text() == theirs.text() && theirs.text() == "b".repeat(290_000) + &"a".repeat(5_000));
}

// The session waits for its batch before it writes the next one, so whoever does not is up to something.
#[test]
fn a_batch_never_passes_one_of_its_own_session() {
    let mut mine = session(ME, "ab");
    let mut twins = [session(OTHER, "ab"), session(OTHER, "ab")];
    let batches = twins.each_mut().map(|twin| {
        type_at(twin, 1, "x");
        post(twin, OTHER)
    });
    let counted = [1, 2].map(|number| {
        let batch = batches[number as usize - 1].clone();
        mine.receive(number, batch).expect("the next number").counted
    });
    assert_eq!((counted, mine.text().as_str()), ([true, false], "axb"));
}

#[test]
fn a_batch_that_costs_too_much_to_place_is_empty() {
    // Each of the 100 it passes counts once for every edit in it and in all of them.
    let most = MAX_PLACING / 100 - 100;
    assert!(most > MAX_EDITS);
    let mut mine = session(ME, &"a".repeat(10_000));
    let many = |count: usize| {
        let edits: Vec<Edit> = (0..count).map(|at| Edit::new(2 * at as u32, 1, "b")).collect();
        Some(Batch {
            change: Change::from_edits(10_000, &edits).expect("edits in order"),
            ..Batch::default()
        })
    };
    let mut receive = |number: u64, from: u128, after: u64, batch: Option<Batch>| {
        let incoming = Incoming {
            from: Writer(from),
            count: number,
            after,
            mark: false,
            batch,
        };
        mine.receive(number, incoming).expect("the next number").counted
    };
    assert!(receive(1, 10, 0, many(4096)));
    assert!(receive(2, 11, 1, many(4096)));
    for number in 3..=100 {
        assert!(receive(number, 12 + u128::from(number), number - 1, many(1)));
    }
    let left = most - 2 * 4096;
    assert!(!receive(101, 1000, 0, many(left + 3)));
    assert!(receive(102, 1001, 1, many(left)));
}

// The format has no member for it: the batch names the text it brings in as `saving` does, and that is what a device
// looks for before it brings in a saved text itself.
#[test]
fn a_text_saved_outside_comes_in_once_and_for_everyone_alike() {
    let base = "SELECT 1\nFROM a\n";
    let saved = "SELECT 1\nFROM a\nWHERE x\n";
    let (mut mine, mut theirs) = (session(ME, base), session(OTHER, base));
    type_at(&mut mine, 8, "0");
    let change = Change::between(base, saved).expect("texts of ours");
    let adopt = |session: &mut Session, from| {
        let outgoing = session
            .adopt(&change, hash(saved.as_bytes()), 0)
            .expect("it may send")?;
        assert_eq!(outgoing.batch.saving, Some(hash(saved.as_bytes())));
        Some(Incoming {
            from,
            count: outgoing.count,
            after: outgoing.after,
            mark: false,
            batch: Batch::read(outgoing.batch.write().as_bytes()).ok(),
        })
    };
    let (first, second) = (adopt(&mut mine, ME), adopt(&mut theirs, OTHER));
    let (first, second) = (
        first.expect("nothing is on its way"),
        second.expect("nothing is on its way"),
    );
    assert_eq!(mine.text(), "SELECT 10\nFROM a\n");
    let applied = mine.receive(1, first.clone()).expect("the next number");
    assert!(applied.counted && !applied.edits.is_empty());
    // The server takes one for each saved text.
    theirs.refused(second.count, Refusal::ThisBatch);
    theirs.receive(1, first).expect("the next number");
    assert_eq!((theirs.text().as_str(), theirs.delivery()), (saved, Delivery::UpToDate));
    let batch = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 2, &batch);
    assert_eq!(mine.text(), "SELECT 10\nFROM a\nWHERE x\n");
    assert_eq!(mine.text(), theirs.text());

    let word = 0..=mine.text().len() as u32;
    let mut late = session(Writer(3), base);
    let own = adopt(&mut late, Writer(3)).expect("nothing is on its way");
    assert!(late.touches(&own, word));
}

// It is not in our own text, so nothing of it is left when it does not count. The log does not have the saved text
// then, and it can be sent again, by someone who has read that and whose text matched someone's.
#[test]
fn an_adopted_text_that_does_not_count_can_be_sent_again() {
    let saved = "SELECT b, a";
    let change = Change::between("SELECT a", saved).expect("texts of ours");
    let (mut mine, mut theirs) = (session(ME, "SELECT a"), session(OTHER, "SELECT a"));
    let mut results = Vec::new();
    for (number, before) in [(2, 0), (3, 2)] {
        if before > 0 {
            assert_eq!(mine.adopt(&change, hash(saved.as_bytes()), before), Ok(None));
            let presence = theirs.presence([0; 32]).expect("nothing waits");
            assert_eq!(mine.meet(OTHER, presence), Ok(Met::Same));
            assert_eq!(mine.adopt(&change, hash(saved.as_bytes()), before + 1), Ok(None));
        }
        let outgoing = mine
            .adopt(&change, hash(saved.as_bytes()), before)
            .expect("it may send")
            .expect("nothing is on its way");
        let batch = Incoming {
            from: ME,
            count: outgoing.count,
            after: outgoing.after,
            mark: false,
            batch: Some(outgoing.batch),
        };
        if number == 2 {
            deliver(&mut [&mut mine, &mut theirs], 1, &mark(0));
        }
        for session in [&mut mine, &mut theirs] {
            let applied = session.receive(number, batch.clone()).expect("the next number");
            results.push((applied.counted, applied.saving));
        }
        assert_eq!(mine.delivery(), Delivery::UpToDate);
    }
    let in_the_log = (true, Some(hash(saved.as_bytes())));
    assert_eq!(results, [(false, None), (false, None), in_the_log, in_the_log]);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), (saved, saved));
}

// An app that stored nothing before it sent. The server takes a count once, so the next batch needs a new one.
#[test]
fn a_state_older_than_the_last_send_goes_on_behind_it() {
    let (mut mine, mut theirs) = (session(ME, ""), session(OTHER, ""));
    let old = mine.state();
    type_at(&mut mine, 0, "one");
    let batch = post(&mut mine, ME);
    let mut mine = Session::restore(old, hash).expect("a state of ours");
    deliver(&mut [&mut mine, &mut theirs], 1, &batch);
    type_at(&mut mine, 3, " two");
    let next = post(&mut mine, ME);
    assert!(next.count > batch.count);
    deliver(&mut [&mut mine, &mut theirs], 2, &next);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("one two", "one two"));

    let mut far = mark(2);
    (far.from, far.count) = (ME, u64::MAX);
    deliver(&mut [&mut mine, &mut theirs], 3, &far);
    type_at(&mut mine, 0, "x");
    let next = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 4, &next);
    assert_eq!(theirs.text(), "xone two");
}

// What goes away went first, and then someone else took the room.
#[test]
fn inserts_that_no_longer_fit_say_so_and_stay_here() {
    let base = "a".repeat(300_000);
    let (mut mine, mut theirs) = (session(ME, &base), session(OTHER, &base));
    let edits = [Edit::new(0, 0, &"b".repeat(290_000)), Edit::new(5_000, 295_000, "")];
    mine.edited(&edits, &[], UndoStep::New).expect("an edit in the text");
    let batch = post(&mut mine, ME);
    deliver(&mut [&mut mine, &mut theirs], 1, &batch);
    type_at(&mut theirs, 0, &"c".repeat(6_000));
    let batch = post(&mut theirs, OTHER);
    deliver(&mut [&mut mine, &mut theirs], 2, &batch);
    assert_eq!(mine.send(Purpose::Typing), Err(SendError::TooLong));
    assert_eq!(mine.delivery(), Delivery::Waiting);
    assert_eq!((mine.text().len(), theirs.text().len()), (301_000, 11_000));
}

// It would come back empty for everyone, so it does not go out at all.
#[test]
fn a_saved_text_that_is_too_long_is_not_adopted() {
    let base = "a".repeat(400_000);
    let mut mine = session(ME, &base);
    let change = Change::from_edits(400_000, &[Edit::new(0, 0, &"b".repeat(200_000))]).expect("an edit in the text");
    assert_eq!(mine.adopt(&change, [1; 32], 0), Err(SendError::TooLong));
    assert_eq!(mine.delivery(), Delivery::UpToDate);
}
