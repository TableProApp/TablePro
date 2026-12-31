use crate::error::{EditError, TextError};
use crate::shape::{Builder, First, Part, Shape, Walk};
use crate::text::{self, Text};
use crate::wire;

// Far above any text a session holds, and low enough that no sum of lengths overflows.
const MAX_LENGTH: usize = 1 << 28;

/// Replaces `delete` units at `at`. In a list, every `at` is a place in the text before the first of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    pub at: u32,
    pub delete: u32,
    /// UTF-16, since an editor may hand over half of a surrogate pair.
    pub insert: Vec<u16>,
}

impl Edit {
    pub fn new(at: u32, delete: u32, insert: &str) -> Self {
        Self {
            at,
            delete,
            insert: insert.encode_utf16().collect(),
        }
    }

    pub fn text(&self) -> String {
        String::from_utf16_lossy(&self.insert)
    }
}

// `inserted` is the text of all inserts in order. Adjusting a change never touches it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub(crate) shape: Shape,
    pub(crate) inserted: Vec<u16>,
}

impl Change {
    pub fn identity(length: u32) -> Self {
        Self {
            shape: Shape::identity(length),
            inserted: Vec::new(),
        }
    }

    pub fn from_edits(before: u32, edits: &[Edit]) -> Result<Self, EditError> {
        let mut builder = Builder::default();
        let mut inserted = Vec::new();
        let mut at = 0u32;
        if before as usize > MAX_LENGTH {
            return Err(TextError::TooLong.into());
        }
        for edit in edits {
            let end = edit.at.checked_add(edit.delete).ok_or(EditError::BadPosition)?;
            if edit.at < at || end > before {
                return Err(EditError::BadPosition);
            }
            text::check(&edit.insert)?;
            if inserted.len() + edit.insert.len() > MAX_LENGTH {
                return Err(TextError::TooLong.into());
            }
            builder.keep(edit.at - at);
            builder.insert(edit.insert.len() as u32, false);
            builder.delete(edit.delete);
            inserted.extend_from_slice(&edit.insert);
            at = end;
        }
        builder.keep(before - at);
        Ok(Self {
            shape: builder.finish(),
            inserted,
        })
    }

    pub fn edits(&self) -> Vec<Edit> {
        let mut edits = Vec::with_capacity(self.shape.ops().len());
        let (mut at, mut used) = (0, 0usize);
        for op in self.shape.ops() {
            let end = used + op.insert as usize;
            edits.push(Edit {
                at: at + op.keep,
                delete: op.delete,
                insert: self.inserted[used..end].to_vec(),
            });
            at += op.keep + op.delete;
            used = end;
        }
        edits
    }

    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    pub fn is_empty(&self) -> bool {
        self.shape.is_empty()
    }

    pub(crate) fn then(&self, next: &Self) -> Self {
        debug_assert_eq!(self.shape.after(), next.shape.before());
        let (mut a, mut b) = (Walk::new(&self.shape), Walk::new(&next.shape));
        let (mut a_used, mut b_used) = (0usize, 0usize);
        let mut builder = Builder::default();
        let mut inserted = Vec::with_capacity(self.inserted.len() + next.inserted.len());
        loop {
            match (a.next(), b.next()) {
                (_, Part::Insert(n)) => {
                    builder.insert(n, false);
                    inserted.extend_from_slice(&next.inserted[b_used..b_used + n as usize]);
                    b_used += n as usize;
                    b.take(n);
                }
                (Part::Delete(n), _) => {
                    builder.delete(n);
                    a.take(n);
                }
                (Part::End, _) | (_, Part::End) => break,
                (Part::Keep(x), Part::Keep(y)) => {
                    let n = x.min(y);
                    builder.keep(n);
                    a.take(n);
                    b.take(n);
                }
                (Part::Keep(x), Part::Delete(y)) => {
                    let n = x.min(y);
                    builder.delete(n);
                    a.take(n);
                    b.take(n);
                }
                (Part::Insert(x), Part::Keep(y)) => {
                    let n = x.min(y);
                    builder.insert(n, false);
                    inserted.extend_from_slice(&self.inserted[a_used..a_used + n as usize]);
                    a_used += n as usize;
                    a.take(n);
                    b.take(n);
                }
                (Part::Insert(x), Part::Delete(y)) => {
                    let n = x.min(y);
                    a_used += n as usize;
                    a.take(n);
                    b.take(n);
                }
            }
        }
        Self {
            shape: builder.finish(),
            inserted,
        }
    }

    pub(crate) fn inverse(&self, before: &Text) -> Self {
        let mut builder = Builder::default();
        let mut inserted = Vec::new();
        let mut at = 0;
        for op in self.shape.ops() {
            at += op.keep;
            builder.keep(op.keep);
            builder.insert(op.delete, false);
            builder.delete(op.insert);
            inserted.extend_from_slice(before.slice(at, op.delete));
            at += op.delete;
        }
        builder.keep(self.shape.before() - at);
        Self {
            shape: builder.finish(),
            inserted,
        }
    }

    // `other` for the text after `self`, and `self` for the text after `other`.
    pub(crate) fn pass(&mut self, other: &mut Self, first: First) {
        let (left, right) = Shape::rebase(&self.shape, &other.shape, first);
        self.shape = left;
        other.shape = right;
    }

    // The most that fits one batch, and what comes after it.
    pub(crate) fn split(self, room: usize, most_edits: usize) -> (Self, Self) {
        const NUMBERS: usize = 32;
        let mut first = Builder::default();
        let mut rest = Builder::default();
        let (mut left, mut used, mut taken) = (room, 0usize, 0usize);
        let mut full = false;
        let mut old = 0;
        for (index, op) in self.shape.ops().iter().enumerate() {
            old += op.keep + op.delete;
            let insert = &self.inserted[used..used + op.insert as usize];
            used += insert.len();
            if !full && index < most_edits && left > NUMBERS {
                let fits = wire::fitting(insert, left - NUMBERS);
                if fits > 0 || insert.is_empty() {
                    let (now, later) = (fits as u32, (insert.len() - fits) as u32);
                    first.keep(op.keep);
                    first.insert(now, false);
                    first.delete(op.delete);
                    rest.keep(op.keep + now);
                    rest.insert(later, false);
                    taken += fits;
                    left -= NUMBERS + wire::json_len(&insert[..fits]);
                    full = later > 0;
                    continue;
                }
            }
            full = true;
            first.keep(op.keep + op.delete);
            rest.keep(op.keep);
            rest.insert(op.insert, false);
            rest.delete(op.delete);
        }
        first.keep(self.shape.before() - old);
        rest.keep(self.shape.before() - old);
        let mut inserted = self.inserted;
        let later = inserted.split_off(taken);
        let first = Self {
            shape: first.finish(),
            inserted,
        };
        let rest = Self {
            shape: rest.finish(),
            inserted: later,
        };
        (first, rest)
    }
}
