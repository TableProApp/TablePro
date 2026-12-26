use tablepro_core::debug::DebugError;

// What a debug block hands back: fields written as `<length>:<text>`, or `~` for NULL, in the pieces of a cursor.
// A text bind returns at most 4,000 characters, and a SQL VARCHAR2 holds as many bytes.
const PIECE: usize = 990;
// So that `length:text` stays inside one VARCHAR2(32767) at four bytes a character.
pub(super) const FIELD_LIMIT: usize = 8_000;
// A field never passes the limit, so a longer number is no length this side wrote.
const LENGTH_DIGITS: usize = 9;

pub(super) fn declarations() -> String {
    format!(
        "  l_out CLOB;
  l_chunk VARCHAR2(32767);
  PROCEDURE put(p VARCHAR2) IS
    l_piece VARCHAR2(32767);
  BEGIN
    IF p IS NULL THEN
      l_piece := '~';
    ELSE
      l_piece := LENGTH(SUBSTR(p, 1, {FIELD_LIMIT})) || ':' || SUBSTR(p, 1, {FIELD_LIMIT});
    END IF;
    IF NVL(LENGTHB(l_chunk), 0) + LENGTHB(l_piece) > 32000 THEN
      l_out := l_out || l_chunk;
      l_chunk := NULL;
    END IF;
    l_chunk := l_chunk || l_piece;
  END;"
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

// A length counts characters, as LENGTH does in AL32UTF8.
fn parse(text: &str) -> Option<Vec<Option<String>>> {
    let mut fields = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('~') {
            fields.push(None);
            rest = after;
            continue;
        }
        let (length, after) = rest.split_once(':')?;
        if length.is_empty() || length.len() > LENGTH_DIGITS || !length.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let length: usize = length.parse().ok()?;
        let end = match after.char_indices().nth(length) {
            Some((end, _)) => end,
            None if after.chars().count() == length => after.len(),
            None => return None,
        };
        let (field, after) = after.split_at(end);
        fields.push(Some(field.to_owned()));
        rest = after;
    }
    Some(fields)
}

#[cfg(test)]
pub(super) fn encode(fields: &[Option<&str>]) -> Vec<Option<String>> {
    let text = fields.iter().fold(String::new(), |text, field| match field {
        Some(field) => format!("{text}{}:{field}", field.chars().count()),
        None => text + "~",
    });
    vec![Some(text)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(text: &str) -> Option<Vec<Option<String>>> {
        parse(text)
    }

    #[test]
    fn fields_hold_any_text_and_null() {
        let written = [Some("a:1~"), None, Some(""), Some("é漢🎉"), Some("two\nlines")];
        let mut read = Payload::from_pieces(&encode(&written)).unwrap();

        for field in written {
            assert_eq!(read.next().unwrap().as_deref(), field);
        }
        assert!(read.is_at_end());
        assert_eq!(read.next(), Err(DebugError::UnreadableAnswer));
    }

    #[test]
    fn pieces_join_before_they_are_read() {
        let pieces = [Some("5:he".to_owned()), None, Some("llo~".to_owned())];
        let mut read = Payload::from_pieces(&pieces).unwrap();

        assert_eq!(read.next().unwrap().as_deref(), Some("hello"));
        assert_eq!(read.next().unwrap(), None);
    }

    #[test]
    fn what_put_did_not_write_is_refused() {
        for text in ["5:abc", "abc", ":x", "12", "9999999999:x", "+1:a", "1:a2"] {
            assert_eq!(fields(text), None, "{text}");
        }
        assert_eq!(fields(""), Some(Vec::new()));
    }
}
