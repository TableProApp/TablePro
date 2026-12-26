//! A cursor's answer: one JSON entry per line, as the server produces
//! them.

use http_body_util::BodyExt;
use hyper::body::Incoming;
use tablepro_core::{DriverError, Value};
use tablepro_net::http::{RequestStage, network_error};

use crate::errors::statement_error;
use crate::hrana::{CursorHead, CursorLine, WireColumn};
use crate::wire_value::WireValue;

/// No entry holds more than one row, and SQLite holds a row to 1 GB. A
/// line past this is not one the driver reads a row from.
const LINE_LIMIT: usize = 512 << 20;

#[derive(Debug, PartialEq)]
pub(crate) enum CursorEntry {
    StepBegin { step: usize, columns: Vec<WireColumn> },
    Row(Vec<Value>),
    StepEnd { affected: u64 },
    StepError { step: usize, error: DriverError },
}

pub(crate) struct CursorReader {
    body: Incoming,
    lines: Lines,
    baton: Option<String>,
}

impl CursorReader {
    pub(crate) async fn open(body: Incoming) -> Result<Self, DriverError> {
        let mut reader = Self {
            body,
            lines: Lines::default(),
            baton: None,
        };
        let Some(line) = reader.line().await? else {
            return Err(unreadable("it is empty"));
        };
        let head: CursorHead = serde_json::from_slice(&line).map_err(unreadable)?;
        reader.baton = head.baton;
        Ok(reader)
    }

    /// What names the stream in its next request, once this answer has
    /// been read to its end. The server drops a stream whose answer was
    /// not.
    pub(crate) fn baton(&self) -> Option<String> {
        self.baton.clone()
    }

    /// The next entry the driver reads, or `None` at the end.
    pub(crate) async fn entry(&mut self) -> Result<Option<CursorEntry>, DriverError> {
        while let Some(line) = self.line().await? {
            if let Some(entry) = parse(&line)? {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    }

    async fn line(&mut self) -> Result<Option<Vec<u8>>, DriverError> {
        loop {
            if let Some(line) = self.lines.next() {
                return Ok(Some(line));
            }
            match self.body.frame().await {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        self.lines.push(&data)?;
                    }
                }
                Some(Err(error)) => return Err(network_error(&error, RequestStage::Statement)),
                None => return Ok(self.lines.rest()),
            }
        }
    }
}

fn parse(line: &[u8]) -> Result<Option<CursorEntry>, DriverError> {
    let line: CursorLine = serde_json::from_slice(line).map_err(unreadable)?;
    Ok(match (line.kind, line.error) {
        ("step_begin", _) => Some(CursorEntry::StepBegin {
            step: line.step,
            columns: line.cols,
        }),
        ("row", _) => Some(CursorEntry::Row(line.row.into_iter().map(WireValue::decode).collect())),
        ("step_end", _) => Some(CursorEntry::StepEnd {
            affected: line.affected_row_count,
        }),
        ("step_error", Some(error)) => Some(CursorEntry::StepError {
            step: line.step,
            error: statement_error(error),
        }),
        ("error", Some(error)) => return Err(statement_error(error)),
        // A server may add entries, as libSQL's does with its
        // replication index.
        _ => None,
    })
}

fn unreadable(reason: impl std::fmt::Display) -> DriverError {
    DriverError::Protocol(format!("the cursor's answer could not be read: {reason}"))
}

/// Bytes as they arrive, given back a line at a time.
#[derive(Debug, Default)]
struct Lines {
    held: Vec<u8>,
    start: usize,
    // Where no newline was found up to, so a long line is searched once.
    searched: usize,
}

impl Lines {
    fn push(&mut self, data: &[u8]) -> Result<(), DriverError> {
        self.held.drain(..self.start);
        self.searched -= self.start;
        self.start = 0;
        if self.held.len() + data.len() > LINE_LIMIT {
            return Err(unreadable(format!("a line is longer than {LINE_LIMIT} bytes")));
        }
        self.held.extend_from_slice(data);
        Ok(())
    }

    fn next(&mut self) -> Option<Vec<u8>> {
        loop {
            let Some(length) = self.held[self.searched..].iter().position(|byte| *byte == b'\n') else {
                self.searched = self.held.len();
                return None;
            };
            let end = self.searched + length;
            let line = self.held[self.start..end].to_vec();
            self.start = end + 1;
            self.searched = self.start;
            if !line.trim_ascii().is_empty() {
                return Some(line);
            }
        }
    }

    /// A last line without a newline of its own.
    fn rest(&mut self) -> Option<Vec<u8>> {
        let line = self.held.split_off(self.start);
        *self = Self::default();
        (!line.trim_ascii().is_empty()).then_some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_whole_however_its_bytes_arrive() {
        let mut lines = Lines::default();
        let mut read = Vec::new();
        for data in ["{\"a\"", ":1}\n{\"b\":2}\n\n{", "\"c\":3}"] {
            lines.push(data.as_bytes()).unwrap();
            while let Some(line) = lines.next() {
                read.push(String::from_utf8(line).unwrap());
            }
        }
        read.extend(lines.rest().map(|line| String::from_utf8(line).unwrap()));

        assert_eq!(read, ["{\"a\":1}", "{\"b\":2}", "{\"c\":3}"]);
        assert_eq!(lines.rest(), None);
    }

    #[test]
    fn entries_read_as_the_server_writes_them() {
        assert_eq!(
            parse(br#"{"type":"step_begin","step":1,"cols":[{"name":"a","decltype":"INT"}]}"#).unwrap(),
            Some(CursorEntry::StepBegin {
                step: 1,
                columns: vec![WireColumn {
                    name: Some("a".to_owned()),
                    decltype: Some("INT".to_owned()),
                }],
            })
        );
        assert_eq!(
            parse(br#"{"type":"row","row":[{"type":"integer","value":"7"},{"type":"null"}]}"#).unwrap(),
            Some(CursorEntry::Row(vec![Value::Int(7), Value::Null]))
        );
        assert_eq!(
            parse(br#"{"type":"step_end","affected_row_count":3,"last_insert_rowid":"9"}"#).unwrap(),
            Some(CursorEntry::StepEnd { affected: 3 })
        );
        assert_eq!(
            parse(br#"{"type":"replication_index","replication_index":30}"#).unwrap(),
            None
        );
    }
}
