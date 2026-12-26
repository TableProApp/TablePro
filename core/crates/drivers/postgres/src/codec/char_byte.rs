//! `"char"`, PostgreSQL's one-byte type, as the server's own text.

/// The text PostgreSQL 15 prints: nothing for byte 0, the character for
/// an ASCII byte, and `\ooo` for one above it, which is no character of
/// its own.
pub(crate) fn char_text(byte: u8) -> String {
    match byte {
        0 => String::new(),
        1..=0x7F => char::from(byte).to_string(),
        _ => format!("\\{byte:03o}"),
    }
}

/// The number `"char"` casts from for text that names a byte above
/// 0x7F. PostgreSQL 14 and older read the text itself as a backslash,
/// and every release casts the number.
pub(crate) fn high_char(text: &str) -> Option<i8> {
    let digits = text.strip_prefix('\\').filter(|digits| digits.len() == 3)?;
    let octal = digits.bytes().all(|digit| matches!(digit, b'0'..=b'7'));
    let byte = u8::from_str_radix(digits, 8).ok().filter(|_| octal)?;
    (byte > 0x7F).then(|| byte.cast_signed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_prints_as_the_server_prints_it() {
        assert_eq!(char_text(0), "");
        assert_eq!(char_text(b'r'), "r");
        assert_eq!(char_text(0x7F), "\u{7f}");
        assert_eq!(char_text(0xE9), "\\351");
    }

    #[test]
    fn only_a_byte_above_ascii_goes_as_a_number() {
        assert_eq!(high_char("\\351"), Some(-23));
        assert_eq!(high_char("\\200"), Some(-128));
        assert_eq!(high_char("\\377"), Some(-1));
        for text in ["", "r", "\\", "\\177", "\\400", "\\3 1", "\\+51", "\\3511", "351"] {
            assert_eq!(high_char(text), None, "{text:?}");
        }
        for byte in 0x80..=u8::MAX {
            assert_eq!(high_char(&char_text(byte)), Some(byte.cast_signed()));
        }
    }
}
