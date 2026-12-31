use live_text::{Change, Edit, Session, TextError, UndoStep, Writer, merge_texts};

use crate::rng::Rng;
use crate::support::hash;

const LINES: [&str; 8] = [
    "SELECT id",
    "SELECT name",
    "FROM people",
    "WHERE id = 1",
    "tiếng Việt 😀",
    "",
    "  AND x",
    "🇻🇳",
];

fn lines(rng: &mut Rng, most: usize) -> Vec<String> {
    (0..rng.below(most)).map(|_| rng.pick(&LINES).to_string()).collect()
}

fn applied(old: &str, edits: &[Edit]) -> String {
    let mut session = Session::open(Writer(1), hash, old).expect("a text that opens");
    let corrections = session.edited(edits, &[], UndoStep::New).expect("edits in the text");
    assert_eq!(corrections, [], "an edit cut a pair");
    session.text()
}

#[test]
fn the_difference_turns_the_old_text_into_the_new_one() {
    for seed in 0..3000 {
        let mut rng = Rng(seed);
        let old = lines(&mut rng, 20).join("\n");
        let new = lines(&mut rng, 20).join("\n");
        let edits = Change::between(&old, &new).expect("texts of ours").edits();
        assert_eq!(applied(&old, &edits), new, "seed {seed}");
    }
}

#[test]
fn it_touches_only_what_changed() {
    let edits = |old, new| Change::between(old, new).expect("texts of ours").edits();
    assert_eq!(edits("a b\nc d\n", "a b\nc d\n"), []);
    assert_eq!(
        edits("SELECT id\nFROM t\n", "SELECT id\nFROM tt\n"),
        [Edit::new(15, 1, "tt")]
    );
    assert_eq!(edits("a\nb\nc\n", "a\nc\n"), [Edit::new(2, 2, "")]);
    assert_eq!(edits("a\nc\n", "a\nb\nc\n"), [Edit::new(2, 0, "b\n")]);
    assert_eq!(edits("x = '😀'", "x = '😁'"), [Edit::new(5, 2, "😁")]);
    assert_eq!(
        edits("tiếng", "tie\u{302}\u{301}ng"),
        [Edit::new(0, 5, "tie\u{302}\u{301}ng")]
    );
    assert_eq!(edits("f(a, b) + c", "f(a, x) + d").len(), 2);
}

#[test]
fn texts_with_nothing_in_common_are_replaced_whole() {
    let text = |name: &str| (0..4000).map(|line| format!("{name}{line}\n")).collect::<String>();
    let (old, new) = (text("a"), text("b"));
    let edits = Change::between(&old, &new).expect("texts of ours").edits();
    assert_eq!(edits.len(), 1);
    assert_eq!(applied(&old, &edits), new);
}

#[test]
fn changes_on_different_lines_merge_and_on_one_line_do_not() {
    let base = "one\ntwo\nthree\nfour\n";
    let merge = |ours, theirs| merge_texts(base, ours, theirs).expect("texts of ours");
    assert_eq!(
        merge("ONE\ntwo\nthree\nfour\n", "one\ntwo\nthree\nFOUR\n").as_deref(),
        Some("ONE\ntwo\nthree\nFOUR\n")
    );
    assert_eq!(
        merge("one\nnew\ntwo\nthree\nfour\n", "ONE\nTWO\nthree\nfour\n").as_deref(),
        Some("ONE\nnew\nTWO\nthree\nfour\n")
    );
    assert_eq!(
        merge("one\nthree\nfour\n", "one\ntwo\nthree\n").as_deref(),
        Some("one\nthree\n")
    );
    assert_eq!(merge(base, "x").as_deref(), Some("x"));
    assert_eq!(merge("x", "x").as_deref(), Some("x"));
    assert_eq!(merge("one a\ntwo\nthree\nfour\n", "one b\ntwo\nthree\nfour\n"), None);
    assert_eq!(merge("one\nthree\nfour\n", "one\ntwo!\nthree\nfour\n"), None);
    assert_eq!(merge("one\na\ntwo\nthree\nfour\n", "one\nb\ntwo\nthree\nfour\n"), None);
    assert_eq!(merge_texts("a\r", "a", "a"), Err(TextError::CarriageReturn));
}

#[test]
fn a_merge_keeps_every_line_both_added_or_left_alone() {
    let mut merged = 0;
    for seed in 0..3000 {
        let mut rng = Rng(seed);
        let base: Vec<String> = (0..12).map(|line| format!("line {line}")).collect();
        let mut change = |name: &str| {
            let mut lines = base.clone();
            for index in 0..rng.between(1, 3) {
                let at = rng.below(lines.len());
                match rng.below(3) {
                    0 => lines.insert(at, format!("{name} {index}")),
                    1 => drop(lines.remove(at)),
                    _ => lines[at].push_str(name),
                }
            }
            lines
        };
        let (ours, theirs) = (change("ours"), change("theirs"));
        let end = |lines: &[String]| lines.iter().map(|line| format!("{line}\n")).collect::<String>();
        let result = merge_texts(&end(&base), &end(&ours), &end(&theirs)).expect("texts of ours");
        assert_eq!(
            result,
            merge_texts(&end(&base), &end(&theirs), &end(&ours)).expect("texts of ours"),
            "seed {seed}"
        );
        let Some(result) = result else { continue };
        merged += 1;
        let result: Vec<&str> = result.lines().collect();
        for line in ours.iter().chain(&theirs) {
            let kept = ours.contains(line) && theirs.contains(line) || !base.contains(line);
            assert_eq!(result.contains(&line.as_str()), kept, "seed {seed}: {line}");
        }
    }
    assert!(merged > 500, "only {merged} merged");
}
