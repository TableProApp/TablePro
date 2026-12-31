use std::collections::BTreeMap;

use crate::limits::MAX_CURSORS;
use crate::session::Writer;

// A tab that comes back has a new id, so there are more of these than cursors.
const MOST: usize = 16 * MAX_CURSORS;

/// The count of the last cursor message from each session. A message that is not above it is an old one, which the
/// server can show again as often as it likes.
#[derive(Clone, Debug, Default)]
pub struct Heard(BTreeMap<Writer, u64>);

impl Heard {
    pub fn is_new(&mut self, from: Writer, count: u64) -> bool {
        if !self.is_above(from, count) {
            return false;
        }
        if self.0.len() >= MOST && !self.0.contains_key(&from) {
            self.0.pop_first();
        }
        self.0.insert(from, count);
        true
    }

    pub(crate) fn is_above(&self, from: Writer, count: u64) -> bool {
        count > self.0.get(&from).copied().unwrap_or_default()
    }
}
