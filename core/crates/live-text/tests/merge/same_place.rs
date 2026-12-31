use live_text::limits::FORMAT;
use live_text::{Incoming, Session, Writer};

use crate::rng::Rng;
use crate::support::{hash, post, type_at};

const ORDERS: [[u128; 3]; 6] = [[1, 2, 3], [1, 3, 2], [2, 1, 3], [2, 3, 1], [3, 1, 2], [3, 2, 1]];

struct Typist {
    me: Writer,
    session: Session,
    words: Vec<&'static str>,
}

impl Typist {
    fn new(id: u128, words: &[&'static str]) -> Self {
        Self {
            me: Writer(id),
            session: Session::join(Writer(id), hash, FORMAT, 0, "").expect("an empty log"),
            words: words.to_vec(),
        }
    }

    fn type_next(&mut self) {
        if self.words.is_empty() {
            return;
        }
        let at = self.session.selections().first().map_or(0, |caret| caret.head);
        type_at(&mut self.session, at, self.words.remove(0));
    }

    fn post(&mut self, log: &mut Vec<Incoming>) {
        if self.session.delivery() == live_text::Delivery::Waiting {
            log.push(post(&mut self.session, self.me));
        }
    }

    fn pull(&mut self, log: &[Incoming]) {
        if let Some(next) = log.get(self.session.position() as usize) {
            let number = self.session.position() + 1;
            self.session.receive(number, next.clone()).expect("the next number");
        }
    }
}

// Types, posts and pulls in an order the seed picks, until everyone has everything.
fn play(people: &mut [Typist], log: &mut Vec<Incoming>, rng: &mut Rng) -> String {
    for _ in 0..60 {
        let index = rng.below(people.len());
        match rng.below(4) {
            0 => people[index].type_next(),
            1 => people[index].post(log),
            _ => people[index].pull(log),
        }
    }
    for _ in 0..40 {
        for person in &mut *people {
            person.type_next();
            person.post(log);
            person.pull(log);
        }
    }
    let text = people[0].session.text();
    for person in people {
        assert_eq!(person.session.position(), log.len() as u64);
        assert_eq!(person.session.text(), text);
    }
    text
}

#[test]
fn three_people_who_start_at_one_place_each_keep_their_words_whole() {
    let words = [["SEL", "ECT", " 1;"], ["UPD", "ATE", " t;"], ["DEL", "ETE", " x;"]];
    for ids in ORDERS {
        let mut expected: Vec<(u128, String)> =
            ids.iter().zip(words).map(|(id, words)| (*id, words.concat())).collect();
        expected.sort();
        let expected: String = expected.into_iter().map(|(_, words)| words).collect();
        for seed in 0..500 {
            let mut people: Vec<Typist> = ids
                .iter()
                .zip(&words)
                .map(|(id, words)| Typist::new(*id, words))
                .collect();
            for person in &mut people {
                person.type_next();
            }
            let text = play(&mut people, &mut Vec::new(), &mut Rng(seed));
            assert_eq!(text, expected, "ids {ids:?}, seed {seed}");
        }
    }
}

// The first two have seen each other's text and go on, while a third types right between them.
#[test]
fn a_third_person_between_two_who_go_on_typing_cuts_neither() {
    for ids in ORDERS {
        for seed in 0..500 {
            let mut people = vec![
                Typist::new(ids[0], &["SEL", "ECT", " 1;"]),
                Typist::new(ids[1], &["UPD", "ATE", " t;"]),
                Typist::new(ids[2], &["-- ", "why", "\n"]),
            ];
            let mut log = Vec::new();
            people[0].type_next();
            people[1].type_next();
            people[0].post(&mut log);
            people[1].post(&mut log);
            for person in &mut people {
                person.pull(&log);
                person.pull(&log);
            }
            type_at(&mut people[2].session, 3, "-- ");
            people[2].words.remove(0);
            let text = play(&mut people, &mut log, &mut Rng(seed));
            let expected = if ids[0] < ids[1] {
                "SELECT 1;-- why\nUPDATE t;"
            } else {
                "UPDATE t;-- why\nSELECT 1;"
            };
            assert_eq!(text, expected, "ids {ids:?}, seed {seed}");
        }
    }
}

#[test]
fn typing_that_goes_on_after_a_crash_still_stays_whole() {
    let mut log = Vec::new();
    let mut first = Typist::new(9, &["SEL", "ECT"]);
    let mut other = Typist::new(1, &[]);
    first.type_next();
    first.post(&mut log);
    first.pull(&log);
    other.pull(&log);
    first.session = Session::restore(first.session.state(), hash).expect("a state of ours");
    type_at(&mut other.session, 3, "x");
    type_at(&mut first.session, 3, "ECT");
    other.post(&mut log);
    first.post(&mut log);
    for person in [&mut first, &mut other] {
        person.pull(&log);
        person.pull(&log);
        assert_eq!(person.session.text(), "SELECTx");
    }
}

#[test]
fn a_run_goes_on_from_where_its_end_was_deleted() {
    let mut log = Vec::new();
    let mut first = Typist::new(9, &["SEL", "ETC"]);
    let mut other = Typist::new(1, &[]);
    for _ in 0..2 {
        first.type_next();
        first.post(&mut log);
        first.pull(&log);
    }
    crate::support::replace(&mut first.session, 3, 3, "");
    first.post(&mut log);
    first.pull(&log);
    for _ in 0..3 {
        other.pull(&log);
    }
    type_at(&mut first.session, 3, "ECT");
    type_at(&mut other.session, 3, "x");
    other.post(&mut log);
    first.post(&mut log);
    for person in [&mut first, &mut other] {
        person.pull(&log);
        person.pull(&log);
        assert_eq!(person.session.text(), "SELECTx");
    }
}
