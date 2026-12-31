//! Listing keys and reading one key's value over the gateway's `Range`.
//!
//! etcd has no server-side glob, so a listing ranges the keyspace by the
//! literal prefix of the pattern and matches the rest here, paging with
//! `Range` the way Redis pages `SCAN`.

use std::sync::Arc;

use tablepro_core::column::{ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, ResultColumn, TextLength};
use tablepro_core::keyspace::{KeyListing, KeyPage, KeyScan, KeyTtl, KeyWindow};
use tablepro_core::meta::{KeyKind, ObjectInfo, ObjectKind};
use tablepro_core::value::Value;
use tablepro_core::{DriverError, QueryResult};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;

use crate::client::EtcdClient;
use crate::key_name::key_text;
use crate::wire::{self, RangeRequest, RangeResponse};

/// How many keys one range page asks for.
const SCAN_STEP: i64 = 10_000;

/// A value window reads at most this much; an etcd value is at most about
/// 1.5 MB, so one window holds it whole and marks a longer one cut.
const VALUE_WINDOW_BYTES: usize = 1024 * 1024;

/// The keys `scan` matches, each listed as a String key.
pub(crate) async fn scan_keys(
    client: &EtcdClient,
    scan: &KeyScan,
    stage: RequestStage,
) -> Result<KeyListing, DriverError> {
    let (names, complete) = walk(client, scan, stage).await?;
    let keys = names
        .into_iter()
        .map(|name| ObjectInfo {
            schema: None,
            name: key_text(&name),
            kind: ObjectKind::Key(KeyKind::String),
            parent_table: None,
        })
        .collect();
    Ok(KeyListing { keys, complete })
}

/// The matching keys, at most the scan's limit, and whether every match
/// was listed.
async fn walk(client: &EtcdClient, scan: &KeyScan, stage: RequestStage) -> Result<(Vec<Vec<u8>>, bool), DriverError> {
    let limit = scan.limit.get();
    let pattern = scan.pattern.as_deref();
    let literal = pattern.map(literal_prefix).unwrap_or_default();
    let (mut key, range_end) = if literal.is_empty() {
        wire::all_keys()
    } else {
        (literal.clone(), wire::range_end_for_prefix(&literal))
    };
    let started = Instant::now();
    let mut names = Vec::new();
    let mut dropped = false;
    loop {
        let request = RangeRequest {
            range_end: Some(range_end.clone()),
            limit: Some(SCAN_STEP),
            keys_only: Some(true),
            ..RangeRequest::single(key.clone())
        };
        let response: RangeResponse = client.post(stage, "kv/range", &request).await?;
        let Some(last) = response.kvs.last().map(|kv| kv.key.clone()) else {
            return Ok((names, !dropped));
        };
        for kv in response.kvs {
            if pattern.is_none_or(|pattern| glob_match(pattern.as_bytes(), &kv.key)) {
                match names.len() < limit {
                    true => names.push(kv.key),
                    false => dropped = true,
                }
            }
        }
        if !response.more {
            return Ok((names, !dropped));
        }
        if names.len() >= limit || started.elapsed() >= WALK_BUDGET {
            return Ok((names, false));
        }
        key = wire::next_key(&last);
    }
}

/// How long a listing walks a large keyspace for a pattern that matches
/// little before it gives up and says it stopped short.
const WALK_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

/// One key's value in a single window. `None` when the key is gone.
pub(crate) async fn read_key(
    client: &EtcdClient,
    name: &str,
    _window: &KeyWindow,
    stage: RequestStage,
) -> Result<Option<KeyPage>, DriverError> {
    let Some(key) = crate::key_name::key_bytes(name) else {
        return Ok(None);
    };
    let request = RangeRequest::single(key);
    let response: RangeResponse = client.post(stage, "kv/range", &request).await?;
    let Some(kv) = response.kvs.into_iter().next() else {
        return Ok(None);
    };
    let value = kv.value.unwrap_or_default();
    let length = value.len() as u64;
    let cut = value.len() > VALUE_WINDOW_BYTES;
    let lease = kv.lease.as_deref().unwrap_or("0");
    let rows = QueryResult::new(
        Arc::<[ResultColumn]>::from(columns()),
        vec![vec![
            value_cell(value, cut),
            revision_cell(kv.mod_revision.as_deref()),
            revision_cell(kv.create_revision.as_deref()),
            revision_cell(kv.version.as_deref()),
            revision_cell(Some(lease)),
        ]],
    )
    .truncated(cut);
    Ok(Some(KeyPage {
        kind: KeyKind::String,
        type_name: "kv".to_owned(),
        // etcd expires a key only through its lease, whose own time to
        // live a later call would read; a leased key's remaining time is
        // not known from the value alone.
        ttl: if lease == "0" {
            KeyTtl::Persistent
        } else {
            KeyTtl::Unknown
        },
        length: Some(length),
        rows,
        next: None,
    }))
}

fn columns() -> Vec<ResultColumn> {
    vec![
        text_column("value"),
        integer_column("mod_revision"),
        integer_column("create_revision"),
        integer_column("version"),
        integer_column("lease"),
    ]
}

/// A value cut at the window, with a character the cut split dropped, so a
/// long text value still reads as text.
fn value_cell(mut bytes: Vec<u8>, cut: bool) -> Value {
    if cut {
        bytes.truncate(VALUE_WINDOW_BYTES);
        if let Err(error) = std::str::from_utf8(&bytes)
            && error.error_len().is_none()
        {
            bytes.truncate(error.valid_up_to());
        }
    }
    match String::from_utf8(bytes) {
        Ok(text) => Value::Text(text),
        Err(error) => Value::Bytes(error.into_bytes()),
    }
}

/// etcd sends its revisions as decimal strings. A value that does not
/// parse is shown as text rather than dropped.
fn revision_cell(text: Option<&str>) -> Value {
    match text {
        None => Value::Null,
        Some(text) => match text.parse::<i64>() {
            Ok(number) => Value::Int(number),
            Err(_) => Value::Text(text.to_owned()),
        },
    }
}

/// The literal bytes a pattern starts with, up to its first wildcard. A
/// backslash escapes the next character into the literal.
fn literal_prefix(pattern: &str) -> Vec<u8> {
    let mut literal = Vec::new();
    let mut bytes = pattern.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'*' | b'?' | b'[' => break,
            b'\\' => match bytes.next() {
                Some(escaped) => literal.push(escaped),
                None => break,
            },
            byte => literal.push(byte),
        }
    }
    literal
}

/// A glob over bytes: `*` any run, `?` one byte, `[...]` a set, `\` the
/// next byte literally.
fn glob_match(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while t < text.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some(p);
                mark = t;
                p += 1;
            }
            Some(b'?') => {
                p += 1;
                t += 1;
            }
            Some(b'[') => match class_matches(pattern, p, text[t]) {
                Some((next, true)) => {
                    p = next;
                    t += 1;
                }
                _ => match star {
                    Some(star) => {
                        p = star + 1;
                        mark += 1;
                        t = mark;
                    }
                    None => return false,
                },
            },
            Some(&byte) => {
                let literal = if byte == b'\\' {
                    *pattern.get(p + 1).unwrap_or(&b'\\')
                } else {
                    byte
                };
                let step = if byte == b'\\' { 2 } else { 1 };
                if text[t] == literal {
                    p += step;
                    t += 1;
                } else if let Some(star) = star {
                    p = star + 1;
                    mark += 1;
                    t = mark;
                } else {
                    return false;
                }
            }
            None => match star {
                Some(star) => {
                    p = star + 1;
                    mark += 1;
                    t = mark;
                }
                None => return false,
            },
        }
    }
    while pattern.get(p) == Some(&b'*') {
        p += 1;
    }
    p == pattern.len()
}

/// Whether `byte` is in the `[...]` class that opens at `start`, and where
/// the class ends. `None` when the class never closes.
fn class_matches(pattern: &[u8], start: usize, byte: u8) -> Option<(usize, bool)> {
    let mut i = start + 1;
    let negate = pattern.get(i) == Some(&b'!');
    if negate {
        i += 1;
    }
    let mut found = false;
    let mut first = true;
    while let Some(&c) = pattern.get(i) {
        if c == b']' && !first {
            return Some((i + 1, found ^ negate));
        }
        first = false;
        if pattern.get(i + 1) == Some(&b'-') && pattern.get(i + 2).is_some_and(|&end| end != b']') {
            let end = pattern[i + 2];
            if (c..=end).contains(&byte) {
                found = true;
            }
            i += 3;
        } else {
            if c == byte {
                found = true;
            }
            i += 1;
        }
    }
    None
}

pub(crate) fn text_column(name: &str) -> ResultColumn {
    ResultColumn::new(
        name,
        ColumnType {
            name: "string".to_owned(),
            kind: ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            catalog: None,
            dynamic_storage: true,
            read_form: ReadForm::Native,
        },
    )
}

fn integer_column(name: &str) -> ResultColumn {
    ResultColumn::new(
        name,
        ColumnType {
            name: "integer".to_owned(),
            kind: ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W64,
                signed: true,
            }),
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_literal_prefix_stops_at_the_first_wildcard() {
        assert_eq!(literal_prefix("user/*"), b"user/".to_vec());
        assert_eq!(literal_prefix("*user*"), b"".to_vec());
        assert_eq!(literal_prefix(r"a\*b*"), b"a*b".to_vec());
        assert_eq!(literal_prefix("plain"), b"plain".to_vec());
    }

    #[test]
    fn a_glob_matches_the_way_the_sidebar_expects() {
        assert!(glob_match(b"user/*", b"user/1"));
        assert!(glob_match(b"user/*", b"user/"));
        assert!(!glob_match(b"user/*", b"order/1"));
        assert!(glob_match(b"*user*", b"/a/user/1"));
        assert!(glob_match(b"h?llo", b"hallo"));
        assert!(!glob_match(b"h?llo", b"hllo"));
        assert!(glob_match(b"a[0-9]z", b"a5z"));
        assert!(!glob_match(b"a[0-9]z", b"aXz"));
        assert!(glob_match(br"a\*b", b"a*b"));
        assert!(!glob_match(br"a\*b", b"axb"));
    }

    #[test]
    fn a_value_cut_at_the_window_keeps_whole_characters() {
        let mut bytes = vec![b'a'; VALUE_WINDOW_BYTES];
        bytes.extend_from_slice("é".as_bytes());
        // The window ends mid-character, so the half character is dropped.
        let cell = value_cell(bytes, true);
        assert_eq!(cell, Value::Text("a".repeat(VALUE_WINDOW_BYTES)));
    }

    #[test]
    fn a_revision_is_an_integer_and_an_odd_one_stays_text() {
        assert_eq!(revision_cell(Some("7")), Value::Int(7));
        assert_eq!(revision_cell(None), Value::Null);
        assert_eq!(revision_cell(Some("x")), Value::Text("x".to_owned()));
    }
}
