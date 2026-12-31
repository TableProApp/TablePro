use std::borrow::Cow;
use std::fmt;

use crate::error::TextError;
use crate::shape::Shape;

// In place of a query in what `Debug` prints, with its length. Logs and crash reports get that.
pub(crate) struct Hidden(pub usize);

impl fmt::Debug for Hidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} hidden>", self.0)
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Text {
    units: Vec<u16>,
    bytes: usize,
}

/// A session's text has `\n` alone. Convert a text that opens and a paste first.
pub fn with_plain_line_ends(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Hidden(self.units.len()).fmt(f)
    }
}

impl Text {
    pub fn new(text: &str, most: usize) -> Result<Self, TextError> {
        if text.len() > most {
            return Err(TextError::TooLong);
        }
        let units: Vec<u16> = text.encode_utf16().collect();
        check(&units)?;
        Ok(Self {
            units,
            bytes: text.len(),
        })
    }

    pub fn len(&self) -> u32 {
        self.units.len() as u32
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn units(&self) -> &[u16] {
        &self.units
    }

    pub fn slice(&self, start: u32, length: u32) -> &[u16] {
        &self.units[start as usize..(start + length) as usize]
    }

    pub fn splits_a_pair(&self, at: u32) -> bool {
        let at = at as usize;
        at > 0 && at < self.units.len() && is_high(self.units[at - 1]) && is_low(self.units[at])
    }

    // Nothing lands inside a surrogate pair, and a pair goes whole or stays whole.
    pub fn keeps_pairs(&self, shape: &Shape) -> bool {
        let mut at = 0;
        for op in shape.ops() {
            at += op.keep;
            if self.splits_a_pair(at) || self.splits_a_pair(at + op.delete) {
                return false;
            }
            at += op.delete;
        }
        true
    }

    pub fn bytes_after(&self, shape: &Shape, inserted: &[u16]) -> usize {
        let mut at = 0;
        let mut deleted = 0;
        for op in shape.ops() {
            at += op.keep;
            deleted += utf8_len(self.slice(at, op.delete));
            at += op.delete;
        }
        self.bytes - deleted + utf8_len(inserted)
    }

    pub fn apply(&mut self, shape: &Shape, inserted: &[u16]) {
        debug_assert_eq!(shape.before(), self.len());
        self.bytes = self.bytes_after(shape, inserted);
        match shape.ops() {
            [] => {}
            [op] => {
                let start = op.keep as usize;
                self.units
                    .splice(start..start + op.delete as usize, inserted.iter().copied());
            }
            ops => {
                let mut units = Vec::with_capacity(shape.after() as usize);
                let (mut at, mut used) = (0usize, 0usize);
                for op in ops {
                    let (keep, insert) = (op.keep as usize, op.insert as usize);
                    units.extend_from_slice(&self.units[at..at + keep]);
                    units.extend_from_slice(&inserted[used..used + insert]);
                    at += keep + op.delete as usize;
                    used += insert;
                }
                units.extend_from_slice(&self.units[at..]);
                self.units = units;
            }
        }
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&String::from_utf16_lossy(&self.units))
    }
}

pub(crate) fn check(units: &[u16]) -> Result<(), TextError> {
    let mut high = false;
    for unit in units {
        if high != is_low(*unit) {
            return Err(TextError::LoneSurrogate);
        }
        match unit {
            0 => return Err(TextError::Nul),
            0x0D => return Err(TextError::CarriageReturn),
            _ => high = is_high(*unit),
        }
    }
    if high { Err(TextError::LoneSurrogate) } else { Ok(()) }
}

pub(crate) fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

pub(crate) fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

pub(crate) fn utf8_len(units: &[u16]) -> usize {
    units
        .iter()
        .map(|unit| match unit {
            0..0x80 => 1,
            0x80..0x800 => 2,
            // Each half of a pair is 2 of the 4 bytes.
            0xD800..0xE000 => 2,
            _ => 3,
        })
        .sum()
}
