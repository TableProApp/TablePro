use std::borrow::Borrow;
use std::hash::{Hash, Hasher};

use crate::Value;

/// Stable identity for a row across sort / filter / page navigation.
/// Persisted rows are keyed by their primary key tuple; draft rows
/// (not yet committed) are keyed by a monotonic local id assigned by
/// the tracker.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowKey {
    Persisted(Vec<KeyValue>),
    Draft(u64),
}

impl RowKey {
    /// Build a `Persisted` key from an existing row's PK column
    /// values, or `None` if the slice is empty (table has no PK,
    /// editing is blocked at the UI level).
    pub fn from_pk_values(pk_values: &[Value]) -> Option<Self> {
        if pk_values.is_empty() {
            return None;
        }
        Some(RowKey::Persisted(
            pk_values.iter().cloned().map(KeyValue::new).collect(),
        ))
    }
}

/// A cell as the tracker's maps file it, `(RowKey, column)`. A draw looks
/// cells up by a borrowed row key, which finds the same entry without
/// copying the key.
pub(super) trait CellKey {
    fn row_key(&self) -> &RowKey;
    fn col(&self) -> usize;
}

impl CellKey for (RowKey, usize) {
    fn row_key(&self) -> &RowKey {
        &self.0
    }

    fn col(&self) -> usize {
        self.1
    }
}

impl CellKey for (&RowKey, usize) {
    fn row_key(&self) -> &RowKey {
        self.0
    }

    fn col(&self) -> usize {
        self.1
    }
}

impl<'a> Borrow<dyn CellKey + 'a> for (RowKey, usize) {
    fn borrow(&self) -> &(dyn CellKey + 'a) {
        self
    }
}

// Field by field, as the tuple hashes, so both forms find one entry.
impl<'a> Hash for dyn CellKey + 'a {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.row_key().hash(state);
        self.col().hash(state);
    }
}

impl<'a> PartialEq for dyn CellKey + 'a {
    fn eq(&self, other: &Self) -> bool {
        self.row_key() == other.row_key() && self.col() == other.col()
    }
}

impl<'a> Eq for dyn CellKey + 'a {}

/// A key value that hashes and compares.
///
/// `ValueIdentity` wraps the value itself rather than a mirror of it:
/// a float compares by its bits, so NaN is its own key, and a
/// timestamp compares with its offset. Nothing is flattened to text on
/// the way in, so the value that goes back into the WHERE clause is
/// the one the row was read with.
pub type KeyValue = crate::value::ValueIdentity;
