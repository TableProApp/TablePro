use live_text::limits::{FORMAT, MAX_BATCH_BYTES, MAX_EDITS, MAX_SAVING, MAX_SELECTIONS};
use live_text::{
    Batch, Change, Edit, HasOpen, Incoming, Met, Presence, Purpose, ReadError, Selection, Session, Snapshot, State,
    StateError, UndoStep, Writer,
};

use crate::rng::Rng;
use crate::slow::{Logged, rebuild};
use crate::support::hash;

fn a_batch(rng: &mut Rng) -> Batch {
    let mut at = 0;
    let edits: Vec<Edit> = (0..rng.below(4))
        .map(|_| {
            let start = at + rng.below(9) as u32;
            let edit = Edit::new(
                start,
                rng.below(5) as u32,
                rng.pick(&["", "x", "😀", "\n\"", "\u{1}", "ế"]),
            );
            if edit.delete > 0 || !edit.insert.is_empty() {
                at = edit.at + edit.delete;
            }
            edit
        })
        .filter(|edit| edit.delete > 0 || !edit.insert.is_empty())
        .collect();
    Batch {
        change: Change::from_edits(at, &edits).expect("edits in order"),
        selections: vec![Selection { anchor: 1, head: 2 }; rng.below(3)],
        saving: rng.chance(20).then_some([0xAB; 32]),
        mark: false,
    }
}

#[test]
fn a_message_reads_back_as_it_was_written() {
    let mut rng = Rng(1);
    for _ in 0..5000 {
        let batch = a_batch(&mut rng);
        assert_eq!(Batch::read(batch.write().as_bytes()), Ok(batch));
    }
    let hash: [u8; 32] = std::array::from_fn(|index| (index * 37 + 5) as u8);
    let presence = Presence {
        count: 9,
        at: 412,
        chain: hash,
        text: [3; 32],
        selections: vec![Selection { anchor: 3, head: 1 }],
        gone: false,
    };
    assert_eq!(Presence::read(presence.write().as_bytes()), Ok(presence));
    let snapshot = Snapshot {
        at: 400,
        chain: hash,
        text: "SELECT '\u{1F600}'\n".into(),
        saving: vec![hash; MAX_SAVING],
    };
    assert_eq!(Snapshot::read(snapshot.write().as_bytes()), Ok(snapshot));
}

// Logs and crash reports print these. The hash of a short query gives it away too.
#[test]
fn debug_never_prints_a_query() {
    let mut mine = Session::join(Writer(1), hash, FORMAT, 0, "SECRET base").expect("a text that opens");
    mine.edited(&[Edit::new(0, 6, "SECRET typing")], &[], UndoStep::New)
        .expect("an edit in the text");
    let outgoing = mine
        .send(Purpose::Typing)
        .expect("it may send")
        .expect("something to send");
    mine.edited(&[Edit::new(0, 0, "SECRET later")], &[], UndoStep::New)
        .expect("an edit in the text");
    let incoming = Incoming {
        from: Writer(2),
        count: 1,
        after: 0,
        mark: false,
        batch: Some(Batch {
            saving: Some([201; 32]),
            ..outgoing.batch.clone()
        }),
    };
    let snapshot = Snapshot {
        at: 1,
        chain: [201; 32],
        text: "SECRET base".into(),
        saving: vec![[201; 32]],
    };
    let presence = Presence {
        count: 1,
        at: 1,
        chain: [201; 32],
        text: [201; 32],
        selections: Vec::new(),
        gone: false,
    };
    let mut reader = Session::join(Writer(3), hash, FORMAT, 0, "SECRET base").expect("a text that opens");
    assert_eq!(reader.meet(Writer(2), presence.clone()), Ok(Met::NotCompared));
    let mut said = reader.clone();
    let text_hash = said.presence([0; 32]).expect("nothing waits").text;
    let printed = [
        format!("{presence:?}"),
        format!("{:?}", Purpose::Saving([201; 32])),
        format!("{reader:?}"),
        format!("{said:?}"),
        format!("{:?}", mine.state()),
        format!("{snapshot:?}"),
        format!("{:?}", outgoing.batch),
        format!("{incoming:?}"),
        format!("{outgoing:?}"),
        format!("{mine:?}"),
        format!("{:?}", reader.receive(1, incoming)),
        format!("{:?}", outgoing.batch.change.edits()),
    ];
    for text in printed {
        assert!(text.contains("hidden"), "{text}");
        for secret in ["SECRET", "83, 69, 67", "201, 201", &format!("{text_hash:?}")[1..30]] {
            assert!(!text.contains(secret), "{text}");
        }
    }
}

// The bytes other versions of the app will have to write and read.
#[test]
fn the_format_is_this() {
    let batch = Batch {
        change: Change::from_edits(9, &[Edit::new(3, 2, "a\n\"\\\t\u{1}é😀"), Edit::new(7, 1, "")])
            .expect("edits in order"),
        selections: vec![Selection { anchor: 4, head: 7 }],
        saving: Some([0; 32]),
        mark: false,
    };
    let written = r#"{"v":1,"c":[[3,2,"a\n\"\\\t\u0001é😀"],[2,1,""]],"sel":[[4,7]],"saving":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#;
    assert_eq!(batch.write(), written);
    let presence = Presence {
        count: 3,
        at: 7,
        chain: [0; 32],
        text: [255; 32],
        selections: vec![Selection { anchor: 4, head: 7 }],
        gone: true,
    };
    let written = r#"{"v":1,"count":3,"n":7,"chain":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","text":"__________________________________________8","sel":[[4,7]],"gone":true}"#;
    assert_eq!(presence.write(), written);
    let open = [false, true].map(|gone| HasOpen { count: 3, gone });
    let written = [r#"{"v":1,"count":3}"#, r#"{"v":1,"count":3,"gone":true}"#];
    assert_eq!(open.each_ref().map(HasOpen::write), written);
    assert_eq!(written.map(|text| HasOpen::read(text.as_bytes())), open.map(Ok));
    for other in [
        presence.write().as_str(),
        r#"{"v":1}"#,
        r#"{"v":1,"count":3,"gone":false}"#,
        r#"{"v":1,"count":3} "#,
    ] {
        assert!(HasOpen::read(other.as_bytes()).is_err(), "{other}");
    }
    for text in written {
        assert!(Presence::read(text.as_bytes()).is_err(), "{text}");
    }
    let mark = Batch {
        mark: true,
        ..Batch::default()
    };
    assert_eq!(mark.write(), r#"{"v":1,"c":[],"mark":true}"#);
    let snapshot = Snapshot {
        at: 7,
        chain: [255; 32],
        text: "a".into(),
        saving: Vec::new(),
    };
    let written = r#"{"v":1,"n":7,"chain":"__________________________________________8","text":"a","saving":[]}"#;
    assert_eq!(snapshot.write(), written);
}

#[test]
fn one_message_has_one_spelling() {
    let refused = [
        "",
        "{}",
        "null",
        r#"{"v":1}"#,
        r#"{"v":1,"c":[]} "#,
        r#"{"v":1, "c":[]}"#,
        r#"{"c":[],"v":1}"#,
        r#"{"v":1,"c":[],"c":[]}"#,
        r#"{"v":1,"c":[],"sel":[]}"#,
        r#"{"v":1,"c":[],"mark":false}"#,
        r#"{"v":1,"c":[],"saving":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB"}"#,
        r#"{"v":1,"c":[[0,0,"x"]],"mark":true}"#,
        r#"{"v":1,"c":[],"sel":[[0,0]],"mark":true}"#,
        r#"{"v":1,"c":[],"saving":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","mark":true}"#,
        r#"{"v":1,"c":[],"base":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}"#,
        r#"{"v":1,"c":[[0,0,""]]}"#,
        r#"{"v":1,"c":[[1,0,""]]}"#,
        r#"{"v":1,"c":[[0,1,"",1]]}"#,
        r#"{"v":1,"c":[[0,1,""],[0,1,""]]}"#,
        r#"{"v":1,"c":[[0,0,"x"],[0,0,"y"]]}"#,
        r#"{"v":1,"c":[[01,0,"x"]]}"#,
        r#"{"v":1,"c":[[-1,0,"x"]]}"#,
        r#"{"v":1,"c":[[1.0,0,"x"]]}"#,
        r#"{"v":1,"c":[[1e3,0,"x"]]}"#,
        r#"{"v":1,"c":[[99999999999999999999,0,"x"]]}"#,
        r#"{"v":1,"c":[[4294967295,0,"x"]]}"#,
        r#"{"v":1,"c":[[524288,524288,"x"]]}"#,
        r#"{"v":1,"c":[[0,0,"\u0000"]]}"#,
        r#"{"v":1,"c":[[0,0,"\r"]]}"#,
        r#"{"v":1,"c":[[0,0,"\u000d"]]}"#,
        r#"{"v":1,"c":[[0,0,"\ud83d"]]}"#,
        r#"{"v":1,"c":[[0,0,"\ud83d\ude00"]]}"#,
        r#"{"v":1,"c":[[0,0,"\u0041"]]}"#,
        r#"{"v":1,"c":[[0,0,"\u001F"]]}"#,
        r#"{"v":1,"c":[[0,0,"\u0020"]]}"#,
        r#"{"v":1,"c":[[0,0,"\u000a"]]}"#,
        r#"{"v":1,"c":[[0,0,"\u0009"]]}"#,
        r#"{"v":1,"c":[[0,0,"\/"]]}"#,
        r#"{"v":1,"c":[[0,0,"é\"#,
        "{\"v\":1,\"c\":[[0,0,\"\n\"]]}",
        "{\"v\":1,\"c\":[[0,0,\"\r\"]]}",
    ];
    for message in refused {
        assert!(Batch::read(message.as_bytes()).is_err(), "{message}");
    }
    assert!(Batch::read(b"{\"v\":1,\"c\":[[0,0,\"\xED\xA0\xBD\"]]}").is_err());
}

#[test]
fn a_batch_over_a_limit_is_refused() {
    let edits = |count| format!(r#"{{"v":1,"c":[{}]}}"#, vec![r#"[1,0,"x"]"#; count].join(","));
    assert!(Batch::read(edits(MAX_EDITS).as_bytes()).is_ok());
    assert_eq!(Batch::read(edits(MAX_EDITS + 1).as_bytes()), Err(ReadError::TooMany));
    let selections = |count| format!(r#"{{"v":1,"c":[],"sel":[{}]}}"#, vec!["[1,1]"; count].join(","));
    assert!(Batch::read(selections(MAX_SELECTIONS).as_bytes()).is_ok());
    assert_eq!(
        Batch::read(selections(MAX_SELECTIONS + 1).as_bytes()),
        Err(ReadError::TooMany)
    );
    let text = |bytes: usize| format!(r#"{{"v":1,"c":[[0,0,"{}"]]}}"#, "x".repeat(bytes - 22));
    assert!(Batch::read(text(MAX_BATCH_BYTES).as_bytes()).is_ok());
    assert_eq!(
        Batch::read(text(MAX_BATCH_BYTES + 1).as_bytes()),
        Err(ReadError::TooLarge)
    );
}

fn damage(bytes: &mut Vec<u8>, rng: &mut Rng) {
    let at = rng.below(bytes.len().max(1));
    match rng.below(5) {
        0 => bytes.truncate(at),
        1 => bytes.insert(at, *rng.pick(b"[]{},:\"\\0129-.eu\x00\xFF")),
        2 if at < bytes.len() => bytes[at] ^= 1 << rng.below(8),
        3 if at < bytes.len() => {
            bytes.remove(at);
        }
        _ => {
            let piece: Vec<u8> = bytes.iter().skip(at).take(12).copied().collect();
            bytes.splice(at..at, piece);
        }
    }
}

#[test]
fn damaged_messages_never_panic_and_what_reads_has_that_one_spelling() {
    let mut rng = Rng(2);
    let mut read = 0;
    for _ in 0..60_000 {
        let mut bytes = a_batch(&mut rng).write().into_bytes();
        for _ in 0..rng.between(1, 3) {
            damage(&mut bytes, &mut rng);
        }
        if let Ok(batch) = Batch::read(&bytes) {
            assert_eq!(batch.write().as_bytes(), bytes);
            read += 1;
        }
        let _ = Presence::read(&bytes);
        let _ = HasOpen::read(&bytes);
        let _ = Snapshot::read(&bytes);
    }
    assert!(read > 1000, "only {read} of them read");
}

// Batches no app of ours writes, with any position and any writer, on a text full of pairs.
#[test]
fn everyone_agrees_on_what_a_hostile_log_says() {
    let (mut counted, mut empty) = (0, 0);
    for seed in 0..1500 {
        let mut rng = Rng(seed);
        let base = "a😀b😁\n🇻🇳";
        let mut sessions =
            [7u128, 8].map(|id| Session::join(Writer(id), hash, FORMAT, 0, base).expect("a text that opens"));
        sessions[1]
            .edited(&[Edit::new(3, 0, "mine")], &[], live_text::UndoStep::New)
            .expect("an edit in the text");
        let mut log = Vec::new();
        for number in 1..=25u64 {
            let mut batch = a_batch(&mut rng);
            if rng.chance(5) {
                batch = Batch {
                    mark: true,
                    ..Batch::default()
                };
            }
            // Now and then the server was told something else, or the mark does not open.
            let mark = batch.mark != rng.chance(5);
            let batch = (!rng.chance(5)).then_some(batch);
            let from = Writer(rng.below(12) as u128);
            let after = if rng.chance(90) {
                number - 1 - rng.below(5).min(number as usize - 1) as u64
            } else {
                rng.next()
            };
            log.push(Logged {
                from,
                after,
                mark,
                batch: batch.clone(),
            });
            for session in &mut sessions {
                let incoming = Incoming {
                    from,
                    count: 0,
                    after,
                    mark,
                    batch: batch.clone(),
                };
                let applied = session.receive(number, incoming).expect("the next number");
                if applied.counted { counted += 1 } else { empty += 1 }
            }
        }
        let slow = rebuild(base, &log);
        assert_eq!(sessions[0].text(), slow.text, "seed {seed}");
        assert_eq!(sessions[1].state().text, slow.text, "seed {seed}");
        assert!(sessions[1].text().contains("mine"), "seed {seed}");
    }
    assert!(counted > 5000 && empty > 5000, "{counted} counted, {empty} empty");
}

// Two pieces of one run can come to end at one place.
#[test]
fn a_state_with_all_kinds_of_typing_is_taken_back() {
    let mut session = Session::join(Writer(1), hash, FORMAT, 0, "").expect("a text that opens");
    let steps = [
        vec![Edit::new(0, 0, "abcdef")],
        vec![Edit::new(3, 0, "x"), Edit::new(6, 0, "y")],
        vec![Edit::new(4, 4, "")],
        vec![Edit::new(4, 0, "z")],
    ];
    for (edits, number) in steps.iter().zip(1..) {
        session
            .edited(edits, &[], live_text::UndoStep::New)
            .expect("an edit in the text");
        let batch = crate::support::post(&mut session, Writer(1));
        assert_eq!(
            Session::restore(session.state(), hash)
                .expect("a state of ours")
                .state(),
            session.state()
        );
        session.receive(number, batch).expect("the next number");
        assert_eq!(
            Session::restore(session.state(), hash)
                .expect("a state of ours")
                .state(),
            session.state()
        );
    }
    assert_eq!(session.text(), "abcxz");
}

#[test]
fn a_damaged_state_is_refused() {
    let mut session = Session::open(Writer(1), hash, "a😀b").expect("a text that opens");
    session
        .edited(&[Edit::new(1, 2, "x")], &[], live_text::UndoStep::New)
        .expect("an edit in the text");
    session.send(live_text::Purpose::Typing).expect("it may send");
    let good = session.state();
    assert!(Session::restore(good.clone(), hash).is_ok());
    let mut bad = [(); 6].map(|()| good.clone());
    bad[0].text = "a".into();
    bad[1].position = 3;
    bad[2].floor = 1;
    bad[3].text = "aa😀".into();
    bad[4].run = vec![(0, 99)];
    bad[5].unsent = Change::identity(99);
    for state in bad {
        assert!(Session::restore(state.clone(), hash).is_err(), "{state:?}");
    }
}

#[test]
fn a_stored_state_that_was_damaged_never_panics() {
    let mut session = Session::join(Writer(1), hash, FORMAT, 0, "a😀b").expect("a text that opens");
    crate::support::type_at(&mut session, 0, "SELECT ");
    let batch = crate::support::post(&mut session, Writer(1));
    session.receive(1, batch).expect("the next number");
    crate::support::type_at(&mut session, 7, "id, ế");
    crate::support::post(&mut session, Writer(1));
    crate::support::type_at(&mut session, 12, "\n");
    let good = session.state();
    let bytes = good.write();
    assert_eq!(State::read(&bytes).as_ref(), Ok(&good));

    let mut newer = bytes.clone();
    newer[0] += 1;
    assert_eq!(State::read(&newer), Err(StateError::UnknownFormat));
    let mut rng = Rng(3);
    let mut read = 0;
    for _ in 0..100_000 {
        let mut damaged = bytes.clone();
        for _ in 0..rng.between(1, 3) {
            damage(&mut damaged, &mut rng);
        }
        if let Ok(session) = State::read(&damaged).and_then(|state| Session::restore(state, hash)) {
            assert!(session.text().len() < 200);
            read += 1;
        }
    }
    assert!(read > 0);
}
