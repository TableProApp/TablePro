use std::borrow::Cow;
use std::cmp::Ordering;
use std::ops::Range;
use std::str::FromStr;
use std::sync::Arc;

use tablepro_core::Value;
use tablepro_core::value::order::{held_order, natural_text_order, sort_head};
use tablepro_core::value::{SqlDecimal, ValueRef, WideInteger};

use super::store::Chunk;

// Rows merged between two looks at the cancel.
const MERGE_STRIDE: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cancelled;

// What a row orders by, borrowed from its chunk where it can be. A decimal or a wide integer is parsed once here, so
// the comparisons a sort makes never parse.
enum Key<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
    Value(Cow<'a, Value>),
}

impl<'a> Key<'a> {
    // Every value `value::order::sort_text` reads as text is a `Text`, and every binary value a `Bytes`, so a `Value`
    // key never holds either.
    fn of(value: ValueRef<'a>) -> Self {
        match value {
            ValueRef::Text(text) | ValueRef::Json(text) => Self::Text(sort_head(text)),
            ValueRef::Bytes(bytes) => Self::Bytes(bytes),
            // Text that does not parse reads back as `Other` holding it, which orders as that text.
            ValueRef::Decimal(text) => match SqlDecimal::from_str(text) {
                Ok(decimal) => Self::Value(Cow::Owned(Value::Decimal(decimal))),
                Err(_) => Self::Text(sort_head(text)),
            },
            ValueRef::WideInt(text) => match WideInteger::from_str(text) {
                Ok(wide) => Self::Value(Cow::Owned(Value::WideInt(wide))),
                Err(_) => Self::Text(sort_head(text)),
            },
            ValueRef::Value(held) => match held {
                Value::Text(text) => Self::Text(sort_head(text)),
                Value::Json(json) => Self::Text(sort_head(json.as_str())),
                Value::Other(other) => Self::Text(sort_head(&other.text)),
                Value::Bytes(bytes) => Self::Bytes(bytes),
                held => Self::Value(Cow::Borrowed(held)),
            },
            fixed => Self::Value(Cow::Owned(fixed.to_value())),
        }
    }
}

// As `value::order::held_order` orders the values the keys stand for. Keys of two shapes stand for values of another
// rank and, in a column read as text, another storage class, which alone orders them, so an empty text or empty bytes
// stands in for the text or bytes.
fn order(left: &Key<'_>, right: &Key<'_>, as_text: bool) -> Ordering {
    match (left, right) {
        (Key::Text(left), Key::Text(right)) if as_text => natural_text_order(left, right),
        (Key::Text(left), Key::Text(right)) => left.cmp(right),
        (Key::Bytes(left), Key::Bytes(right)) => left.cmp(right),
        (Key::Value(left), Key::Value(right)) => held_order(left, right, as_text),
        (left, right) => held_order(&stand_in(left), &stand_in(right), as_text),
    }
}

fn stand_in<'k>(key: &'k Key<'_>) -> Cow<'k, Value> {
    match key {
        Key::Text(_) => Cow::Owned(Value::Text(String::new())),
        Key::Bytes(_) => Cow::Owned(Value::Bytes(Vec::new())),
        Key::Value(value) => Cow::Borrowed(&**value),
    }
}

struct Keys<'a> {
    keys: Vec<Key<'a>>,
    as_text: bool,
    ascending: bool,
}

impl Keys<'_> {
    // Descending reverses the comparison, which puts NULL last.
    fn order(&self, left: usize, right: usize) -> Ordering {
        let order = order(&self.keys[left], &self.keys[right], self.as_text);
        if self.ascending { order } else { order.reverse() }
    }
}

// The rows the chunks hold, in a column's order. Each chunk sorts on its own, stably, and the runs merge with the
// earlier chunk first on a tie, so equal values keep their arrival order.
pub(super) fn row_order(
    chunks: &[Arc<Chunk>],
    column: usize,
    as_text: bool,
    ascending: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u64>, Cancelled> {
    let total = chunks.iter().map(|chunk| chunk.len()).sum();
    let mut keys = Keys {
        keys: Vec::with_capacity(total),
        as_text,
        ascending,
    };
    let mut rows: Vec<usize> = Vec::with_capacity(total);
    let mut runs = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        if cancelled() {
            return Err(Cancelled);
        }
        let start = keys.keys.len();
        keys.keys
            .extend((0..chunk.len()).map(|row| Key::of(chunk.batch.cell(row, column))));
        rows.extend(start..keys.keys.len());
        if let Some(run) = rows.get_mut(start..) {
            run.sort_by(|left, right| keys.order(*left, *right));
        }
        runs.push(start..keys.keys.len());
    }
    let rows = merge(&keys, rows, runs, cancelled)?;
    Ok(rows.into_iter().map(|row| row as u64).collect())
}

fn merge(
    keys: &Keys<'_>,
    mut rows: Vec<usize>,
    mut runs: Vec<Range<usize>>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<usize>, Cancelled> {
    let mut into = vec![0; rows.len()];
    let mut merged = 0;
    while runs.len() > 1 {
        let mut joined = Vec::with_capacity(runs.len().div_ceil(2));
        for pair in runs.chunks(2) {
            let (first, second) = match pair {
                [first, second] => (first.clone(), second.clone()),
                [only] => (only.clone(), only.end..only.end),
                _ => continue,
            };
            joined.push(first.start..second.end);
            merge_two(keys, &rows, (first, second), &mut into, &mut merged, cancelled)?;
        }
        std::mem::swap(&mut rows, &mut into);
        runs = joined;
    }
    Ok(rows)
}

// `second` follows `first` in `from`; both land in `into` at the same place.
fn merge_two(
    keys: &Keys<'_>,
    from: &[usize],
    (first, second): (Range<usize>, Range<usize>),
    into: &mut [usize],
    merged: &mut usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), Cancelled> {
    let (mut left, mut right) = (first.start, second.start);
    for cell in &mut into[first.start..second.end] {
        let take_right =
            left == first.end || (right < second.end && keys.order(from[right], from[left]) == Ordering::Less);
        *cell = if take_right {
            right += 1;
            from[right - 1]
        } else {
            left += 1;
            from[left - 1]
        };
        *merged += 1;
        if merged.is_multiple_of(MERGE_STRIDE) && cancelled() {
            return Err(Cancelled);
        }
    }
    Ok(())
}
