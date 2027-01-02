use std::collections::BTreeSet;

use live_text::limits::{FORMAT, MAX_UNDO_STEPS};
use live_text::{Delivery, Edit, Incoming, Selection, Session, UndoStep, Writer};

use crate::rng::Rng;
use crate::support::{apply, deliver, hash, post, replace, type_at, units};

struct Person {
    me: Writer,
    session: Session,
    editor: Vec<u16>,
    typed: BTreeSet<u16>,
    deleted: BTreeSet<u16>,
}

impl Person {
    fn edit(&mut self, rng: &mut Rng, next: &mut u16) {
        let length = self.editor.len();
        let at = rng.between(0, length);
        let delete = if rng.chance(40) {
            rng.below(8).min(length - at)
        } else {
            0
        };
        let count = if delete == 0 || rng.chance(30) {
            rng.between(1, 5) as u16
        } else {
            0
        };
        let insert: Vec<u16> = (*next..*next + count).collect();
        *next += count;
        self.typed.extend(&insert);
        self.deleted.extend(&self.editor[at..at + delete]);
        let edit = Edit {
            at: at as u32,
            delete: delete as u32,
            insert,
        };
        apply(&mut self.editor, std::slice::from_ref(&edit));
        let step = if rng.chance(50) {
            UndoStep::New
        } else {
            UndoStep::Joined
        };
        let caret = Selection::caret(at as u32);
        self.session
            .edited(&[edit], &[caret], step)
            .expect("an edit in the text");
    }

    fn exchange(&mut self, log: &mut Vec<Incoming>, rng: &mut Rng) {
        if self.session.delivery() == Delivery::Waiting && rng.chance(50) {
            log.push(post(&mut self.session, self.me));
        }
        self.pull(log, rng.below(6));
    }

    fn pull(&mut self, log: &[Incoming], most: usize) {
        for _ in 0..most {
            let number = self.session.position() + 1;
            let Some(next) = log.get(number as usize - 1) else {
                return;
            };
            let applied = self.session.receive(number, next.clone()).expect("the next number");
            apply(&mut self.editor, &applied.edits);
        }
    }
}

fn settle(people: &mut [Person], log: &mut Vec<Incoming>) {
    for _ in 0..6 {
        for person in &mut *people {
            person.pull(log, usize::MAX);
            if person.session.delivery() == Delivery::Waiting {
                log.push(post(&mut person.session, person.me));
            }
        }
    }
    for person in &*people {
        assert_eq!(person.session.delivery(), Delivery::UpToDate);
        assert_eq!(person.editor, people[0].editor);
        assert_eq!(units(&person.session.text()), person.editor);
    }
}

// Every typed character is a different one, so each can be told apart from then on.
#[test]
fn undoing_all_of_one_person_s_edits_leaves_none_of_their_letters_and_all_of_the_others() {
    for seed in 0..600 {
        let mut rng = Rng(seed);
        let mut next = 0x4E00;
        let base: Vec<u16> = (next..next + 12).collect();
        next += 12;
        let text = String::from_utf16(&base).expect("letters");
        let mut log = Vec::new();
        let mut people: Vec<Person> = (0..rng.between(2, 5))
            .map(|_| Writer(u128::from(rng.next())))
            .map(|me| Person {
                me,
                session: Session::join(me, hash, FORMAT, 0, &text).expect("a text that opens"),
                editor: base.clone(),
                typed: BTreeSet::new(),
                deleted: BTreeSet::new(),
            })
            .collect();
        for _ in 0..rng.between(20, 200) {
            let index = rng.below(people.len());
            people[index].edit(&mut rng, &mut next);
            people[index].exchange(&mut log, &mut rng);
        }
        // The others go on while the first one undoes.
        let mut steps = 0;
        while let Some(edits) = people[0].session.undo() {
            apply(&mut people[0].editor, &edits);
            people[0].exchange(&mut log, &mut rng);
            let index = rng.between(1, people.len() - 1);
            if rng.chance(30) {
                people[index].edit(&mut rng, &mut next);
            }
            people[index].exchange(&mut log, &mut rng);
            steps += 1;
            assert!(steps < 1000, "seed {seed}");
        }
        settle(&mut people, &mut log);
        let left: BTreeSet<u16> = people[0].editor.iter().copied().collect();
        assert_eq!(
            left.len(),
            people[0].editor.len(),
            "seed {seed}: a letter is there twice"
        );
        assert!(
            left.is_disjoint(&people[0].typed),
            "seed {seed}: a letter of theirs is left"
        );
        let deleted: BTreeSet<u16> = people[1..].iter().flat_map(|person| person.deleted.clone()).collect();
        for letter in base.iter().chain(people[1..].iter().flat_map(|person| &person.typed)) {
            assert!(
                left.contains(letter) || deleted.contains(letter),
                "seed {seed}: a letter of the others is gone"
            );
        }
    }
}

#[test]
fn redoing_everything_brings_the_text_back() {
    for seed in 0..300 {
        let mut rng = Rng(seed);
        let mut next = 0x4E00;
        let mut person = Person {
            me: Writer(1),
            session: Session::open(Writer(1), hash, "").expect("an empty text"),
            editor: Vec::new(),
            typed: BTreeSet::new(),
            deleted: BTreeSet::new(),
        };
        for _ in 0..30 {
            person.edit(&mut rng, &mut next);
        }
        let before = person.session.text();
        while let Some(edits) = person.session.undo() {
            apply(&mut person.editor, &edits);
        }
        assert_eq!((person.session.text().as_str(), person.editor.len()), ("", 0));
        while let Some(edits) = person.session.redo() {
            apply(&mut person.editor, &edits);
        }
        assert_eq!(person.session.text(), before);
        assert_eq!(person.editor, units(&before));
    }
}

fn pair(text: &str) -> (Session, Session) {
    let open = |id| Session::join(Writer(id), hash, FORMAT, 0, text).expect("a text that opens");
    (open(1), open(2))
}

// What the Mac's own undo gets wrong today: it gave `SELT xyz` here.
#[test]
fn undo_finds_its_text_after_a_line_came_in_above() {
    let (mut mine, mut theirs) = pair("SELECT 1\nSELECT x");
    type_at(&mut mine, 17, "yz");
    type_at(&mut theirs, 0, "-- a\n");
    let batch = post(&mut theirs, Writer(2));
    mine.receive(1, batch).expect("the next number");
    assert_eq!(mine.text(), "-- a\nSELECT 1\nSELECT xyz");
    assert_eq!(mine.undo(), Some(vec![Edit::new(22, 2, "")]));
    assert_eq!(mine.text(), "-- a\nSELECT 1\nSELECT x");
    assert_eq!(mine.redo(), Some(vec![Edit::new(22, 0, "yz")]));
}

#[test]
fn undo_skips_a_step_whose_text_someone_deleted() {
    let (mut mine, mut theirs) = pair("");
    type_at(&mut mine, 0, "one ");
    type_at(&mut mine, 4, "two");
    let batch = post(&mut mine, Writer(1));
    deliver(&mut [&mut mine, &mut theirs], 1, &batch);
    replace(&mut theirs, 4, 3, "");
    let batch = post(&mut theirs, Writer(2));
    mine.receive(2, batch).expect("the next number");
    assert_eq!(mine.text(), "one ");
    // The next key press must not join the step before the one that is gone.
    let edit = Edit::new(4, 0, "six");
    mine.edited(&[edit], &[], UndoStep::Joined)
        .expect("an edit in the text");
    mine.undo();
    assert_eq!(mine.text(), "one ");
    mine.undo();
    assert_eq!((mine.text().as_str(), mine.can_undo()), ("", false));
}

#[test]
fn a_run_of_typing_is_one_step_and_others_text_is_none() {
    let mut session = Session::open(Writer(1), hash, "").expect("an empty text");
    for (at, letter) in ["a", "b", "c"].iter().enumerate() {
        let edit = Edit::new(at as u32, 0, letter);
        session
            .edited(&[edit], &[], UndoStep::Joined)
            .expect("an edit in the text");
    }
    session
        .edited(&[Edit::new(0, 0, "saved elsewhere ")], &[], UndoStep::None)
        .expect("an edit in the text");
    session.undo();
    assert_eq!(
        (session.text().as_str(), session.can_undo()),
        ("saved elsewhere ", false)
    );
    session.redo();
    assert_eq!(session.text(), "saved elsewhere abc");
    type_at(&mut session, 0, "!");
    assert!(!session.can_redo());
}

// An input method writes "tieng" key by key and then turns it into the word that stays.
#[test]
fn an_accepted_word_of_an_input_method_is_one_step_after_the_one_before() {
    let mut session = Session::open(Writer(1), hash, "").expect("an empty text");
    type_at(&mut session, 0, "a ");
    for (delete, text) in [(0, "t"), (1, "tie"), (3, "tiếng")] {
        session
            .edited(&[Edit::new(2, delete, text)], &[], UndoStep::None)
            .expect("an edit in the text");
    }
    session.accepted(&[(2, 5)], false).expect("the word is there");
    assert_eq!(session.text(), "a tiếng");
    session.undo();
    assert_eq!(session.text(), "a ");
    session.redo();
    assert_eq!(session.text(), "a tiếng");
    session.undo();
    session.undo();
    assert_eq!((session.text().as_str(), session.can_undo()), ("", false));
}

#[test]
fn the_oldest_steps_go_first() {
    let mut session = Session::open(Writer(1), hash, "").expect("an empty text");
    for _ in 0..MAX_UNDO_STEPS + 5 {
        type_at(&mut session, 0, "a");
    }
    while session.undo().is_some() {}
    assert_eq!(session.text(), "aaaaa");
}
