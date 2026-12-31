//! The Memcached text protocol on the wire: the commands the driver
//! sends, how they are written, and a reader that turns the bytes of one
//! reply back into a value.

use std::fmt::Write as _;

/// The longest key the text protocol accepts, in bytes.
pub(crate) const MAX_KEY_LEN: usize = 250;

/// The most of a value one key window shows. A value can be as large as
/// the server's item limit (`-I`, up to a gigabyte), so the window is cut
/// and said to be cut rather than held whole.
pub(crate) const VALUE_WINDOW_BYTES: usize = 1024 * 1024;

/// A reply line longer than this is not one Memcached sends.
const MAX_LINE_LEN: usize = 64 * 1024;

/// The server's largest item size setting. A longer data block is not a
/// reply.
const MAX_VALUE_LEN: usize = 1 << 30;

/// A storage verb, which carries a data block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StorageVerb {
    Set,
    Add,
    Replace,
    Append,
    Prepend,
}

impl StorageVerb {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::Add => "add",
            Self::Replace => "replace",
            Self::Append => "append",
            Self::Prepend => "prepend",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "set" => Self::Set,
            "add" => Self::Add,
            "replace" => Self::Replace,
            "append" => Self::Append,
            "prepend" => Self::Prepend,
            _ => return None,
        })
    }
}

/// One command of the text protocol. The console takes a stored value as
/// the last argument of the line rather than a separate data block, so a
/// statement stays one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Get {
        keys: Vec<Vec<u8>>,
        with_cas: bool,
    },
    GetAndTouch {
        exptime: i64,
        keys: Vec<Vec<u8>>,
        with_cas: bool,
    },
    Store {
        verb: StorageVerb,
        key: Vec<u8>,
        flags: u32,
        exptime: i64,
        value: Vec<u8>,
    },
    Cas {
        key: Vec<u8>,
        flags: u32,
        exptime: i64,
        unique: u64,
        value: Vec<u8>,
    },
    Touch {
        key: Vec<u8>,
        exptime: i64,
    },
    Delete {
        key: Vec<u8>,
    },
    Incr {
        key: Vec<u8>,
        delta: u64,
    },
    Decr {
        key: Vec<u8>,
        delta: u64,
    },
    FlushAll {
        delay: Option<i64>,
    },
    Stats {
        arguments: Vec<String>,
    },
    Version,
    Metadump {
        selector: String,
    },
}

/// What a command's reply looks like, so the reader knows when it is
/// whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplyShape {
    /// `VALUE` blocks closed by `END`, the reply to `get` and its kin.
    Values,
    /// Lines closed by `END`, the reply to `stats` and `metadump`.
    Lines,
    /// One status line such as `STORED`, `DELETED`, `VERSION 1.6.45` or a
    /// counter's new value.
    Status,
}

impl Command {
    pub(crate) fn reply_shape(&self) -> ReplyShape {
        match self {
            Self::Get { .. } | Self::GetAndTouch { .. } => ReplyShape::Values,
            Self::Stats { arguments } if Self::stats_changes_server(arguments) => ReplyShape::Status,
            Self::Stats { .. } | Self::Metadump { .. } => ReplyShape::Lines,
            _ => ReplyShape::Status,
        }
    }

    /// `stats reset`, `stats detail on|off` and `stats sizes_enable |
    /// sizes_disable` answer one status line with no `END`. Every other
    /// `stats` form reads.
    pub(crate) fn stats_changes_server(arguments: &[String]) -> bool {
        let mut words = arguments.iter().map(|word| word.to_ascii_lowercase());
        match words.next().as_deref() {
            Some("reset" | "sizes_enable" | "sizes_disable") => true,
            Some("detail") => words.next().is_some_and(|second| second != "dump"),
            _ => false,
        }
    }

    /// The bytes the text protocol takes for this command, the data block
    /// included.
    pub(crate) fn wire_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::Get { keys, with_cas } => {
                line(&mut out, &[token(if *with_cas { "gets" } else { "get" })], keys);
            }
            Self::GetAndTouch {
                exptime,
                keys,
                with_cas,
            } => {
                line(
                    &mut out,
                    &[
                        token(if *with_cas { "gats" } else { "gat" }),
                        token(&exptime.to_string()),
                    ],
                    keys,
                );
            }
            Self::Store {
                verb,
                key,
                flags,
                exptime,
                value,
            } => {
                let (flags, exptime) = (flags.to_string(), exptime.to_string());
                block(
                    &mut out,
                    &[
                        verb.as_str().as_bytes(),
                        key.as_slice(),
                        flags.as_bytes(),
                        exptime.as_bytes(),
                    ],
                    value,
                );
            }
            Self::Cas {
                key,
                flags,
                exptime,
                unique,
                value,
            } => {
                let (flags, exptime, unique) = (flags.to_string(), exptime.to_string(), unique.to_string());
                block_with_tail(
                    &mut out,
                    &[&b"cas"[..], key.as_slice(), flags.as_bytes(), exptime.as_bytes()],
                    value,
                    &[unique.as_bytes()],
                );
            }
            Self::Touch { key, exptime } => {
                line(
                    &mut out,
                    &[token("touch")],
                    &[key.clone(), exptime.to_string().into_bytes()],
                );
            }
            Self::Delete { key } => line(&mut out, &[token("delete")], std::slice::from_ref(key)),
            Self::Incr { key, delta } => {
                line(
                    &mut out,
                    &[token("incr")],
                    &[key.clone(), delta.to_string().into_bytes()],
                );
            }
            Self::Decr { key, delta } => {
                line(
                    &mut out,
                    &[token("decr")],
                    &[key.clone(), delta.to_string().into_bytes()],
                );
            }
            Self::FlushAll { delay } => match delay {
                Some(delay) => line(&mut out, &[token("flush_all"), token(&delay.to_string())], &[]),
                None => line(&mut out, &[token("flush_all")], &[]),
            },
            Self::Stats { arguments } => {
                let words: Vec<Vec<u8>> = arguments.iter().map(|word| word.clone().into_bytes()).collect();
                line(&mut out, &[token("stats")], &words);
            }
            Self::Version => line(&mut out, &[token("version")], &[]),
            Self::Metadump { selector } => {
                line(
                    &mut out,
                    &[token("lru_crawler"), token("metadump")],
                    &[selector.clone().into_bytes()],
                );
            }
        }
        out
    }
}

fn token(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn line(out: &mut Vec<u8>, head: &[Vec<u8>], tail: &[Vec<u8>]) {
    let mut first = true;
    for word in head.iter().chain(tail) {
        if !first {
            out.push(b' ');
        }
        first = false;
        out.extend_from_slice(word);
    }
    out.extend_from_slice(b"\r\n");
}

fn block(out: &mut Vec<u8>, head: &[&[u8]], value: &[u8]) {
    block_with_tail(out, head, value, &[]);
}

// `<head...> <bytes> <tail...>\r\n<value>\r\n`, as a storage command and
// `cas` lay their header out around the byte count.
fn block_with_tail(out: &mut Vec<u8>, head: &[&[u8]], value: &[u8], tail: &[&[u8]]) {
    let mut first = true;
    for word in head {
        if !first {
            out.push(b' ');
        }
        first = false;
        out.extend_from_slice(word);
    }
    let _ = write!(ByteWriter(out), " {}", value.len());
    for word in tail {
        out.push(b' ');
        out.extend_from_slice(word);
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(value);
    out.extend_from_slice(b"\r\n");
}

struct ByteWriter<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for ByteWriter<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0.extend_from_slice(text.as_bytes());
        Ok(())
    }
}

/// One item a `get` or `gets` read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) key: String,
    pub(crate) flags: u32,
    pub(crate) data: Vec<u8>,
    pub(crate) unique: Option<u64>,
}

/// A whole reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reply {
    Values(Vec<Item>),
    /// `truncated` says the reader stopped at its line limit before
    /// `END`, so the rest is still on the wire.
    Lines {
        lines: Vec<String>,
        truncated: bool,
    },
    Status(String),
}

/// An error reply the server sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerError {
    pub(crate) kind: ServerErrorKind,
    pub(crate) message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerErrorKind {
    Error,
    ClientError,
    ServerError,
    Busy,
}

impl ServerErrorKind {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::ClientError => "CLIENT_ERROR",
            Self::ServerError => "SERVER_ERROR",
            Self::Busy => "BUSY",
        }
    }
}

impl ServerError {
    /// `CLIENT_ERROR unauthenticated` is what a server started with an
    /// auth file says to any command before the login carries the user
    /// and password.
    pub(crate) fn needs_authentication(&self) -> bool {
        self.kind == ServerErrorKind::ClientError && self.message.to_ascii_lowercase().contains("unauthenticated")
    }
}

/// What the reader could not make sense of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProtocolError {
    MalformedLine(String),
    LineTooLong,
    ValueTooLong,
    Server(ServerError),
}

/// Reads one reply from bytes fed in pieces. A reply can be large, so
/// lines already read are kept rather than scanned again as more bytes
/// arrive.
pub(crate) struct ReplyReader {
    shape: ReplyShape,
    line_limit: usize,
    buffer: Vec<u8>,
    cursor: usize,
    values: Vec<Item>,
    lines: Vec<String>,
    truncated: bool,
    pending: Option<PendingValue>,
}

struct PendingValue {
    key: String,
    flags: u32,
    length: usize,
    unique: Option<u64>,
}

impl ReplyReader {
    pub(crate) fn new(shape: ReplyShape, line_limit: usize) -> Self {
        Self {
            shape,
            line_limit,
            buffer: Vec::new(),
            cursor: 0,
            values: Vec::new(),
            lines: Vec::new(),
            truncated: false,
            pending: None,
        }
    }

    pub(crate) fn append(&mut self, bytes: &[u8]) {
        if self.cursor > 1 << 16 {
            self.buffer.drain(..self.cursor);
            self.cursor = 0;
        }
        self.buffer.extend_from_slice(bytes);
    }

    /// The reply once it is whole, or `None` while more bytes are needed.
    pub(crate) fn reply(&mut self) -> Result<Option<Reply>, ProtocolError> {
        loop {
            if let Some(pending) = self.pending.take() {
                let end = self.cursor + pending.length + 2;
                if self.buffer.len() < end {
                    self.pending = Some(pending);
                    return Ok(None);
                }
                let data = self.buffer[self.cursor..self.cursor + pending.length].to_vec();
                if self.buffer[self.cursor + pending.length] != b'\r'
                    || self.buffer[self.cursor + pending.length + 1] != b'\n'
                {
                    return Err(ProtocolError::MalformedLine(format!("VALUE {}", pending.key)));
                }
                self.cursor = end;
                self.values.push(Item {
                    key: pending.key,
                    flags: pending.flags,
                    data,
                    unique: pending.unique,
                });
                continue;
            }
            let Some(line) = self.next_line()? else {
                return Ok(None);
            };
            if let Some(error) = server_error(&line) {
                return Err(ProtocolError::Server(error));
            }
            match self.shape {
                ReplyShape::Status => return Ok(Some(Reply::Status(line))),
                ReplyShape::Lines => {
                    if line == "END" {
                        return Ok(Some(Reply::Lines {
                            lines: std::mem::take(&mut self.lines),
                            truncated: false,
                        }));
                    }
                    // A reset or detail form answers `OK` with no `END`.
                    if line == "OK" && self.lines.is_empty() {
                        return Ok(Some(Reply::Lines {
                            lines: Vec::new(),
                            truncated: false,
                        }));
                    }
                    if self.lines.len() >= self.line_limit {
                        self.truncated = true;
                        return Ok(Some(Reply::Lines {
                            lines: std::mem::take(&mut self.lines),
                            truncated: true,
                        }));
                    }
                    self.lines.push(line);
                }
                ReplyShape::Values => {
                    if line == "END" {
                        return Ok(Some(Reply::Values(std::mem::take(&mut self.values))));
                    }
                    self.pending = Some(parse_value_header(&line)?);
                }
            }
        }
    }

    fn next_line(&mut self) -> Result<Option<String>, ProtocolError> {
        let rest = &self.buffer[self.cursor..];
        let Some(newline) = rest.iter().position(|byte| *byte == b'\n') else {
            if rest.len() > MAX_LINE_LEN {
                return Err(ProtocolError::LineTooLong);
            }
            return Ok(None);
        };
        let end = self.cursor + newline;
        let line_end = if end > self.cursor && self.buffer[end - 1] == b'\r' {
            end - 1
        } else {
            end
        };
        let line = String::from_utf8_lossy(&self.buffer[self.cursor..line_end]).into_owned();
        self.cursor = end + 1;
        Ok(Some(line))
    }
}

fn server_error(line: &str) -> Option<ServerError> {
    let kind = if line == "ERROR" {
        ServerErrorKind::Error
    } else if line.starts_with("CLIENT_ERROR") {
        ServerErrorKind::ClientError
    } else if line.starts_with("SERVER_ERROR") {
        ServerErrorKind::ServerError
    } else if line.starts_with("BUSY") {
        ServerErrorKind::Busy
    } else {
        return None;
    };
    let message = line.strip_prefix(kind.code()).unwrap_or("").trim_start().to_owned();
    Some(ServerError { kind, message })
}

fn parse_value_header(line: &str) -> Result<PendingValue, ProtocolError> {
    let malformed = || ProtocolError::MalformedLine(line.to_owned());
    let mut parts = line.split(' ');
    if parts.next() != Some("VALUE") {
        return Err(malformed());
    }
    let key = parts.next().ok_or_else(malformed)?.to_owned();
    let flags = parts.next().and_then(|text| text.parse().ok()).ok_or_else(malformed)?;
    let length: usize = parts.next().and_then(|text| text.parse().ok()).ok_or_else(malformed)?;
    if length > MAX_VALUE_LEN {
        return Err(ProtocolError::ValueTooLong);
    }
    let unique = match parts.next() {
        Some(text) => Some(text.parse().map_err(|_| malformed())?),
        None => None,
    };
    Ok(PendingValue {
        key,
        flags,
        length,
        unique,
    })
}

/// Whether `bytes` is a key the text protocol can carry: 1 to 250 bytes
/// with no space or control character.
pub(crate) fn is_valid_key(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.len() <= MAX_KEY_LEN && !bytes.iter().any(|byte| *byte <= 0x20 || *byte == 0x7F)
}

/// A key's name as text that reads back to the same bytes.
///
/// A valid key is ASCII-printable with no space, so it is shown as it is
/// unless it opens with `"`; any other, which only a key stored through
/// the binary protocol can be, is written as a quoted argument.
pub fn key_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) if is_valid_key(bytes) && !text.starts_with('"') => text.to_owned(),
        _ => quoted_argument(bytes),
    }
}

/// The bytes a name from `key_text` stands for, or `None` for quoted text
/// that is not one argument.
pub fn key_bytes(text: &str) -> Option<Vec<u8>> {
    if !text.starts_with('"') {
        return Some(text.as_bytes().to_vec());
    }
    let mut arguments = crate::command::tokenize(text).ok()?;
    match arguments.len() {
        1 => arguments.pop(),
        _ => None,
    }
}

/// `bytes` as one double-quoted argument, with C escapes for what the
/// tokenizer would read otherwise.
pub(crate) fn quoted_argument(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() + 2);
    text.push('"');
    let mut rest = bytes;
    while !rest.is_empty() {
        let (valid, invalid) = match std::str::from_utf8(rest) {
            Ok(valid) => (valid, &[][..]),
            Err(error) => {
                let (valid, invalid) = rest.split_at(error.valid_up_to());
                (std::str::from_utf8(valid).unwrap_or_default(), invalid)
            }
        };
        for c in valid.chars() {
            match c {
                '"' => text.push_str("\\\""),
                '\\' => text.push_str("\\\\"),
                '\n' => text.push_str("\\n"),
                '\r' => text.push_str("\\r"),
                '\t' => text.push_str("\\t"),
                c if c.is_control() => {
                    let mut buffer = [0; 4];
                    for byte in c.encode_utf8(&mut buffer).bytes() {
                        let _ = write!(text, "\\x{byte:02x}");
                    }
                }
                c => text.push(c),
            }
        }
        match invalid.split_first() {
            Some((byte, after)) => {
                let _ = write!(text, "\\x{byte:02x}");
                rest = after;
            }
            None => rest = &[],
        }
    }
    text.push('"');
    text
}

/// A metadump key, which the crawler writes URL-encoded.
pub(crate) fn percent_decode(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        if byte != b'%' {
            bytes.push(byte);
            rest = after;
            continue;
        }
        let hex = after.get(..2)?;
        let decoded = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
        bytes.push(decoded);
        rest = &after[2..];
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(shape: ReplyShape, bytes: &[u8]) -> Result<Option<Reply>, ProtocolError> {
        let mut reader = ReplyReader::new(shape, usize::MAX);
        reader.append(bytes);
        reader.reply()
    }

    #[test]
    fn a_storage_command_writes_its_header_then_its_data_block() {
        let command = Command::Store {
            verb: StorageVerb::Set,
            key: b"user:1".to_vec(),
            flags: 5,
            exptime: 0,
            value: b"hi".to_vec(),
        };

        assert_eq!(command.wire_bytes(), b"set user:1 5 0 2\r\nhi\r\n");
    }

    #[test]
    fn cas_puts_the_unique_after_the_byte_count() {
        let command = Command::Cas {
            key: b"k".to_vec(),
            flags: 0,
            exptime: 0,
            unique: 42,
            value: b"abc".to_vec(),
        };

        assert_eq!(command.wire_bytes(), b"cas k 0 0 3 42\r\nabc\r\n");
    }

    #[test]
    fn get_and_version_write_one_line() {
        assert_eq!(
            Command::Get {
                keys: vec![b"a".to_vec(), b"b".to_vec()],
                with_cas: true
            }
            .wire_bytes(),
            b"gets a b\r\n"
        );
        assert_eq!(Command::Version.wire_bytes(), b"version\r\n");
        assert_eq!(Command::FlushAll { delay: Some(30) }.wire_bytes(), b"flush_all 30\r\n");
        assert_eq!(Command::FlushAll { delay: None }.wire_bytes(), b"flush_all\r\n");
    }

    #[test]
    fn a_value_reply_keeps_the_data_block_whole() {
        let reply = read(ReplyShape::Values, b"VALUE k 5 2 7\r\nhi\r\nEND\r\n")
            .unwrap()
            .unwrap();

        assert_eq!(
            reply,
            Reply::Values(vec![Item {
                key: "k".to_owned(),
                flags: 5,
                data: b"hi".to_vec(),
                unique: Some(7),
            }])
        );
    }

    #[test]
    fn a_data_block_that_holds_a_newline_is_read_by_its_byte_count() {
        let reply = read(ReplyShape::Values, b"VALUE k 0 4\r\na\r\nb\r\nEND\r\n")
            .unwrap()
            .unwrap();

        assert_eq!(
            reply,
            Reply::Values(vec![Item {
                key: "k".to_owned(),
                flags: 0,
                data: b"a\r\nb".to_vec(),
                unique: None
            }])
        );
    }

    #[test]
    fn a_missing_key_reads_as_no_values() {
        assert_eq!(
            read(ReplyShape::Values, b"END\r\n").unwrap().unwrap(),
            Reply::Values(Vec::new())
        );
    }

    #[test]
    fn a_status_line_is_the_whole_reply() {
        assert_eq!(
            read(ReplyShape::Status, b"STORED\r\n").unwrap().unwrap(),
            Reply::Status("STORED".to_owned())
        );
    }

    #[test]
    fn an_error_reply_is_the_command_failing() {
        let error = read(ReplyShape::Status, b"CLIENT_ERROR bad command line format\r\n").unwrap_err();

        assert_eq!(
            error,
            ProtocolError::Server(ServerError {
                kind: ServerErrorKind::ClientError,
                message: "bad command line format".to_owned(),
            })
        );
        assert!(matches!(
            read(ReplyShape::Status, b"ERROR\r\n"),
            Err(ProtocolError::Server(_))
        ));
    }

    #[test]
    fn a_reply_needs_more_bytes_until_it_is_whole() {
        let mut reader = ReplyReader::new(ReplyShape::Values, usize::MAX);
        reader.append(b"VALUE k 0 5\r\nhe");
        assert_eq!(reader.reply().unwrap(), None);
        reader.append(b"llo\r\nEND\r\n");
        assert_eq!(
            reader.reply().unwrap(),
            Some(Reply::Values(vec![Item {
                key: "k".to_owned(),
                flags: 0,
                data: b"hello".to_vec(),
                unique: None
            }]))
        );
    }

    #[test]
    fn a_line_listing_stops_at_its_limit_and_says_so() {
        let mut reader = ReplyReader::new(ReplyShape::Lines, 2);
        reader.append(b"STAT a 1\r\nSTAT b 2\r\nSTAT c 3\r\nEND\r\n");

        assert_eq!(
            reader.reply().unwrap(),
            Some(Reply::Lines {
                lines: vec!["STAT a 1".to_owned(), "STAT b 2".to_owned()],
                truncated: true
            })
        );
    }

    #[test]
    fn unauthenticated_is_told_apart() {
        let error = ServerError {
            kind: ServerErrorKind::ClientError,
            message: "unauthenticated".to_owned(),
        };
        assert!(error.needs_authentication());
        assert!(
            !ServerError {
                kind: ServerErrorKind::Error,
                message: String::new()
            }
            .needs_authentication()
        );
    }

    #[test]
    fn a_valid_key_is_shown_as_it_is_and_an_odd_one_is_quoted() {
        assert_eq!(key_text(b"user:1"), "user:1");
        assert_eq!(key_bytes("user:1").as_deref(), Some(&b"user:1"[..]));
        assert_eq!(key_text(b"with space"), r#""with space""#);
        assert_eq!(key_text(b"\xff\x00raw"), r#""\xff\x00raw""#);
        assert_eq!(key_bytes(r#""\xff\x00raw""#).as_deref(), Some(&b"\xff\x00raw"[..]));
        assert_eq!(key_bytes("\"open"), None);
    }

    #[test]
    fn a_metadump_key_is_percent_decoded() {
        assert_eq!(percent_decode("user%3A1").as_deref(), Some(&b"user:1"[..]));
        assert_eq!(percent_decode("plain").as_deref(), Some(&b"plain"[..]));
        assert_eq!(percent_decode("%zz"), None);
    }

    #[test]
    fn stats_that_changes_the_server_answers_one_status_line() {
        assert!(Command::stats_changes_server(&["reset".to_owned()]));
        assert!(Command::stats_changes_server(&["detail".to_owned(), "on".to_owned()]));
        assert!(!Command::stats_changes_server(&[
            "detail".to_owned(),
            "dump".to_owned()
        ]));
        assert!(!Command::stats_changes_server(&["items".to_owned()]));
    }
}
