//! A key's name as text that reads back to the same bytes.
//!
//! An etcd key is arbitrary bytes, most often a UTF-8 path such as
//! `/registry/pods/default/web`. One that is UTF-8 with no control
//! character and does not open with `"` is shown as it is; any other, and
//! the empty name, is written as a quoted argument, `"\x00raw"`, which
//! reads back to the same bytes. So a name is quoted exactly when it opens
//! with `"`.

use std::fmt::Write as _;

pub fn key_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) if !text.is_empty() && !text.starts_with('"') && !text.chars().any(char::is_control) => {
            text.to_owned()
        }
        _ => quoted_argument(bytes),
    }
}

/// The bytes a name from `key_text` stands for. `None` for quoted text
/// that is not one closed argument.
pub fn key_bytes(text: &str) -> Option<Vec<u8>> {
    if !text.starts_with('"') {
        return Some(text.as_bytes().to_vec());
    }
    parse_quoted(text)
}

/// `bytes` as one double-quoted argument, with C escapes for what would
/// otherwise not read back.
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

/// Read one double-quoted argument back to its bytes. The whole string
/// must be that one argument, or there is nothing to read.
pub(crate) fn parse_quoted(text: &str) -> Option<Vec<u8>> {
    let mut chars = text.chars();
    if chars.next() != Some('"') {
        return None;
    }
    let mut bytes = Vec::new();
    loop {
        match chars.next()? {
            '"' => return chars.next().is_none().then_some(bytes),
            '\\' => match chars.next()? {
                'n' => bytes.push(b'\n'),
                'r' => bytes.push(b'\r'),
                't' => bytes.push(b'\t'),
                'x' => {
                    let hi = chars.next()?.to_digit(16)?;
                    let lo = chars.next()?.to_digit(16)?;
                    bytes.push((hi * 16 + lo) as u8);
                }
                other => {
                    let mut buffer = [0; 4];
                    bytes.extend_from_slice(other.encode_utf8(&mut buffer).as_bytes());
                }
            },
            other => {
                let mut buffer = [0; 4];
                bytes.extend_from_slice(other.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_are_shown_as_they_are() {
        for name in ["/registry/pods", "a key with spaces", "đơn:hàng", "it's", "x\"y"] {
            assert_eq!(key_text(name.as_bytes()), name);
            assert_eq!(key_bytes(name).as_deref(), Some(name.as_bytes()));
        }
    }

    #[test]
    fn other_names_are_quoted_and_read_back() {
        let cases: [&[u8]; 6] = [
            b"\xff\x00raw",
            b"\"starts with a quote",
            b"line\nbreak",
            b"tab\there\\",
            b"\x7f",
            b"",
        ];
        for bytes in cases {
            let text = key_text(bytes);
            assert!(text.starts_with('"'), "{text}");
            assert_eq!(key_bytes(&text).as_deref(), Some(bytes), "{text}");
        }
        assert_eq!(key_text(b"\xff\x00raw"), r#""\xff\x00raw""#);
        assert_eq!(key_text(b""), r#""""#);
    }

    #[test]
    fn quoted_text_that_is_not_one_argument_names_no_key() {
        assert_eq!(key_bytes("\"open"), None);
        assert_eq!(key_bytes("\"a\" b"), None);
    }
}
