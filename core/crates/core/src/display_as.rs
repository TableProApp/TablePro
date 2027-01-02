//! Formatters for Display As modes: UUID representations, Unix timestamps, and JSON embedded in text.

use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

use crate::hex;

/// Maximum input bytes inspected when searching for JSON embedded in text.
pub const MAX_EMBEDDED_JSON_BYTES: usize = 1_000_000;

/// Maximum candidate `{` / `[` offsets parsed while scanning prose for embedded JSON.
const MAX_CANDIDATE_ATTEMPTS: usize = 64;

/// Maximum nesting depth allowed when checking embedded JSON candidates.
const MAX_JSON_DEPTH: usize = 64;

const BASE64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Supported UUID text forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UuidForm {
    HyphenatedLower,
    HyphenatedUpper,
    CompactLower,
    CompactUpper,
    Braced,
    Urn,
    SwappedTimeHex,
    Base64,
}

/// Supported Unix epoch timestamp units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimestampUnit {
    Seconds,
    Milliseconds,
    Microseconds,
    Nanoseconds,
}

/// A labelled Display As output line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayAsEntry {
    pub label: String,
    pub value: String,
}

/// Parses a UUID from canonical hyphenated, compact 32-hex, braced `{...}`, or `urn:uuid:...` text.
pub fn parse_uuid_text(text: &str) -> Option<[u8; 16]> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Uuid::parse_str(trimmed).ok().map(|uuid| *uuid.as_bytes())
}

/// Converts 16 raw bytes stored in MySQL `UUID_TO_BIN(u, 1)` swapped-time order back to RFC 4122 order.
pub fn uuid_from_swapped_time(bytes: &[u8]) -> Option<[u8; 16]> {
    if bytes.len() != 16 {
        return None;
    }
    let mut out = [0u8; 16];
    // Swapped order stores [time_hi(2), time_mid(2), time_low(4), rest(8)].
    out[0..4].copy_from_slice(&bytes[4..8]);
    out[4..6].copy_from_slice(&bytes[2..4]);
    out[6..8].copy_from_slice(&bytes[0..2]);
    out[8..16].copy_from_slice(&bytes[8..16]);
    Some(out)
}

/// Converts 16 raw bytes in RFC 4122 order to MySQL `UUID_TO_BIN(u, 1)` swapped-time order.
pub fn uuid_to_swapped_time(bytes: &[u8]) -> Option<[u8; 16]> {
    if bytes.len() != 16 {
        return None;
    }
    let mut out = [0u8; 16];
    out[0..2].copy_from_slice(&bytes[6..8]);
    out[2..4].copy_from_slice(&bytes[4..6]);
    out[4..8].copy_from_slice(&bytes[0..4]);
    out[8..16].copy_from_slice(&bytes[8..16]);
    Some(out)
}

/// Formats 16 RFC 4122 UUID bytes into the requested form. Returns `None` if `bytes.len() != 16`.
pub fn format_uuid(bytes: &[u8], form: UuidForm) -> Option<String> {
    let array: [u8; 16] = bytes.try_into().ok()?;
    let uuid = Uuid::from_bytes(array);
    let formatted = match form {
        UuidForm::HyphenatedLower => uuid.hyphenated().to_string(),
        UuidForm::HyphenatedUpper => uuid.hyphenated().to_string().to_ascii_uppercase(),
        UuidForm::CompactLower => uuid.simple().to_string(),
        UuidForm::CompactUpper => uuid.simple().to_string().to_ascii_uppercase(),
        UuidForm::Braced => uuid.braced().to_string(),
        UuidForm::Urn => uuid.urn().to_string(),
        UuidForm::SwappedTimeHex => {
            let swapped = uuid_to_swapped_time(&array)?;
            hex::encode_lower(&swapped)
        }
        UuidForm::Base64 => encode_base64(&array),
    };
    Some(formatted)
}

/// Returns all UUID representations for a 16-byte UUID.
pub fn all_uuid_forms(bytes: &[u8]) -> Vec<DisplayAsEntry> {
    if bytes.len() != 16 {
        return Vec::new();
    }
    let specs = [
        ("Hyphenated", UuidForm::HyphenatedLower),
        ("Uppercase", UuidForm::HyphenatedUpper),
        ("Compact", UuidForm::CompactLower),
        ("Compact uppercase", UuidForm::CompactUpper),
        ("Braced", UuidForm::Braced),
        ("URN", UuidForm::Urn),
        ("Swapped-time hex", UuidForm::SwappedTimeHex),
        ("Base64", UuidForm::Base64),
    ];
    specs
        .into_iter()
        .filter_map(|(label, form)| {
            format_uuid(bytes, form).map(|value| DisplayAsEntry {
                label: label.to_owned(),
                value,
            })
        })
        .collect()
}

/// Parses an integer Unix timestamp string.
pub fn parse_unix_timestamp(text: &str) -> Option<i64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<i64>().ok()
}

/// Guesses the Unix timestamp unit from magnitude within a practical date window (roughly 1973 to 2286).
pub fn detect_timestamp_unit(value: i64) -> Option<TimestampUnit> {
    let abs = value.unsigned_abs();
    if (100_000_000..10_000_000_000).contains(&abs) {
        Some(TimestampUnit::Seconds)
    } else if (100_000_000_000..10_000_000_000_000).contains(&abs) {
        Some(TimestampUnit::Milliseconds)
    } else if (100_000_000_000_000..10_000_000_000_000_000).contains(&abs) {
        Some(TimestampUnit::Microseconds)
    } else if (100_000_000_000_000_000..10_000_000_000_000_000_000).contains(&abs) {
        Some(TimestampUnit::Nanoseconds)
    } else {
        None
    }
}

/// Formats a Unix timestamp in the given unit as an ISO-8601 UTC string. Returns `None` if out of range.
pub fn format_unix_timestamp(value: i64, unit: TimestampUnit) -> Option<String> {
    let (secs, nanos) = match unit {
        TimestampUnit::Seconds => (value, 0u32),
        TimestampUnit::Milliseconds => split_subseconds(value, 1_000, 1_000_000)?,
        TimestampUnit::Microseconds => split_subseconds(value, 1_000_000, 1_000)?,
        TimestampUnit::Nanoseconds => split_subseconds(value, 1_000_000_000, 1)?,
    };
    let utc: DateTime<Utc> = DateTime::from_timestamp(secs, nanos)?;
    let text = match unit {
        TimestampUnit::Seconds => utc.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        TimestampUnit::Milliseconds => utc.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        TimestampUnit::Microseconds => utc.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string(),
        TimestampUnit::Nanoseconds => utc.format("%Y-%m-%dT%H:%M:%S%.9fZ").to_string(),
    };
    Some(text)
}

/// Extracts and pretty-prints JSON found inside text.
///
/// Handles a whole JSON object or array, a JSON-encoded string literal holding an object or array,
/// or a `{...}` / `[...]` value embedded inside surrounding text such as a log line.
pub fn extract_embedded_json(text: &str, max_bytes: usize) -> Option<String> {
    if text.is_empty() || text.len() > max_bytes || text.len() > MAX_EMBEDDED_JSON_BYTES {
        return None;
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        match parse_compound_candidate(trimmed) {
            CompoundCandidate::Valid(pretty) => return Some(pretty),
            CompoundCandidate::TooDeep => return None,
            CompoundCandidate::NotCompound => {}
        }
    }

    // A quoted JSON string whose decoded value is itself an object or array.
    if trimmed.starts_with('"')
        && trimmed.ends_with('"')
        && let Ok(Value::String(inner)) = serde_json::from_str::<Value>(trimmed)
    {
        match parse_compound_candidate(inner.trim()) {
            CompoundCandidate::Valid(pretty) => return Some(pretty),
            CompoundCandidate::TooDeep => return None,
            CompoundCandidate::NotCompound => {}
        }
    }

    // Scan for the first valid compound JSON slice embedded in surrounding prose.
    let mut attempts = 0usize;
    for (idx, ch) in text.char_indices() {
        if ch != '{' && ch != '[' {
            continue;
        }
        attempts += 1;
        if attempts > MAX_CANDIDATE_ATTEMPTS {
            return None;
        }
        let slice = &text[idx..];
        let mut stream = serde_json::Deserializer::from_str(slice).into_iter::<Value>();
        match stream.next() {
            Some(Ok(value)) if matches!(value, Value::Object(_) | Value::Array(_)) => {
                return within_depth(&value, MAX_JSON_DEPTH)
                    .then(|| serde_json::to_string_pretty(&value).ok())
                    .flatten();
            }
            Some(Err(err)) if err.to_string().contains("recursion") => return None,
            _ => {}
        }
    }
    None
}

enum CompoundCandidate {
    Valid(String),
    TooDeep,
    NotCompound,
}

fn parse_compound_candidate(text: &str) -> CompoundCandidate {
    if !text.starts_with('{') && !text.starts_with('[') {
        return CompoundCandidate::NotCompound;
    }
    match serde_json::from_str::<Value>(text) {
        Ok(value) if matches!(value, Value::Object(_) | Value::Array(_)) => {
            if !within_depth(&value, MAX_JSON_DEPTH) {
                return CompoundCandidate::TooDeep;
            }
            serde_json::to_string_pretty(&value)
                .map_or(CompoundCandidate::NotCompound, CompoundCandidate::Valid)
        }
        Err(err) if err.to_string().contains("recursion") => CompoundCandidate::TooDeep,
        _ => CompoundCandidate::NotCompound,
    }
}

fn within_depth(root: &Value, max_depth: usize) -> bool {
    let mut stack = vec![(root, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth >= max_depth {
            return false;
        }
        match value {
            Value::Array(items) => {
                for item in items {
                    stack.push((item, depth + 1));
                }
            }
            Value::Object(map) => {
                for child in map.values() {
                    stack.push((child, depth + 1));
                }
            }
            _ => {}
        }
    }
    true
}

fn split_subseconds(value: i64, divisor: i64, nanos_per_unit: u32) -> Option<(i64, u32)> {
    let secs = value.div_euclid(divisor);
    let rem = value.rem_euclid(divisor);
    let rem_u32 = u32::try_from(rem).ok()?;
    let nanos = rem_u32.checked_mul(nanos_per_unit)?;
    Some((secs, nanos))
}

fn encode_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(BASE64_ALPHABET[((triple >> 18) & 0x3f) as usize]));
        out.push(char::from(BASE64_ALPHABET[((triple >> 12) & 0x3f) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(BASE64_ALPHABET[((triple >> 6) & 0x3f) as usize]));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(BASE64_ALPHABET[(triple & 0x3f) as usize]));
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: [u8; 16] = [
        0x55, 0x0e, 0x84, 0x00, 0xe2, 0x9b, 0x41, 0xd4, 0xa7, 0x16, 0x44, 0x66, 0x55, 0x44, 0x00, 0x00,
    ];

    #[test]
    fn uuid_parses_all_text_forms_and_formats_all_outputs() {
        for input in [
            "550e8400-e29b-41d4-a716-446655440000",
            "550E8400E29B41D4A716446655440000",
            "{550e8400-e29b-41d4-a716-446655440000}",
            "urn:uuid:550e8400-e29b-41d4-a716-446655440000",
        ] {
            assert_eq!(parse_uuid_text(input), Some(SAMPLE), "{input}");
        }
        assert_eq!(parse_uuid_text("not-a-uuid"), None);
        assert_eq!(parse_uuid_text(""), None);

        assert_eq!(
            format_uuid(&SAMPLE, UuidForm::HyphenatedLower).as_deref(),
            Some("550e8400-e29b-41d4-a716-446655440000")
        );
        assert_eq!(
            format_uuid(&SAMPLE, UuidForm::HyphenatedUpper).as_deref(),
            Some("550E8400-E29B-41D4-A716-446655440000")
        );
        assert_eq!(
            format_uuid(&SAMPLE, UuidForm::CompactLower).as_deref(),
            Some("550e8400e29b41d4a716446655440000")
        );
        assert_eq!(
            format_uuid(&SAMPLE, UuidForm::CompactUpper).as_deref(),
            Some("550E8400E29B41D4A716446655440000")
        );
        assert_eq!(
            format_uuid(&SAMPLE, UuidForm::Braced).as_deref(),
            Some("{550e8400-e29b-41d4-a716-446655440000}")
        );
        assert_eq!(
            format_uuid(&SAMPLE, UuidForm::Urn).as_deref(),
            Some("urn:uuid:550e8400-e29b-41d4-a716-446655440000")
        );
        assert_eq!(
            format_uuid(&SAMPLE, UuidForm::SwappedTimeHex).as_deref(),
            Some("41d4e29b550e8400a716446655440000")
        );
        assert_eq!(
            format_uuid(&SAMPLE, UuidForm::Base64).as_deref(),
            Some("VQ6EAOKbQdSnFkRmVUQAAA==")
        );
        assert_eq!(format_uuid(&[1, 2, 3], UuidForm::HyphenatedLower), None);
        assert_eq!(all_uuid_forms(&SAMPLE).len(), 8);
        assert!(all_uuid_forms(&[1, 2]).is_empty());
    }

    #[test]
    fn swapped_time_bytes_round_trip() {
        let swapped = uuid_to_swapped_time(&SAMPLE).expect("16 bytes");
        assert_eq!(uuid_from_swapped_time(&swapped), Some(SAMPLE));
        assert_eq!(uuid_from_swapped_time(&[0u8; 15]), None);
        assert_eq!(uuid_to_swapped_time(&[0u8; 17]), None);
    }

    #[test]
    fn unix_timestamps_detect_and_format_with_bounds() {
        assert_eq!(detect_timestamp_unit(1_700_000_000), Some(TimestampUnit::Seconds));
        assert_eq!(
            detect_timestamp_unit(1_700_000_000_123),
            Some(TimestampUnit::Milliseconds)
        );
        assert_eq!(
            detect_timestamp_unit(1_700_000_000_123_456),
            Some(TimestampUnit::Microseconds)
        );
        assert_eq!(
            detect_timestamp_unit(1_700_000_000_123_456_789),
            Some(TimestampUnit::Nanoseconds)
        );
        assert_eq!(detect_timestamp_unit(42), None);

        assert_eq!(
            format_unix_timestamp(1_700_000_000, TimestampUnit::Seconds).as_deref(),
            Some("2023-11-14T22:13:20Z")
        );
        assert_eq!(
            format_unix_timestamp(1_700_000_000_123, TimestampUnit::Milliseconds).as_deref(),
            Some("2023-11-14T22:13:20.123Z")
        );
        assert_eq!(
            format_unix_timestamp(1_700_000_000_123_456, TimestampUnit::Microseconds).as_deref(),
            Some("2023-11-14T22:13:20.123456Z")
        );
        assert_eq!(
            format_unix_timestamp(1_700_000_000_123_456_789, TimestampUnit::Nanoseconds).as_deref(),
            Some("2023-11-14T22:13:20.123456789Z")
        );
        // Negative millisecond timestamp keeps positive subsecond digits.
        assert_eq!(
            format_unix_timestamp(-1, TimestampUnit::Milliseconds).as_deref(),
            Some("1969-12-31T23:59:59.999Z")
        );
        assert_eq!(format_unix_timestamp(i64::MAX, TimestampUnit::Seconds), None);
        assert_eq!(format_unix_timestamp(i64::MIN, TimestampUnit::Seconds), None);
        assert_eq!(parse_unix_timestamp(" 1700000000 "), Some(1_700_000_000));
        assert_eq!(parse_unix_timestamp("12.34"), None);
    }

    #[test]
    fn embedded_json_extracts_log_escaped_and_rejects_invalid_or_oversized() {
        let log = r#"2026-01-02 ERROR payload={"user":"ada","id":7} done"#;
        assert_eq!(
            extract_embedded_json(log, MAX_EMBEDDED_JSON_BYTES).as_deref(),
            Some("{\n  \"id\": 7,\n  \"user\": \"ada\"\n}")
        );

        let escaped = r#""{\"ok\":true,\"items\":[1,2]}""#;
        assert_eq!(
            extract_embedded_json(escaped, MAX_EMBEDDED_JSON_BYTES).as_deref(),
            Some("{\n  \"items\": [\n    1,\n    2\n  ],\n  \"ok\": true\n}")
        );

        // Skips an invalid bracketed prefix and finds the real JSON object later.
        let skipped = r#"[WARN] event={"ok":1}"#;
        assert_eq!(
            extract_embedded_json(skipped, MAX_EMBEDDED_JSON_BYTES).as_deref(),
            Some("{\n  \"ok\": 1\n}")
        );

        assert_eq!(extract_embedded_json("plain text", MAX_EMBEDDED_JSON_BYTES), None);
        assert_eq!(extract_embedded_json("42", MAX_EMBEDDED_JSON_BYTES), None);
        assert_eq!(extract_embedded_json(r#"{"a":1}"#, 3), None);

        let deep = format!("{}{}", "[".repeat(MAX_JSON_DEPTH + 5), "]".repeat(MAX_JSON_DEPTH + 5));
        assert_eq!(extract_embedded_json(&deep, MAX_EMBEDDED_JSON_BYTES), None);
        assert_eq!(
            extract_embedded_json(&format!("[WARN] {deep}"), MAX_EMBEDDED_JSON_BYTES),
            None
        );
        assert_eq!(
            extract_embedded_json(&format!("\"{deep}\""), MAX_EMBEDDED_JSON_BYTES),
            None
        );
        assert_eq!(
            extract_embedded_json(&format!("{deep} tail"), MAX_EMBEDDED_JSON_BYTES),
            None
        );
        let very_deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert_eq!(
            extract_embedded_json(&format!("[WARN] {very_deep}"), MAX_EMBEDDED_JSON_BYTES),
            None
        );
    }
}
