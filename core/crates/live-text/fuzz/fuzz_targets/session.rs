#![no_main]

use libfuzzer_sys::fuzz_target;
use live_text::limits::FORMAT;
use live_text::{Batch, Edit, Incoming, Session, UndoStep, Writer};

const BASE: &str = "a😀b😁\ntie\u{302}\u{301}ng 🇻🇳";

// One batch a line, with its writer and how far behind it is in front. Someone who only reads and someone with typing
// of their own have to agree.
fuzz_target!(|data: &[u8]| {
    let mut reader = Session::join(Writer(5), FORMAT, 0, BASE).expect("the base");
    let mut typist = Session::join(Writer(6), FORMAT, 0, BASE).expect("the base");
    typist
        .edited(&[Edit::new(3, 0, "mine")], &[], UndoStep::New)
        .expect("an edit in the text");
    for (line, number) in data.split(|byte| *byte == b'\n').zip(1u64..) {
        let [writer, behind, bytes @ ..] = line else { return };
        let incoming = Incoming {
            from: Writer(u128::from(*writer % 10)),
            after: (number - 1).wrapping_sub(u64::from(*behind % 16)),
            batch: Batch::read(bytes).ok(),
        };
        if incoming.from == Writer(6) {
            return;
        }
        let read = reader.receive(number, incoming.clone()).expect("the next number");
        let typed = typist.receive(number, incoming).expect("the next number");
        assert_eq!(read.counted, typed.counted);
    }
    assert_eq!(reader.text(), typist.state().text);
    assert!(Session::restore(typist.state()).is_ok());
    while typist.undo().is_some() {}
    assert_eq!(typist.text(), reader.text());
});
