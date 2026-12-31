use std::hint::black_box;
use std::time::{Duration, Instant};

use live_text::limits::{FORMAT, MAX_BATCH_BYTES, MAX_BEHIND, MAX_EDITS, MAX_MERGED_BYTES, MAX_SELECTIONS};
use live_text::{Batch, Change, Edit, Incoming, Selection, Session, Snapshot, UndoStep, Writer};

use crate::rng::Rng;
use crate::support::{hash, meet, post};

fn query(lines: usize) -> String {
    (0..lines)
        .map(|line| format!("SELECT id, name FROM people WHERE id = {line:05};\n"))
        .collect()
}

fn join(id: u128, text: &str) -> Session {
    Session::join(Writer(id), hash, FORMAT, 0, text).expect("a text that opens")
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
                count: 0,
                after: *after,
                mark: false,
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

fn raw(from: u128, after: u64, json: &str) -> Incoming {
    let batch = Batch::read(json.as_bytes()).expect("a batch");
    Incoming {
        from: Writer(from),
        count: 0,
        after,
        mark: batch.mark,
        batch: Some(batch),
    }
}

// `count` places, one every `step` units, each with `delete` units gone and an `x` there.
fn many(count: usize, step: usize, delete: usize) -> String {
    vec![format!("[{},{delete},\"x\"]", step - delete); count].join(",")
}

fn selections(near: usize) -> String {
    let all: Vec<String> = (0..MAX_SELECTIONS)
        .map(|index| format!("[{},{}]", near - 7 * index, near - 7 * index - 3))
        .collect();
    all.join(",")
}

fn time(session: &mut Session, incoming: Incoming) -> (Duration, bool) {
    let number = session.position() + 1;
    let start = Instant::now();
    let applied = session.receive(number, incoming).expect("the next number");
    (start.elapsed(), applied.counted)
}

const LENGTH: usize = 200_704;

// Single letters between the letters of a text, as one batch after the other puts them there.
fn filled(base: &str) -> Session {
    let mut session = join(1, base);
    for index in 0..49 {
        let first = format!("[{},0,\"b\"]", 2 * index * MAX_EDITS + 1);
        let rest = vec!["[1,0,\"b\"]"; MAX_EDITS - 1].join(",");
        let fill = format!("{{\"v\":1,\"c\":[{first},{rest}]}}");
        assert!(time(&mut session, raw(100 + index as u128, index as u64, &fill)).1);
    }
    session
}

// What a member's own changed app can make each device do. The aim is 20 ms for any one message, and next to nothing
// for a batch that never counts, since it leaves the text alone and can be sent again.
#[test]
#[ignore = "prints timings: run it with --release and --nocapture"]
fn worst_cases() {
    let base = "ab".repeat(LENGTH / 2);

    // A text that keeps its length, so every batch counts. Each is as far behind as the rules let it be.
    for behind in [1u64, 7, 15] {
        let mut session = join(1, &base);
        let full = format!(
            "{{\"v\":1,\"c\":[{}],\"sel\":[{}]}}",
            many(MAX_EDITS, 48, 1),
            selections(LENGTH - 5000)
        );
        let (mut times, mut counted) = (Vec::new(), 0);
        for number in 1..=300u64 {
            let from = 100 + u128::from(number % 40);
            let (took, counts) = time(&mut session, raw(from, number.saturating_sub(1 + behind), &full));
            times.push(took);
            counted += usize::from(counts);
        }
        show(
            &format!("full batch with 100 selections, {behind} behind, {counted} of 300 count"),
            times,
        );
    }

    let mut session = join(1, &base);
    let light = format!(
        "{{\"v\":1,\"c\":[{}],\"sel\":[{}]}}",
        many(1500, 100, 1),
        selections(LENGTH - 5000)
    );
    for number in 1..=MAX_BEHIND as u64 {
        time(
            &mut session,
            raw(100 + u128::from(number), number - 1, "{\"v\":1,\"c\":[[9,1,\"x\"]]}"),
        );
    }
    let after = session.position() - MAX_BEHIND as u64;
    let (took, counted) = time(&mut session, raw(99, after, &light));
    println!("1,500 edits with 100 selections, 500 small batches behind: {took:?}, counted {counted}");

    let mut session = join(1, &base);
    let full = format!("{{\"v\":1,\"c\":[{}]}}", many(MAX_EDITS, 48, 1));
    for number in 1..=MAX_BEHIND as u64 {
        time(&mut session, raw(100, number - 1, &full));
    }
    let near: Vec<Selection> = (0..MAX_SELECTIONS as u32)
        .map(|index| Selection {
            anchor: LENGTH as u32 - 5000 - 7 * index,
            head: LENGTH as u32 - 5003 - 7 * index,
        })
        .collect();
    let oldest = session.position() - MAX_BEHIND as u64;
    let mut times = Vec::new();
    for _ in 0..50 {
        let start = Instant::now();
        meet(&mut session, Writer(7), oldest, near.clone());
        times.push(start.elapsed());
    }
    assert_eq!(session.cursors().count(), 1);
    show("cursor message with 100 selections, 500 full batches behind", times);

    let mut session = join(1, &base);
    for index in 0..1000 {
        session
            .edited(&[Edit::new(index * 190, 0, "q")], &[], UndoStep::New)
            .expect("an edit in the text");
    }
    for id in 0..63 {
        meet(&mut session, Writer(1000 + id), 0, near.clone());
    }
    let times = (0..30)
        .map(|index| time(&mut session, raw(2, index, &full)).0)
        .collect();
    show(
        "full batch, with 1,000 undo steps, own typing in 1,000 places and 63 cursors",
        times,
    );
    let start = Instant::now();
    let bytes = session.state().write();
    println!("writing the state, {} KB: {:?}", bytes.len() / 1024, start.elapsed());
    println!("{} undo steps left", std::iter::from_fn(|| session.undo()).count());
}

#[test]
#[ignore = "prints timings: run it with --release and --nocapture"]
fn worst_cases_for_a_text_in_pieces() {
    // 37 bytes that delete the old text and cut a pair at the end, on a text others filled.
    for name in ["one session", "a new session each time"] {
        let mut session = filled(&format!("{}\u{1F600}", "a".repeat(LENGTH)));
        let never = format!("{{\"v\":1,\"c\":[[0,{LENGTH},\"\"],[1,0,\"x\"]]}}");
        let mut times = Vec::new();
        for index in 0..437 {
            let from = if name == "one session" { 9 } else { 1000 + index };
            let (took, counted) = time(&mut session, raw(from, 0, &never));
            assert!(!counted);
            times.push(took);
        }
        show(&format!("{} bytes that never count, from {name}", never.len()), times);
    }

    // One delete of the whole text that others split into thousands of pieces.
    for behind in [1, 4, 49] {
        let mut session = filled(&"a".repeat(LENGTH));
        let all = LENGTH + (49 - behind) * MAX_EDITS;
        let delete = format!("{{\"v\":1,\"c\":[[0,{all},\"\"]]}}");
        let (took, counted) = time(&mut session, raw(9, 49 - behind as u64, &delete));
        println!("one delete, {behind} full batches behind: {took:?}, counted {counted}");
    }
}

#[test]
#[ignore = "prints timings: run it with --release and --nocapture"]
fn worst_cases_of_reading() {
    let controls = format!(
        "{{\"v\":1,\"c\":[[0,0,\"{}\"]]}}",
        "\\u001f".repeat((MAX_BATCH_BYTES - 40) / 6)
    );
    let start = Instant::now();
    black_box(Batch::read(controls.as_bytes()).expect("a batch"));
    println!("reading a batch of control characters: {:?}", start.elapsed());
    let snapshot = Snapshot {
        at: 1,
        chain: [0; 32],
        text: "\u{1f}".repeat(MAX_MERGED_BYTES),
        saving: Vec::new(),
    };
    let snapshot = snapshot.write();
    let start = Instant::now();
    black_box(Snapshot::read(snapshot.as_bytes()).expect("a snapshot"));
    println!("reading a snapshot of control characters: {:?}", start.elapsed());
}
