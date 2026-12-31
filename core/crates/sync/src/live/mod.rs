// The device's side of live editing (0164). An app that never joins a session makes nothing here: no file, no key and
// no call.

mod draft;
mod store;

pub use draft::{Draft, SentBatch};
pub use store::{HeldDraft, LiveDrafts, QueryPlace, Stored};
