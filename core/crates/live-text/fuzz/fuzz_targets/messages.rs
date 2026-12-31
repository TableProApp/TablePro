#![no_main]

use libfuzzer_sys::fuzz_target;
use live_text::{Batch, HasOpen, Presence, Session, Snapshot, State};

// What reads has one spelling, so writing it again gives the same bytes.
fuzz_target!(|data: &[u8]| {
    if let Ok(batch) = Batch::read(data) {
        assert_eq!(batch.write().as_bytes(), data);
    }
    if let Ok(presence) = Presence::read(data) {
        assert_eq!(presence.write().as_bytes(), data);
    }
    if let Ok(open) = HasOpen::read(data) {
        assert_eq!(open.write().as_bytes(), data);
    }
    if let Ok(snapshot) = Snapshot::read(data) {
        assert_eq!(snapshot.write().as_bytes(), data);
    }
    if let Ok(state) = State::read(data) {
        assert_eq!(State::read(&state.write()).as_ref(), Ok(&state));
        let _ = Session::restore(state, |_| [0; 32]);
    }
});
