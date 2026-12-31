use std::fmt::{self, Write as _};

use crate::change::Change;
use crate::error::ReadError;
use crate::limits::{
    MAX_BATCH_BYTES, MAX_EDITS, MAX_MERGED_BYTES, MAX_NUMBER, MAX_SAVING, MAX_SELECTIONS, MAX_SNAPSHOT_BYTES,
};
use crate::selection::Selection;
use crate::shape::{Op, Shape};
use crate::text::{self, Hidden};

// Every message has one spelling: its members in this order, no spaces, one escape per character. So two versions of
// the app cannot read one batch differently, and a batch with anything else in it counts as empty for all of them.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

const MAX_PRESENCE_BYTES: usize = 4096;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Batch {
    pub change: Change,
    /// The writer's selections in the text after the change. Empty when they were in text that is not in the batch.
    pub selections: Vec<Selection>,
    /// The SHA-256 of the text the writer is about to save, or of one saved outside the log that this batch brings in.
    /// It says something only when the batch counts.
    pub saving: Option<[u8; 32]>,
    /// No batch written on a text before this one counts after it. A mark carries nothing else. The server is told as
    /// well, and `Incoming::mark` has to say the same.
    pub mark: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Presence {
    /// Goes up by one with each cursor message of a session, over all its runs.
    pub count: u64,
    pub at: u64,
    pub chain: [u8; 32],
    /// The SHA-256 of the numbered text at `at`.
    pub text: [u8; 32],
    pub selections: Vec<Selection>,
    pub gone: bool,
}

/// "I have this open", which needs no log. A tab picks a new session id for it each time it opens the query, so `count`
/// starts at 1 and nothing is stored. `Heard` tells an old one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HasOpen {
    pub count: u64,
    pub gone: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub at: u64,
    pub chain: [u8; 32],
    pub text: String,
    pub saving: Vec<[u8; 32]>,
}

impl Batch {
    pub fn write(&self) -> String {
        let mut out = String::from(r#"{"v":1,"c":["#);
        for (index, (op, edit)) in self.change.shape.ops().iter().zip(self.change.edits()).enumerate() {
            comma(&mut out, index);
            let _ = write!(out, "[{},{},", op.keep, op.delete);
            write_string(&mut out, &edit.text());
            out.push_str(if op.continues { ",1]" } else { "]" });
        }
        out.push(']');
        if !self.selections.is_empty() {
            write_selections(&mut out, &self.selections);
        }
        if let Some(hash) = &self.saving {
            out.push_str(r#","saving":"#);
            write_hash(&mut out, hash);
        }
        if self.mark {
            out.push_str(r#","mark":true"#);
        }
        out.push('}');
        out
    }

    pub fn read(bytes: &[u8]) -> Result<Self, ReadError> {
        let mut reader = Reader::new(bytes, MAX_BATCH_BYTES)?;
        reader.expect(r#"{"v":1,"c":["#)?;
        let (ops, inserted) = reader.ops()?;
        let used = ops
            .iter()
            .map(|op| u64::from(op.keep) + u64::from(op.delete))
            .sum::<u64>();
        let shape = u32::try_from(used)
            .ok()
            .filter(|used| *used as usize <= MAX_MERGED_BYTES)
            .and_then(|used| Shape::new(used, &ops))
            .ok_or(reader.malformed())?;
        let selections = if reader.skip(r#","sel":["#) {
            reader.selections()?
        } else {
            Vec::new()
        };
        let saving = reader.skip(r#","saving":"#).then(|| reader.hash()).transpose()?;
        let mark = reader.skip(r#","mark":true"#);
        if mark && !(shape.is_empty() && selections.is_empty() && saving.is_none()) {
            return Err(reader.malformed());
        }
        reader.expect("}")?;
        reader.end()?;
        Ok(Self {
            change: Change { shape, inserted },
            selections,
            saving,
            mark,
        })
    }
}

impl Presence {
    pub fn write(&self) -> String {
        let mut out = format!(r#"{{"v":1,"count":{},"n":{},"chain":"#, self.count, self.at);
        write_hash(&mut out, &self.chain);
        out.push_str(r#","text":"#);
        write_hash(&mut out, &self.text);
        if !self.selections.is_empty() {
            write_selections(&mut out, &self.selections);
        }
        if self.gone {
            out.push_str(r#","gone":true"#);
        }
        out.push('}');
        out
    }

    pub fn read(bytes: &[u8]) -> Result<Self, ReadError> {
        let mut reader = Reader::new(bytes, MAX_PRESENCE_BYTES)?;
        reader.expect(r#"{"v":1,"count":"#)?;
        let count = reader.number(MAX_NUMBER)?;
        reader.expect(r#","n":"#)?;
        let at = reader.number(MAX_NUMBER)?;
        reader.expect(r#","chain":"#)?;
        let chain = reader.hash()?;
        reader.expect(r#","text":"#)?;
        let text = reader.hash()?;
        let selections = if reader.skip(r#","sel":["#) {
            reader.selections()?
        } else {
            Vec::new()
        };
        let gone = reader.skip(r#","gone":true"#);
        reader.expect("}")?;
        reader.end()?;
        Ok(Self {
            count,
            at,
            chain,
            text,
            selections,
            gone,
        })
    }
}

impl HasOpen {
    pub fn write(&self) -> String {
        let gone = if self.gone { r#","gone":true"# } else { "" };
        format!(r#"{{"v":1,"count":{}{gone}}}"#, self.count)
    }

    pub fn read(bytes: &[u8]) -> Result<Self, ReadError> {
        let mut reader = Reader::new(bytes, MAX_PRESENCE_BYTES)?;
        reader.expect(r#"{"v":1,"count":"#)?;
        let count = reader.number(MAX_NUMBER)?;
        let gone = reader.skip(r#","gone":true"#);
        reader.expect("}")?;
        reader.end()?;
        Ok(Self { count, gone })
    }
}

impl fmt::Debug for Batch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Batch")
            .field("change", &self.change)
            .field("selections", &self.selections)
            .field("saving", &self.saving.map(|hash| Hidden(hash.len())))
            .field("mark", &self.mark)
            .finish()
    }
}

impl fmt::Debug for Presence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Presence")
            .field("count", &self.count)
            .field("at", &self.at)
            .field("chain", &Hidden(self.chain.len()))
            .field("text", &Hidden(self.text.len()))
            .field("selections", &self.selections)
            .field("gone", &self.gone)
            .finish()
    }
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("at", &self.at)
            .field("text", &Hidden(self.text.len()))
            .finish_non_exhaustive()
    }
}

impl Snapshot {
    pub fn write(&self) -> String {
        let mut out = format!(r#"{{"v":1,"n":{},"chain":"#, self.at);
        write_hash(&mut out, &self.chain);
        out.push_str(r#","text":"#);
        write_string(&mut out, &self.text);
        out.push_str(r#","saving":["#);
        for (index, hash) in self.saving.iter().enumerate() {
            comma(&mut out, index);
            write_hash(&mut out, hash);
        }
        out.push_str("]}");
        out
    }

    pub fn read(bytes: &[u8]) -> Result<Self, ReadError> {
        let mut reader = Reader::new(bytes, MAX_SNAPSHOT_BYTES)?;
        reader.expect(r#"{"v":1,"n":"#)?;
        let at = reader.number(MAX_NUMBER)?;
        reader.expect(r#","chain":"#)?;
        let chain = reader.hash()?;
        reader.expect(r#","text":"#)?;
        let text = reader.string()?;
        if text.len() > MAX_MERGED_BYTES {
            return Err(ReadError::TooLarge);
        }
        reader.expect(r#","saving":["#)?;
        let mut saving = Vec::new();
        while !reader.skip("]") {
            if saving.len() == MAX_SAVING {
                return Err(ReadError::TooMany);
            }
            reader.comma(saving.len())?;
            saving.push(reader.hash()?);
        }
        reader.expect("}")?;
        reader.end()?;
        Ok(Self {
            at,
            chain,
            text,
            saving,
        })
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], most: usize) -> Result<Self, ReadError> {
        if bytes.len() > most {
            return Err(ReadError::TooLarge);
        }
        let text = std::str::from_utf8(bytes).map_err(|error| ReadError::Malformed {
            at: error.valid_up_to(),
        })?;
        Ok(Self { text, at: 0 })
    }

    fn malformed(&self) -> ReadError {
        ReadError::Malformed { at: self.at }
    }

    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or_default()
    }

    fn skip(&mut self, literal: &str) -> bool {
        let found = self.rest().starts_with(literal);
        if found {
            self.at += literal.len();
        }
        found
    }

    fn expect(&mut self, literal: &str) -> Result<(), ReadError> {
        if self.skip(literal) {
            Ok(())
        } else {
            Err(self.malformed())
        }
    }

    fn comma(&mut self, index: usize) -> Result<(), ReadError> {
        if index > 0 { self.expect(",") } else { Ok(()) }
    }

    fn end(&self) -> Result<(), ReadError> {
        if self.rest().is_empty() {
            Ok(())
        } else {
            Err(self.malformed())
        }
    }

    fn number(&mut self, most: u64) -> Result<u64, ReadError> {
        let rest = self.rest();
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let spelled = &rest[..digits];
        if spelled.len() > 1 && spelled.starts_with('0') {
            return Err(self.malformed());
        }
        let number = spelled.parse().ok().filter(|number| *number <= most);
        let number = number.ok_or(self.malformed())?;
        self.at += digits;
        Ok(number)
    }

    fn length(&mut self) -> Result<u32, ReadError> {
        self.number(MAX_MERGED_BYTES as u64).map(|number| number as u32)
    }

    fn string(&mut self) -> Result<String, ReadError> {
        self.expect("\"")?;
        let mut out = String::new();
        loop {
            let rest = self.rest();
            let plain = rest
                .find(|c: char| c == '"' || c == '\\' || c < ' ')
                .ok_or(self.malformed())?;
            out.push_str(&rest[..plain]);
            self.at += plain;
            if self.skip("\"") {
                return Ok(out);
            }
            out.push(self.escape()?);
        }
    }

    fn escape(&mut self) -> Result<char, ReadError> {
        for (spelled, c) in [("\\n", '\n'), ("\\\"", '"'), ("\\\\", '\\'), ("\\t", '\t')] {
            if self.skip(spelled) {
                return Ok(c);
            }
        }
        let c = match self.rest().as_bytes() {
            [
                b'\\',
                b'u',
                b'0',
                b'0',
                high @ (b'0' | b'1'),
                low @ (b'0'..=b'9' | b'a'..=b'f'),
                ..,
            ] => {
                let low = if low.is_ascii_digit() {
                    low - b'0'
                } else {
                    low - b'a' + 10
                };
                16 * (high - b'0') + low
            }
            _ => return Err(self.malformed()),
        };
        if matches!(c, 0 | b'\n' | b'\t' | b'\r') {
            return Err(self.malformed());
        }
        self.at += 6;
        Ok(char::from(c))
    }

    fn ops(&mut self) -> Result<(Vec<Op>, Vec<u16>), ReadError> {
        let mut ops = Vec::new();
        let mut inserted = Vec::new();
        while !self.skip("]") {
            if ops.len() == MAX_EDITS {
                return Err(ReadError::TooMany);
            }
            self.comma(ops.len())?;
            self.expect("[")?;
            let keep = self.length()?;
            self.expect(",")?;
            let delete = self.length()?;
            self.expect(",")?;
            let insert: Vec<u16> = self.string()?.encode_utf16().collect();
            text::check(&insert).map_err(|_| self.malformed())?;
            let continues = self.skip(",1");
            self.expect("]")?;
            ops.push(Op {
                keep,
                insert: insert.len() as u32,
                delete,
                continues,
            });
            inserted.extend(insert);
        }
        Ok((ops, inserted))
    }

    fn selections(&mut self) -> Result<Vec<Selection>, ReadError> {
        let mut selections = Vec::new();
        while !self.skip("]") {
            if selections.len() == MAX_SELECTIONS {
                return Err(ReadError::TooMany);
            }
            self.comma(selections.len())?;
            self.expect("[")?;
            let anchor = self.length()?;
            self.expect(",")?;
            let head = self.length()?;
            self.expect("]")?;
            selections.push(Selection { anchor, head });
        }
        if selections.is_empty() {
            return Err(self.malformed());
        }
        Ok(selections)
    }

    // Base64url without padding, as in core ADR 0056.
    fn hash(&mut self) -> Result<[u8; 32], ReadError> {
        self.expect("\"")?;
        let spelled = self.rest().as_bytes().get(..43).ok_or(self.malformed())?;
        let mut hash = [0u8; 32];
        let (mut bits, mut held, mut filled) = (0u32, 0u32, 0usize);
        for byte in spelled {
            let value = ALPHABET
                .iter()
                .position(|letter| letter == byte)
                .ok_or(self.malformed())?;
            bits = (bits << 6) | value as u32;
            held += 6;
            if held >= 8 {
                held -= 8;
                hash[filled] = (bits >> held) as u8;
                filled += 1;
                bits &= (1 << held) - 1;
            }
        }
        if bits != 0 {
            return Err(self.malformed());
        }
        self.at += 43;
        self.expect("\"")?;
        Ok(hash)
    }
}

fn comma(out: &mut String, index: usize) {
    if index > 0 {
        out.push(',');
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_selections(out: &mut String, selections: &[Selection]) {
    out.push_str(r#","sel":["#);
    for (index, selection) in selections.iter().take(MAX_SELECTIONS).enumerate() {
        comma(out, index);
        let _ = write!(out, "[{},{}]", selection.anchor, selection.head);
    }
    out.push(']');
}

fn write_hash(out: &mut String, hash: &[u8; 32]) {
    out.push('"');
    for three in hash.chunks(3) {
        let bits = three
            .iter()
            .enumerate()
            .fold(0u32, |bits, (index, byte)| bits | u32::from(*byte) << (16 - 8 * index));
        for index in 0..=three.len() {
            out.push(char::from(ALPHABET[(bits >> (18 - 6 * index)) as usize & 63]));
        }
    }
    out.push('"');
}

fn unit_len(unit: u16) -> usize {
    match unit {
        0x09 | 0x0A | 0x22 | 0x5C => 2,
        0..0x20 => 6,
        _ => text::utf8_len(&[unit]),
    }
}

pub(crate) fn json_len(units: &[u16]) -> usize {
    units.iter().map(|unit| unit_len(*unit)).sum()
}

// How many units go into `room` bytes of JSON without cutting a surrogate pair.
pub(crate) fn fitting(units: &[u16], room: usize) -> usize {
    let mut used = 0;
    let fits = units
        .iter()
        .take_while(|unit| {
            used += unit_len(**unit);
            used <= room
        })
        .count();
    let cuts = fits > 0 && fits < units.len() && text::is_high(units[fits - 1]);
    fits - usize::from(cuts)
}
