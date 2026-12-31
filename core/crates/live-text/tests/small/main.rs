// The crate's own sources, built with limits so small that the simulator reaches them all the time: batches come back,
// sending stops, texts get too long, deletes split into too many pieces.

#![forbid(unsafe_code)]
#![cfg(test)]
#![expect(dead_code, reason = "the simulator uses a part of the crate")]

// The simulator names the crate, and here that is this test.
extern crate self as live_text;

pub mod limits {
    pub const FORMAT: u32 = 1;
    pub const MAX_TEXT_BYTES: usize = 120;
    pub const MAX_MERGED_BYTES: usize = 200;
    pub const MAX_BATCH_BYTES: usize = 4096 + 90;
    pub const MAX_EDITS: usize = 3;
    pub const MAX_PLACING: usize = 40;
    pub const MAX_SELECTIONS: usize = 100;
    pub const MAX_BEHIND: usize = 9;
    pub const MAX_CURSORS: usize = 3;
    pub const MAX_UNDO_STEPS: usize = 5;
    pub const MAX_UNDO_WORK: usize = 12;
    pub const MAX_UNDO_UNITS: usize = 60;
    pub const MAX_SNAPSHOT_BYTES: usize = 6 * MAX_MERGED_BYTES + 4096;
    pub const MAX_SAVING: usize = 10;
    pub const MAX_NUMBER: u64 = (1 << 53) - 1;
}

#[path = "../../src/change.rs"]
mod change;
#[path = "../../src/diff.rs"]
mod diff;
#[path = "../../src/error.rs"]
mod error;
#[path = "../../src/heard.rs"]
mod heard;
#[path = "../../src/selection.rs"]
mod selection;
#[path = "../../src/session.rs"]
mod session;
#[path = "../../src/shape.rs"]
mod shape;
#[path = "../../src/state.rs"]
mod state;
#[path = "../../src/text.rs"]
mod text;
#[path = "../../src/undo.rs"]
mod undo;
#[path = "../../src/wire.rs"]
mod wire;

pub use change::{Change, Edit};
pub use diff::merge_texts;
pub use error::{EditError, JoinError, ReadError, ReceiveError, SendError, StateError, TextError};
pub use heard::Heard;
pub use selection::Selection;
pub use session::{Applied, Delivery, Incoming, Met, Outgoing, Purpose, Refusal, Session, Sha256, UndoStep, Writer};
pub use shape::{Op, Shape};
pub use state::{Sent, State};
pub use text::with_plain_line_ends;
pub use wire::{Batch, HasOpen, Presence, Snapshot};

#[path = "../merge/convergence.rs"]
mod convergence;
#[path = "../merge/rng.rs"]
mod rng;
#[path = "../merge/slow.rs"]
mod slow;
#[path = "../merge/support.rs"]
mod support;
#[path = "../merge/world.rs"]
mod world;
