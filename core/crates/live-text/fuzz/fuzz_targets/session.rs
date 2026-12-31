#![no_main]

use libfuzzer_sys::fuzz_target;
use live_text::limits::FORMAT;
use live_text::{Batch, Delivery, Edit, Incoming, Session, State, UndoStep, Writer};

fn hash(bytes: &[u8]) -> [u8; 32] {
    std::array::from_fn(|index| {
        bytes
            .iter()
            .skip(index)
            .step_by(32)
            .fold(7u8, |all, byte| (all ^ byte).wrapping_mul(3))
    })
}

const BASE: &str = "a😀b😁\ntie\u{302}\u{301}ng 🇻🇳";

// One batch a line, with its writer and how far behind it is in front. Someone who only reads and someone with typing
// of their own have to agree.
fuzz_target!(|data: &[u8]| {
    let mut reader = Session::join(Writer(5), hash, FORMAT, 0, BASE).expect("the base");
    let mut typist = Session::join(Writer(6), hash, FORMAT, 0, BASE).expect("the base");
    typist
        .edited(&[Edit::new(3, 0, "mine")], &[], UndoStep::New)
        .expect("an edit in the text");
    for (line, number) in data.split(|byte| *byte == b'\n').zip(1u64..) {
        let [writer, behind, bytes @ ..] = line else { return };
        let batch = Batch::read(bytes).ok();
        let incoming = Incoming {
            from: Writer(u128::from(*writer % 64)),
            count: 0,
            after: (number - 1).wrapping_sub(u64::from(*behind % 16)),
            // From 128 on, the server was told something else than the batch says.
            mark: batch.as_ref().is_some_and(|batch| batch.mark) != (*writer >= 128),
            batch,
        };
        if incoming.from == Writer(6) {
            return;
        }
        let read = reader.receive(number, incoming.clone());
        let typed = typist.receive(number, incoming);
        assert_eq!(
            read.map(|applied| applied.counted),
            typed.map(|applied| applied.counted)
        );
        if reader.delivery() == Delivery::Split {
            return;
        }
    }
    assert_eq!(reader.text(), typist.state().text);
    let state = State::read(&typist.state().write()).expect("its own state");
    assert!(Session::restore(state, hash).is_ok());
    while typist.undo().is_some() {}
    assert_eq!(typist.text(), reader.text());
});
