use tablepro_core::debug::DebugError;

// What a debug block hands back: fields as ASCIISTR writes them, each with an end mark, in the pieces of a cursor.
// ASCIISTR escapes the backslash and what is not ASCII as UTF-16 units, so a mark is never part of a value, a piece
// holds as many bytes as characters, and a value that is cut anywhere joins again.
const END: char = '.';
const NULL: char = '~';

// What a SQL VARCHAR2 holds.
const PIECE: usize = 4_000;
// So that a slice stays inside one VARCHAR2(32767) with every character escaped as two units.
const SLICE: usize = 3_000;
const RAW_SLICE: usize = 2_000;
// In UTF-16 units, which is what a CLOB is measured in. A longer one ends in an ellipsis.
const LOB_LIMIT: usize = 1_000_000;

pub(super) fn declarations() -> String {
    format!(
        "  l_out CLOB;
  l_chunk VARCHAR2(32767);
  PROCEDURE append(p VARCHAR2) IS
  BEGIN
    IF NVL(LENGTHB(l_chunk), 0) + LENGTHB(p) > 32000 THEN
      l_out := l_out || l_chunk;
      l_chunk := NULL;
    END IF;
    l_chunk := l_chunk || p;
  END;
  PROCEDURE finish(p_is_null BOOLEAN) IS
  BEGIN
    append(CASE WHEN p_is_null THEN '\\{NULL}' ELSE '\\{END}' END);
  END;
  PROCEDURE put(p VARCHAR2) IS
  BEGIN
    FOR i IN 0 .. CEIL(NVL(LENGTH(p), 0) / {SLICE}) - 1 LOOP
      append(ASCIISTR(SUBSTR(p, i * {SLICE} + 1, {SLICE})));
    END LOOP;
    finish(p IS NULL);
  END;"
    )
}

// For a routine's own values, which may be longer than a VARCHAR2 or hold what the database's character set does not.
// A slice of a CLOB that would cut a character in two comes back one unit short, and the next has to start there. The
// block runs in the person's schema, where a package named SYS would capture a call of its own to a supplied one.
pub(super) fn long_declarations() -> String {
    let lob = |name: &str, lob: &str, text: &str| {
        format!(
            "
  PROCEDURE {name}(p {lob}) IS
    l_at INTEGER := 1;
    l_part {text};
  BEGIN
    LOOP
      l_part := SUBSTR(p, l_at, {SLICE});
      EXIT WHEN l_part IS NULL;
      IF l_at > {LOB_LIMIT} THEN
        append('\\2026');
        EXIT;
      END IF;
      append(ASCIISTR(l_part));
      l_at := l_at + LENGTH2(l_part);
    END LOOP;
    finish(p IS NULL);
  END;"
        )
    };
    format!(
        "{}
  PROCEDURE put_national(p NVARCHAR2) IS
  BEGIN
    FOR i IN 0 .. CEIL(NVL(LENGTH(p), 0) / {SLICE}) - 1 LOOP
      append(ASCIISTR(SUBSTR(p, i * {SLICE} + 1, {SLICE})));
    END LOOP;
    finish(p IS NULL);
  END;
  PROCEDURE put_raw(p RAW) IS
    l_bytes BLOB := p;
    l_at INTEGER := 1;
    l_part RAW({RAW_SLICE});
  BEGIN
    LOOP
      EXECUTE IMMEDIATE 'CALL sys.DBMS_LOB.SUBSTR(:1, {RAW_SLICE}, :2) INTO :3' USING l_bytes, l_at, OUT l_part;
      EXIT WHEN l_part IS NULL;
      append(RAWTOHEX(l_part));
      l_at := l_at + {RAW_SLICE};
    END LOOP;
    finish(p IS NULL);
  END;{}{}",
        declarations(),
        lob("put_lob", "CLOB", "VARCHAR2(32767)"),
        lob("put_national_lob", "NCLOB", "NVARCHAR2(16383)"),
    )
}

pub(super) fn open_cursor() -> String {
    format!(
        "  IF l_chunk IS NOT NULL THEN
    l_out := l_out || l_chunk;
  END IF;
  OPEN :rows FOR
    SELECT TO_CHAR(SUBSTR(l_out, (LEVEL - 1) * {PIECE} + 1, {PIECE}))
    FROM SYS.DUAL
    CONNECT BY LEVEL <= GREATEST(CEIL(NVL(LENGTH(l_out), 0) / {PIECE}), 1);"
    )
}

#[derive(Debug, Clone)]
pub(super) struct Payload {
    fields: std::vec::IntoIter<Option<String>>,
}

impl Payload {
    pub(super) fn from_pieces(pieces: &[Option<String>]) -> Result<Self, DebugError> {
        let text: String = pieces.iter().flatten().map(String::as_str).collect();
        let fields = parse(&text).ok_or(DebugError::UnreadableAnswer)?;
        Ok(Self {
            fields: fields.into_iter(),
        })
    }

    pub(super) fn is_at_end(&self) -> bool {
        self.fields.len() == 0
    }

    pub(super) fn next(&mut self) -> Result<Option<String>, DebugError> {
        self.fields.next().ok_or(DebugError::UnreadableAnswer)
    }

    pub(super) fn int(&mut self) -> Result<Option<i64>, DebugError> {
        Ok(self.next()?.and_then(|field| field.trim().parse().ok()))
    }
}

// None for text that `put` did not write, or that ends in the middle of a field.
fn parse(text: &str) -> Option<Vec<Option<String>>> {
    let mut fields = Vec::new();
    let mut units: Vec<u16> = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let Some(escaped) = rest.strip_prefix('\\') else {
            units.extend(first.encode_utf16(&mut [0; 2]).iter());
            rest = rest.get(first.len_utf8()..)?;
            continue;
        };
        if let Some(after) = escaped.strip_prefix(END) {
            fields.push(Some(String::from_utf16_lossy(&units)));
            units.clear();
            rest = after;
        } else if let Some(after) = escaped.strip_prefix(NULL).filter(|_| units.is_empty()) {
            fields.push(None);
            rest = after;
        } else {
            let digits = escaped.get(..4)?;
            if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            units.push(u16::from_str_radix(digits, 16).ok()?);
            rest = escaped.get(4..)?;
        }
    }
    units.is_empty().then_some(fields)
}

#[cfg(test)]
pub(super) fn encode(fields: &[Option<&str>]) -> Vec<Option<String>> {
    let mut text = String::new();
    for field in fields {
        for unit in field.unwrap_or_default().encode_utf16() {
            match char::from_u32(unit.into()) {
                Some(character) if character.is_ascii() && character != '\\' => text.push(character),
                _ => text.push_str(&format!("\\{unit:04X}")),
            }
        }
        text.push('\\');
        text.push(if field.is_some() { END } else { NULL });
    }
    vec![Some(text)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_hold_any_text_and_null() {
        let written = [
            Some("a\\.b\\~"),
            None,
            Some(""),
            Some("é漢🎉"),
            Some("two\nlines"),
            Some("\\"),
        ];
        let mut read = Payload::from_pieces(&encode(&written)).unwrap();

        for field in written {
            assert_eq!(read.next().unwrap().as_deref(), field);
        }
        assert!(read.is_at_end());
        assert_eq!(read.next(), Err(DebugError::UnreadableAnswer));
    }

    #[test]
    fn a_character_cut_between_two_pieces_joins_again() {
        let pieces = [Some("he\\D8".to_owned()), None, Some("3D\\DE00\\.\\~".to_owned())];
        let mut read = Payload::from_pieces(&pieces).unwrap();

        assert_eq!(read.next().unwrap().as_deref(), Some("he😀"));
        assert_eq!(read.next().unwrap(), None);
    }

    #[test]
    fn what_put_did_not_write_is_refused() {
        for text in ["abc", "\\", "\\12", "\\00é\\.", "\\+123\\.", "a\\~", "a\\.b"] {
            assert_eq!(parse(text), None, "{text}");
        }
        assert_eq!(parse(""), Some(Vec::new()));
    }
}
