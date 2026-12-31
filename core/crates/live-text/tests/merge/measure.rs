use std::hint::black_box;
use std::time::{Duration, Instant};

use live_text::limits::{FORMAT, MAX_BATCH_BYTES, MAX_BEHIND, MAX_EDITS};
use live_text::{Batch, Change, Edit, Incoming, Session, UndoStep, Writer};

use crate::rng::Rng;
use crate::support::post;

fn query(lines: usize) -> String {
    (0..lines)
        .map(|line| format!("SELECT id, name FROM people WHERE id = {line:05};\n"))
        .collect()
}

fn join(id: u128, text: &str) -> Session {
    Session::join(Writer(id), FORMAT, 0, text).expect("a text that opens")
}

fn show(what: &str, mut times: Vec<Duration>) {
    times.sort();
    let at = |percent: usize| times[(times.len() - 1) * percent / 100];
    println!("{what}: median {:?}, 99th {:?}, worst {:?}", at(50), at(99), at(100));
}

fn random_edit(rng: &mut Rng, length: usize) -> Edit {
    Edit::new(rng.below(length) as u32, 0, "x")
}

#[test]
#[ignore = "prints timings: run it with --release and --nocapture"]
fn timings() {
    let text = query(5000);
    let length = text.len();
    println!("5,000 lines, {length} characters");
    let mut rng = Rng(1);

    let (mut mine, mut theirs) = (join(1, &text), join(2, &text));
    let mut times = Vec::new();
    for number in 1..=2000 {
        theirs
            .edited(&[random_edit(&mut rng, length)], &[], UndoStep::New)
            .expect("an edit in the text");
        // Typing of our own waits on top, and up to 1,000 steps of undo move along.
        mine.edited(&[random_edit(&mut rng, length)], &[], UndoStep::New)
            .expect("an edit in the text");
        let batch = post(&mut theirs, Writer(2));
        theirs.receive(number, batch.clone()).expect("the next number");
        let start = Instant::now();
        black_box(mine.receive(number, batch).expect("the next number"));
        times.push(start.elapsed());
    }
    show("one batch of someone else", times);

    let mut late = join(3, &text);
    late.edited(&[random_edit(&mut rng, length)], &[], UndoStep::New)
        .expect("an edit in the text");
    let batch = post(&mut late, Writer(3));
    let (mut mine, mut theirs) = (join(1, &text), join(2, &text));
    for number in 1..=MAX_BEHIND as u64 {
        theirs
            .edited(&[random_edit(&mut rng, length)], &[], UndoStep::New)
            .expect("an edit in the text");
        let batch = post(&mut theirs, Writer(2));
        theirs.receive(number, batch.clone()).expect("the next number");
        mine.receive(number, batch).expect("the next number");
    }
    let start = Instant::now();
    let applied = mine.receive(MAX_BEHIND as u64 + 1, batch).expect("the next number");
    assert!(applied.counted);
    println!("one batch that is 500 behind: {:?}", start.elapsed());

    for batches in [500u64, 10_000] {
        let mut writer = join(2, &text);
        let log: Vec<(u64, String)> = (1..=batches)
            .map(|number| {
                writer
                    .edited(&[random_edit(&mut rng, length)], &[], UndoStep::New)
                    .expect("an edit in the text");
                let batch = post(&mut writer, Writer(2));
                let sent = (batch.after, batch.batch.as_ref().map(Batch::write).unwrap_or_default());
                writer.receive(number, batch).expect("the next number");
                sent
            })
            .collect();
        let start = Instant::now();
        let mut newcomer = join(3, &text);
        for (number, (after, bytes)) in (1..).zip(&log) {
            let incoming = Incoming {
                from: Writer(2),
                after: *after,
                batch: Batch::read(bytes.as_bytes()).ok(),
            };
            newcomer.receive(number, incoming).expect("the next number");
        }
        println!("joining and reading {batches} batches: {:?}", start.elapsed());
        assert_eq!(newcomer.text(), writer.text());
    }

    let start = Instant::now();
    let changed = text.replace("name", "full_name");
    let change = Change::between(&text, &changed).expect("texts of ours");
    println!(
        "difference in every line, {} edits: {:?}",
        change.edits().len(),
        start.elapsed()
    );
    let changed = text.replacen("name", "full_name", 1);
    let start = Instant::now();
    black_box(Change::between(&text, &changed).expect("texts of ours"));
    println!("difference in one line: {:?}", start.elapsed());
}

// The most a member's own broken app can make each device do: full batches, each written 500 behind.
#[test]
#[ignore = "prints timings: run it with --release and --nocapture"]
fn worst_case() {
    let text = "ab".repeat(100_000);
    let mut session = join(1, &text);
    let step = text.len() / MAX_EDITS;
    let edits: Vec<Edit> = (0..MAX_EDITS)
        .map(|index| Edit::new((index * step) as u32, 1, "x"))
        .collect();
    let batch = Batch {
        change: Change::from_edits(text.len() as u32, &edits).expect("edits in order"),
        ..Batch::default()
    };
    assert!(batch.write().len() < MAX_BATCH_BYTES);
    let mut times = Vec::new();
    for number in 1..=1000u64 {
        let incoming = Incoming {
            from: Writer(2),
            after: number.saturating_sub(1 + MAX_BEHIND as u64),
            batch: Some(batch.clone()),
        };
        let start = Instant::now();
        session.receive(number, incoming).expect("the next number");
        times.push(start.elapsed());
    }
    show("one full batch, 500 behind", times);
}
