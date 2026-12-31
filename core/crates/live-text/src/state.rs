use std::fmt;

use crate::change::Change;
use crate::error::StateError;
use crate::limits::{FORMAT, MAX_MERGED_BYTES};
use crate::session::Writer;
use crate::shape::{Op, Shape};
use crate::text::Hidden;

// The layout below, apart from the log's own format: a newer app may store more and still know old logs.
const STATE_FORMAT: u8 = 1;

/// What a device stores to go on after a crash, before each batch goes out. It holds the query in clear, so it is
/// stored sealed. The undo list and the cursors are not in it.
///
/// Store the sealed bytes of the batch that goes out in the same write. They are not in here and can't be made again:
/// `send` gives nothing while `sent` is there, and the seal needs the history as it was at `Sent::after`.
#[derive(Clone, PartialEq, Eq)]
pub struct State {
    pub format: u32,
    pub me: Writer,
    pub position: u64,
    pub floor: u64,
    pub text: String,
    pub history: Vec<(Writer, Shape)>,
    pub count: u64,
    pub sent: Option<Sent>,
    pub unsent: Change,
    pub run: Vec<(u32, u32)>,
    pub returns: u32,
    pub send_from: u64,
    pub longest: u64,
    pub split_by: Option<Writer>,
    pub matched: bool,
    /// No cursor message of this session has a higher count.
    pub said: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub count: u64,
    pub after: u64,
    pub change: Change,
    pub mark: bool,
    pub run: Vec<(u32, u32)>,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State")
            .field("me", &self.me)
            .field("position", &self.position)
            .field("floor", &self.floor)
            .field("text", &Hidden(self.text.len()))
            .field("count", &self.count)
            .field("sent", &self.sent)
            .field("unsent", &self.unsent)
            .field("split_by", &self.split_by)
            .finish_non_exhaustive()
    }
}

impl State {
    pub fn write(&self) -> Vec<u8> {
        let mut out = vec![STATE_FORMAT];
        number(&mut out, self.format.into());
        out.extend_from_slice(&self.me.0.to_be_bytes());
        for value in [
            self.position,
            self.floor,
            self.count,
            self.send_from,
            self.longest,
            self.said,
        ] {
            number(&mut out, value);
        }
        number(&mut out, self.returns.into());
        out.push(self.split_by.is_some().into());
        if let Some(writer) = self.split_by {
            out.extend_from_slice(&writer.0.to_be_bytes());
        }
        out.push(self.matched.into());
        string(&mut out, &self.text);
        number(&mut out, self.history.len() as u64);
        for (writer, shape) in &self.history {
            out.extend_from_slice(&writer.0.to_be_bytes());
            write_shape(&mut out, shape);
        }
        write_change(&mut out, &self.unsent);
        write_run(&mut out, &self.run);
        out.push(self.sent.is_some().into());
        if let Some(sent) = &self.sent {
            number(&mut out, sent.count);
            number(&mut out, sent.after);
            out.push(sent.mark.into());
            write_change(&mut out, &sent.change);
            write_run(&mut out, &sent.run);
        }
        out
    }

    pub fn read(bytes: &[u8]) -> Result<Self, StateError> {
        let mut reader = Reader(bytes);
        if reader.byte()? != STATE_FORMAT {
            return Err(StateError::UnknownFormat);
        }
        let format = reader.small()?;
        if format != FORMAT {
            return Err(StateError::UnknownFormat);
        }
        let me = reader.writer()?;
        let [position, floor, count, send_from, longest, said] = [(); 6].map(|()| reader.number());
        let returns = reader.small()?;
        let split_by = if reader.flag()? { Some(reader.writer()?) } else { None };
        let matched = reader.flag()?;
        let text = reader.string()?;
        let history = reader.list(|reader| Ok((reader.writer()?, reader.shape()?)))?;
        let unsent = reader.change()?;
        let run = reader.run()?;
        let sent = if reader.flag()? {
            Some(Sent {
                count: reader.number()?,
                after: reader.number()?,
                mark: reader.flag()?,
                change: reader.change()?,
                run: reader.run()?,
            })
        } else {
            None
        };
        if !reader.0.is_empty() {
            return Err(StateError::Inconsistent);
        }
        Ok(Self {
            format,
            me,
            position: position?,
            floor: floor?,
            text,
            history,
            count: count?,
            sent,
            unsent,
            run,
            returns,
            send_from: send_from?,
            longest: longest?.min(MAX_MERGED_BYTES as u64),
            split_by,
            matched,
            said: said?,
        })
    }
}

// Seven bits a byte, the lowest first. The top bit says that more follow.
fn number(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn string(out: &mut Vec<u8>, text: &str) {
    number(out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

fn write_shape(out: &mut Vec<u8>, shape: &Shape) {
    number(out, shape.before().into());
    number(out, shape.ops().len() as u64);
    for op in shape.ops() {
        number(out, op.keep.into());
        number(out, u64::from(op.insert) << 1 | u64::from(op.continues));
        number(out, op.delete.into());
    }
}

fn write_change(out: &mut Vec<u8>, change: &Change) {
    write_shape(out, &change.shape);
    string(out, &String::from_utf16_lossy(&change.inserted));
}

fn write_run(out: &mut Vec<u8>, run: &[(u32, u32)]) {
    number(out, run.len() as u64);
    for (start, end) in run {
        number(out, (*start).into());
        number(out, (*end).into());
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], StateError> {
        let (taken, rest) = self.0.split_at_checked(length).ok_or(StateError::Inconsistent)?;
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], StateError> {
        self.take(N)?.try_into().map_err(|_| StateError::Inconsistent)
    }

    fn byte(&mut self) -> Result<u8, StateError> {
        self.array::<1>().map(|[byte]| byte)
    }

    fn flag(&mut self) -> Result<bool, StateError> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(StateError::Inconsistent),
        }
    }

    fn number(&mut self) -> Result<u64, StateError> {
        let mut value = 0;
        for shift in (0..63).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7F) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(StateError::Inconsistent)
    }

    fn small(&mut self) -> Result<u32, StateError> {
        self.number()?.try_into().map_err(|_| StateError::Inconsistent)
    }

    fn writer(&mut self) -> Result<Writer, StateError> {
        self.array().map(|bytes| Writer(u128::from_be_bytes(bytes)))
    }

    fn string(&mut self) -> Result<String, StateError> {
        let length = self.small()?;
        let bytes = self.take(length as usize)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| StateError::Inconsistent)
    }

    // No room is set aside for the length it names, since a damaged one could name anything.
    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Result<T, StateError>) -> Result<Vec<T>, StateError> {
        let length = self.small()?;
        (0..length).map(|_| item(self)).collect()
    }

    fn shape(&mut self) -> Result<Shape, StateError> {
        let before = self.small()?;
        let ops = self.list(|reader| {
            let keep = reader.small()?;
            let insert = reader.small()?;
            Ok(Op {
                keep,
                insert: insert >> 1,
                delete: reader.small()?,
                continues: insert & 1 == 1,
            })
        })?;
        Shape::new(before, &ops).ok_or(StateError::Inconsistent)
    }

    fn change(&mut self) -> Result<Change, StateError> {
        let shape = self.shape()?;
        let inserted = self.string()?.encode_utf16().collect();
        Ok(Change { shape, inserted })
    }

    fn run(&mut self) -> Result<Vec<(u32, u32)>, StateError> {
        self.list(|reader| Ok((reader.small()?, reader.small()?)))
    }
}
