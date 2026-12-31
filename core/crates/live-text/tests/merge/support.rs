use live_text::{Batch, Edit, Incoming, Purpose, Selection, Session, UndoStep, Writer};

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

// Sends as the wire would carry it.
pub fn post(session: &mut Session, from: Writer) -> Incoming {
    let outgoing = session
        .send(Purpose::Typing)
        .expect("it may send")
        .expect("something to send");
    let bytes = outgoing.batch.write();
    Incoming {
        from,
        after: outgoing.after,
        batch: Some(Batch::read(bytes.as_bytes()).expect("its own batch")),
    }
}

pub fn deliver(sessions: &mut [&mut Session], number: u64, incoming: &Incoming) {
    for session in sessions {
        session.receive(number, incoming.clone()).expect("the next number");
    }
}
