use live_text::limits::{FORMAT, MAX_EDITS, MAX_MERGED_BYTES, MAX_TEXT_BYTES};
use live_text::{
    Delivery, Edit, EditError, Purpose, SendError, Session, TextError, UndoStep, Writer, with_plain_line_ends,
};

use crate::rng::Rng;
use crate::support::{apply, deliver, hash, post, replace, type_at, units};

fn open(text: &str) -> Session {
    Session::open(Writer(1), hash, text).expect("a text that opens")
}

fn join(id: u128, text: &str) -> Session {
    Session::join(Writer(id), hash, FORMAT, 0, text).expect("a text that opens")
}

fn half(at: u32, delete: u32, insert: &[u16]) -> Edit {
    Edit {
        at,
        delete,
        insert: insert.to_vec(),
    }
}

// Both ways to write each: nothing here may turn one into the other.
#[test]
fn text_of_every_kind_comes_through_as_it_was_typed() {
    let texts = [
        "😀",
        "🇻🇳",
        "👩‍👩‍👧",
        "é",
        "e\u{301}",
        "tiếng Việt",
        "tie\u{302}\u{301}ng Vie\u{323}\u{302}t",
        "\u{1}\t\"\\/",
        "\u{2028}",
    ];
    for text in texts {
        let (mut mine, mut theirs) = (join(1, "ab"), join(2, "ab"));
        type_at(&mut mine, 1, text);
        let batch = post(&mut mine, Writer(1));
        deliver(&mut [&mut mine, &mut theirs], 1, &batch);
        assert_eq!(theirs.text(), format!("a{text}b"));
        assert_eq!(mine.text(), theirs.text());
    }
}

#[test]
fn two_people_put_text_around_and_into_one_joined_letter() {
    let base = "e\u{301}";
    let (mut mine, mut theirs) = (join(1, base), join(2, base));
    replace(&mut mine, 1, 1, "");
    type_at(&mut theirs, 2, "\u{323}");
    let (first, second) = (post(&mut mine, Writer(1)), post(&mut theirs, Writer(2)));
    deliver(&mut [&mut mine, &mut theirs], 1, &first);
    deliver(&mut [&mut mine, &mut theirs], 2, &second);
    assert_eq!((mine.text().as_str(), theirs.text().as_str()), ("e\u{323}", "e\u{323}"));
}

#[test]
fn line_ends_are_converted_before_a_text_opens() {
    assert_eq!(with_plain_line_ends("a\r\nb\rc\n\r\n"), "a\nb\nc\n\n");
    assert_eq!(
        Session::open(Writer(1), hash, "a\r\nb").err(),
        Some(TextError::CarriageReturn)
    );
    assert_eq!(Session::open(Writer(1), hash, "a\0b").err(), Some(TextError::Nul));
    let mut session = open("ab");
    for (insert, error) in [("\r\n", TextError::CarriageReturn), ("\0", TextError::Nul)] {
        let edited = session.edited(&[Edit::new(1, 0, insert)], &[], UndoStep::New);
        assert_eq!(edited, Err(EditError::Text(error)));
    }
    assert_eq!((session.text().as_str(), session.can_undo()), ("ab", false));
}

// 😀 is D83D DE00, and 😁 is D83D DE01.
#[test]
fn an_edit_that_cuts_a_pair_is_widened_and_the_editor_corrected() {
    let cases: [(&[Edit], &str, usize); 5] = [
        (&[half(2, 1, &[0xDE01])], "a😁b", 0),
        (&[half(2, 1, &[])], "ab", 1),
        (&[half(1, 1, &[])], "ab", 1),
        (&[half(2, 0, &[0x78])], "a😀xb", 1),
        (&[half(1, 1, &[]), half(2, 1, &[0x78])], "axb", 0),
    ];
    for (edits, expected, corrected) in cases {
        let mut session = open("a😀b");
        let mut editor = units("a😀b");
        apply(&mut editor, edits);
        let corrections = session.edited(edits, &[], UndoStep::New).expect("an edit in the text");
        assert_eq!(corrections.len(), corrected, "{edits:?}");
        apply(&mut editor, &corrections);
        assert_eq!(session.text(), expected, "{edits:?}");
        assert_eq!(editor, units(expected), "{edits:?}");
        session.undo();
        assert_eq!(session.text(), "a😀b");
    }
    let lone = open("a😀b").edited(&[half(0, 0, &[0xD83D])], &[], UndoStep::New);
    assert_eq!(lone, Err(EditError::Text(TextError::LoneSurrogate)));
}

#[test]
fn whatever_an_editor_cuts_it_ends_with_our_text() {
    let mut refused = 0;
    for seed in 0..5000 {
        let mut rng = Rng(seed);
        let base = "😀😁a🇻🇳";
        let mut session = open(base);
        let mut editor = units(base);
        for _ in 0..6 {
            let mut edits = Vec::new();
            let mut at = 0;
            for _ in 0..rng.between(1, 3) {
                let start = rng.between(at, editor.len());
                let delete = rng.below(4).min(editor.len() - start);
                let insert = *rng.pick(&[&[][..], &[0x78], &[0xD83D], &[0xDE00], &[0xD83D, 0xDE02]]);
                edits.push(half(start as u32, delete as u32, insert));
                at = start + delete;
            }
            let before = session.text();
            let mut edited = editor.clone();
            apply(&mut edited, &edits);
            match session.edited(&edits, &[], UndoStep::New) {
                Ok(corrections) => {
                    apply(&mut edited, &corrections);
                    editor = edited;
                }
                Err(error) => {
                    assert_eq!(error, EditError::Text(TextError::LoneSurrogate));
                    assert_eq!(session.text(), before);
                    refused += 1;
                }
            }
            assert_eq!(editor, units(&session.text()), "seed {seed}");
        }
    }
    assert!(refused > 0);
}

#[test]
fn edits_out_of_order_or_out_of_the_text_are_refused() {
    let mut session = open("abc");
    for edits in [
        vec![Edit::new(4, 0, "x")],
        vec![Edit::new(2, 2, "")],
        vec![Edit::new(2, 1, ""), Edit::new(1, 1, "")],
        vec![Edit::new(0, 2, ""), Edit::new(1, 1, "")],
        vec![Edit::new(1, u32::MAX, "")],
    ] {
        let edited = session.edited(&edits, &[], UndoStep::New);
        assert_eq!(edited, Err(EditError::BadPosition), "{edits:?}");
    }
    assert_eq!(session.text(), "abc");
}

#[test]
fn a_text_over_the_limit_does_not_open_and_does_not_go_out_until_it_shrinks() {
    let most = "é".repeat(MAX_TEXT_BYTES / 2);
    assert_eq!(
        Session::open(Writer(1), hash, &format!("{most}a")).err(),
        Some(TextError::TooLong)
    );
    let mut session = open(&most);
    type_at(&mut session, 0, "a");
    assert_eq!(session.send(Purpose::Typing), Err(SendError::TooLong));
    replace(&mut session, 0, 3, "");
    assert!(session.send(Purpose::Typing).expect("a shorter text").is_some());
    let paste = Edit::new(0, 0, &"a".repeat(MAX_MERGED_BYTES));
    let edited = session.edited(&[paste], &[], UndoStep::New);
    assert_eq!(edited, Err(EditError::Text(TextError::TooLong)));
}

// Three people within the limit pass the second one together. The last batch goes back to its writer.
#[test]
fn merging_past_the_second_limit_counts_as_empty_and_loses_nothing() {
    let most = MAX_TEXT_BYTES - 5000;
    let mut people = [join(1, ""), join(2, ""), join(3, "")];
    let mut batches = Vec::new();
    for (index, person) in people.iter_mut().enumerate() {
        type_at(person, 0, &["a", "b", "c"][index].repeat(most));
        batches.push(post(person, Writer(index as u128 + 1)));
    }
    let counted: Vec<Vec<bool>> = people
        .iter_mut()
        .map(|person| {
            let taken = batches
                .iter()
                .zip(1..)
                .map(|(batch, number)| person.receive(number, batch.clone()));
            taken.map(|applied| applied.expect("the next number").counted).collect()
        })
        .collect();
    assert_eq!(counted, vec![vec![true, true, false]; 3]);
    assert_eq!(people[0].text().len(), 2 * most);
    assert_eq!(people[0].text(), people[1].text());
    assert_eq!(people[2].text().len(), 3 * most);
    assert_eq!(people[2].delivery(), Delivery::Waiting);
    assert_eq!(people[2].send(Purpose::Typing), Err(SendError::TooLong));
}

#[test]
fn what_does_not_fit_one_batch_goes_in_parts() {
    let quotes = "\"😀\n".repeat(MAX_TEXT_BYTES / 6);
    let lines = "a\n".repeat(MAX_EDITS + 100);
    let every_line: Vec<Edit> = (0..MAX_EDITS as u32 + 100)
        .map(|line| Edit::new(2 * line, 1, "bc"))
        .collect();
    let words = "x".repeat(128_000);
    let cases = [
        ("ab", vec![Edit::new(1, 0, &quotes)]),
        // The end of the first part falls inside a pair.
        ("ab", vec![Edit::new(1, 0, &format!("x{}", "😀".repeat(65_000)))]),
        (lines.as_str(), every_line),
        (
            "abcd",
            vec![Edit::new(1, 1, &quotes[..99_995]), Edit::new(3, 1, &words)],
        ),
        (
            "ab",
            vec![Edit::new(0, 1, &"\u{1}".repeat(100_000)), Edit::new(1, 1, "")],
        ),
    ];
    for (base, edits) in cases {
        let (mut mine, mut theirs) = (join(1, base), join(2, base));
        mine.edited(&edits, &[], UndoStep::New).expect("an edit in the text");
        let expected = mine.text();
        let mut parts = 0;
        while mine.delivery() == Delivery::Waiting {
            parts += 1;
            let batch = post(&mut mine, Writer(1));
            assert!(
                batch
                    .batch
                    .as_ref()
                    .is_some_and(|batch| batch.write().len() <= live_text::limits::MAX_BATCH_BYTES)
            );
            deliver(&mut [&mut mine, &mut theirs], parts, &batch);
        }
        assert!((2..=4).contains(&parts), "{parts} parts");
        assert_eq!(theirs.text(), expected);
        assert_eq!(mine.text(), expected);
    }
}

#[test]
fn the_hash_of_a_save_is_on_the_last_part_only() {
    let mut mine = join(1, "");
    type_at(&mut mine, 0, &"\"\n".repeat(MAX_TEXT_BYTES / 2));
    let first = mine
        .send(Purpose::Saving([3; 32]))
        .expect("it may send")
        .expect("a part");
    assert_eq!((first.batch.saving, first.batch.selections.len()), (None, 0));
}
