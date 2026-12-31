// Merges what several people type in one query (core ADR 0164). The server numbers each batch of edits, and every
// device adjusts a batch past the ones its writer had not seen, in that order. No I/O and no encryption.
//
// Positions and lengths are UTF-16 units.

#![forbid(unsafe_code)]

mod change;
mod diff;
mod error;
mod heard;
pub mod limits;
mod selection;
mod session;
mod shape;
mod state;
mod text;
mod undo;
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
