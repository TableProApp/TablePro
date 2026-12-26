use tablepro_core::debug::{ConnectBackFailure, DebugError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JdwpError {
    Malformed,
    HandshakeFailed,
    Closed,
    Reply(u16),
    TimedOut,
}

impl From<JdwpError> for DebugError {
    fn from(error: JdwpError) -> Self {
        match error {
            JdwpError::Malformed => Self::MalformedReply,
            JdwpError::HandshakeFailed => Self::ConnectBack(ConnectBackFailure::HandshakeFailed),
            JdwpError::Closed => Self::Ended,
            JdwpError::Reply(number) => Self::DebuggerRefused { number },
            JdwpError::TimedOut => Self::DebuggerSilent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum IdKind {
    Field,
    Method,
    Object,
    ReferenceType,
    Frame,
}

// How many bytes each kind of id takes. The peer chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct IdSizes {
    pub(super) field: usize,
    pub(super) method: usize,
    pub(super) object: usize,
    pub(super) reference_type: usize,
    pub(super) frame: usize,
}

impl IdSizes {
    // As every release from 11.2 to 23.26 answers.
    pub(super) const ORACLE: Self = Self {
        field: 4,
        method: 4,
        object: 4,
        reference_type: 4,
        frame: 8,
    };

    pub(super) fn read(reply: &[u8]) -> Result<Self, JdwpError> {
        let mut reader = Reader::new(reply, Self::ORACLE);
        let mut size = || match usize::try_from(reader.i32()?) {
            Ok(size @ 1..=8) => Ok(size),
            _ => Err(JdwpError::Malformed),
        };
        Ok(Self {
            field: size()?,
            method: size()?,
            object: size()?,
            reference_type: size()?,
            frame: size()?,
        })
    }

    fn of(self, kind: IdKind) -> usize {
        match kind {
            IdKind::Field => self.field,
            IdKind::Method => self.method,
            IdKind::Object => self.object,
            IdKind::ReferenceType => self.reference_type,
            IdKind::Frame => self.frame,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Location {
    pub(super) type_tag: u8,
    pub(super) class: u64,
    pub(super) method: u64,
    pub(super) index: i64,
}

impl Location {
    pub(super) fn new(class: u64, method: u64, index: i64) -> Self {
        Self {
            type_tag: 1,
            class,
            method,
            index,
        }
    }
}

// Every PL/SQL value is an object. What else the protocol can send holds nothing to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JdwpValue {
    Primitive,
    Object(u64),
}

impl JdwpValue {
    pub(super) const OBJECT_TAG: u8 = b'L';
}

pub(super) struct Writer {
    pub(super) data: Vec<u8>,
    sizes: IdSizes,
}

impl Writer {
    pub(super) fn new(sizes: IdSizes) -> Self {
        Self {
            data: Vec::new(),
            sizes,
        }
    }

    pub(super) fn u8(&mut self, value: u8) {
        self.data.push(value);
    }

    pub(super) fn i32(&mut self, value: i32) {
        self.data.extend(value.to_be_bytes());
    }

    pub(super) fn count(&mut self, count: usize) {
        self.i32(i32::try_from(count).unwrap_or(i32::MAX));
    }

    pub(super) fn i64(&mut self, value: i64) {
        self.data.extend(value.to_be_bytes());
    }

    pub(super) fn string(&mut self, value: &str) {
        self.count(value.len());
        self.data.extend(value.as_bytes());
    }

    pub(super) fn id(&mut self, value: u64, kind: IdKind) {
        let bytes = value.to_be_bytes();
        self.data
            .extend(bytes.iter().skip(bytes.len().saturating_sub(self.sizes.of(kind))));
    }

    pub(super) fn location(&mut self, location: Location) {
        self.u8(location.type_tag);
        self.id(location.class, IdKind::ReferenceType);
        self.id(location.method, IdKind::Method);
        self.i64(location.index);
    }
}

#[derive(Debug)]
pub(super) struct Reader<'a> {
    rest: &'a [u8],
    pub(super) sizes: IdSizes,
}

impl<'a> Reader<'a> {
    pub(super) fn new(data: &'a [u8], sizes: IdSizes) -> Self {
        Self { rest: data, sizes }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], JdwpError> {
        let (taken, rest) = self.rest.split_at_checked(count).ok_or(JdwpError::Malformed)?;
        self.rest = rest;
        Ok(taken)
    }

    fn unsigned(&mut self, width: usize) -> Result<u64, JdwpError> {
        Ok(self
            .take(width)?
            .iter()
            .fold(0, |value, byte| value << 8 | u64::from(*byte)))
    }

    // How many elements follow, before a loop runs on it: never more than the bytes left could hold.
    pub(super) fn count(&mut self, least_size: usize) -> Result<usize, JdwpError> {
        usize::try_from(self.i32()?)
            .ok()
            .filter(|count| *count <= self.rest.len() / least_size.max(1))
            .ok_or(JdwpError::Malformed)
    }

    pub(super) fn u8(&mut self) -> Result<u8, JdwpError> {
        self.take(1)?.first().copied().ok_or(JdwpError::Malformed)
    }

    pub(super) fn i32(&mut self) -> Result<i32, JdwpError> {
        let bytes = self.take(4)?.try_into().map_err(|_| JdwpError::Malformed)?;
        Ok(i32::from_be_bytes(bytes))
    }

    pub(super) fn i64(&mut self) -> Result<i64, JdwpError> {
        let bytes = self.take(8)?.try_into().map_err(|_| JdwpError::Malformed)?;
        Ok(i64::from_be_bytes(bytes))
    }

    pub(super) fn string(&mut self) -> Result<String, JdwpError> {
        let length = usize::try_from(self.i32()?).map_err(|_| JdwpError::Malformed)?;
        let bytes = self.take(length)?;
        Ok(match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => bytes.iter().copied().map(char::from).collect(),
        })
    }

    pub(super) fn id(&mut self, kind: IdKind) -> Result<u64, JdwpError> {
        self.unsigned(self.sizes.of(kind))
    }

    pub(super) fn location(&mut self) -> Result<Location, JdwpError> {
        Ok(Location {
            type_tag: self.u8()?,
            class: self.id(IdKind::ReferenceType)?,
            method: self.id(IdKind::Method)?,
            index: self.i64()?,
        })
    }

    pub(super) fn value(&mut self) -> Result<JdwpValue, JdwpError> {
        let width = match self.u8()? {
            b'B' | b'Z' => 1,
            b'C' | b'S' => 2,
            b'I' | b'F' => 4,
            b'J' | b'D' => 8,
            b'V' => 0,
            _ => return self.id(IdKind::Object).map(JdwpValue::Object),
        };
        self.take(width)?;
        Ok(JdwpValue::Primitive)
    }
}

pub(super) const HANDSHAKE: &[u8; 14] = b"JDWP-Handshake";
pub(super) const HEADER_LENGTH: usize = 11;

// Nothing the debugger asks for comes near it. A larger length is a peer that wants its bytes buffered.
const MAX_LENGTH: usize = 16 * 1_024 * 1_024;

const REPLY_FLAG: u8 = 0x80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PacketKind {
    Command { set: u8, command: u8 },
    Reply { error: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    pub(super) id: u32,
    pub(super) kind: PacketKind,
    pub(super) body_length: usize,
}

impl Header {
    pub(super) fn read(bytes: [u8; HEADER_LENGTH]) -> Result<Self, JdwpError> {
        let [l0, l1, l2, l3, i0, i1, i2, i3, flags, first, second] = bytes;
        let length = usize::try_from(u32::from_be_bytes([l0, l1, l2, l3])).map_err(|_| JdwpError::Malformed)?;
        if !(HEADER_LENGTH..=MAX_LENGTH).contains(&length) {
            return Err(JdwpError::Malformed);
        }
        Ok(Self {
            id: u32::from_be_bytes([i0, i1, i2, i3]),
            kind: match flags & REPLY_FLAG {
                0 => PacketKind::Command {
                    set: first,
                    command: second,
                },
                _ => PacketKind::Reply {
                    error: u16::from_be_bytes([first, second]),
                },
            },
            body_length: length - HEADER_LENGTH,
        })
    }
}

pub(super) fn packet(id: u32, kind: PacketKind, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(HEADER_LENGTH + body.len()).unwrap_or(u32::MAX);
    let mut packet = Vec::with_capacity(HEADER_LENGTH + body.len());
    packet.extend(length.to_be_bytes());
    packet.extend(id.to_be_bytes());
    match kind {
        PacketKind::Command { set, command } => packet.extend([0, set, command]),
        PacketKind::Reply { error } => {
            packet.push(REPLY_FLAG);
            packet.extend(error.to_be_bytes());
        }
    }
    packet.extend(body);
    packet
}

#[cfg(test)]
#[path = "packet_tests.rs"]
mod tests;
