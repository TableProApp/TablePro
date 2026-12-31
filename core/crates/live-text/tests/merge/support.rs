use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use live_text::{Applied, Batch, Edit, Incoming, Met, Presence, Purpose, Selection, Session, UndoStep, Writer};

// Stands in for the app's SHA-256.
pub fn hash(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    for (index, part) in out.chunks_mut(8).enumerate() {
        let mut hasher = DefaultHasher::new();
        (index, bytes).hash(&mut hasher);
        part.copy_from_slice(&hasher.finish().to_be_bytes());
    }
    out
}

// Someone's cursor message, on a text that is ours too.
pub fn meet(session: &mut Session, from: Writer, at: u64, selections: Vec<Selection>) {
    static COUNT: AtomicU64 = AtomicU64::new(1);
    let presence = Presence {
        count: COUNT.fetch_add(1, Ordering::Relaxed),
        at,
        chain: [0; 32],
        text: hash(session.state().text.as_bytes()),
        selections,
        gone: false,
    };
    let same = from != session.state().me && at == session.position();
    let met = session.meet(from, presence).expect("one text");
    assert!(met == Met::Same || (met == Met::NotCompared && !same), "{met:?}");
}

// What an editor does with edits it gets.
pub fn apply(text: &mut Vec<u16>, edits: &[Edit]) {
    for edit in edits.iter().rev() {
        let at = edit.at as usize;
        text.splice(at..at + edit.delete as usize, edit.insert.iter().copied());
    }
}

pub fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub fn type_at(session: &mut Session, at: u32, text: &str) {
    replace(session, at, 0, text);
}

pub fn replace(session: &mut Session, at: u32, delete: u32, text: &str) {
    let caret = Selection::caret(at + units(text).len() as u32);
    let corrections = session
        .edited(&[Edit::new(at, delete, text)], &[caret], UndoStep::New)
        .expect("an edit that fits");
    assert_eq!(corrections, []);
}

// The cursor messages that waited for the text just reached, all of them on one history.
pub fn meet_due(session: &mut Session, applied: Applied) {
    for (from, presence) in applied.due {
        assert_eq!(session.meet(from, presence), Ok(Met::Same));
    }
}

// Sends as the wire would carry it.
pub fn post(session: &mut Session, from: Writer) -> Incoming {
    let outgoing = session
        .send(Purpose::Typing)
        .expect("it may send")
        .expect("something to send");
    let bytes = outgoing.batch.write();
    Incoming {
        from,
        count: outgoing.count,
        after: outgoing.after,
        mark: outgoing.batch.mark,
        batch: Some(Batch::read(bytes.as_bytes()).expect("its own batch")),
    }
}

pub fn deliver(sessions: &mut [&mut Session], number: u64, incoming: &Incoming) {
    for session in sessions {
        let applied = session.receive(number, incoming.clone()).expect("the next number");
        meet_due(session, applied);
    }
}
