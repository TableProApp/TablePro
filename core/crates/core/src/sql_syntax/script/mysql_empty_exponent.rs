// How MySQL and MariaDB read a `-` after the `e` of a number, from `MY_LEX_REAL` and `MY_LEX_NUMBER_IDENT` in
// `sql/sql_lex.cc`, not measured. After a point an `e` takes its sign first and asks for a digit second; with none, the
// number and its sign are dropped and the next character is a token of its own, so the first dash of `1.e-- 1` is the
// sign and the second a minus. With no point the sign is given back, so `1e-- 1` is a name and a comment.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Sign,
    // The character after an exponent with no digits and its sign, a token whatever it is.
    Following,
}

// Only reading forward tells a number's `e` from a name's: `1.e-` takes its sign, and `t.1.e-`, `@1.e-`, `0x1.e-` and
// `1.e1.e-` leave it. So the names and numbers that stand together before `index` are read from the first of them.
pub(crate) fn part(bytes: &[u8], index: usize) -> Option<Part> {
    let mut start = run_start(bytes, index)?;
    // `\N` is NULL, and that token ends at its `N`.
    if start > 0 && bytes[start - 1] == b'\\' && bytes[start] == b'N' {
        start += 1;
    }
    let mut scan = Scan {
        bytes,
        index,
        cursor: start,
        part: None,
        name_follows: false,
    };
    while scan.cursor < index && scan.part.is_none() {
        scan.read_token();
    }
    scan.part
}

// `None` when the `-` at `index` follows neither an `e` nor an `e` and its sign, since no exponent can take it then.
pub(crate) fn run_start(bytes: &[u8], index: usize) -> Option<usize> {
    let before = |back: usize| index.checked_sub(back).and_then(|at| bytes.get(at)).copied();
    let after_mark = before(1).is_some_and(is_exponent_mark);
    let after_sign = before(1).is_some_and(is_sign) && before(2).is_some_and(is_exponent_mark);
    if !after_mark && !after_sign {
        return None;
    }
    let mut start = index;
    while start > 0 && continues_run(bytes, start - 1) {
        start -= 1;
    }
    Some(start)
}

// A sign belongs to a run only after an `e`, so a run never reaches back over a `--`.
fn continues_run(bytes: &[u8], at: usize) -> bool {
    let byte = bytes[at];
    if is_sign(byte) {
        return at > 0 && is_exponent_mark(bytes[at - 1]);
    }
    is_name_byte(byte) || byte == b'.' || byte == b'@'
}

struct Scan<'a> {
    bytes: &'a [u8],
    index: usize,
    cursor: usize,
    part: Option<Part>,
    // After a period the next token is a name even when it starts with a digit, as the `1e` of `t.1e`.
    name_follows: bool,
}

impl Scan<'_> {
    fn read_token(&mut self) {
        let byte = self.bytes[self.cursor];
        if self.name_follows || (is_name_byte(byte) && !byte.is_ascii_digit()) {
            self.read_name();
        } else if byte.is_ascii_digit() {
            self.read_number();
        } else if byte == b'.' {
            if self.has(self.cursor + 1, |b| b.is_ascii_digit()) {
                self.read_real(self.cursor + 1);
            } else {
                self.read_period();
            }
        } else if byte == b'@' {
            self.read_variable();
        } else {
            self.cursor += 1;
        }
    }

    fn has(&self, at: usize, matches: impl Fn(u8) -> bool) -> bool {
        self.bytes.get(at).is_some_and(|&b| matches(b))
    }

    fn end(&self, from: usize, matches: impl Fn(u8) -> bool) -> usize {
        let run = self.bytes.get(from..).unwrap_or_default();
        from + run.iter().take_while(|&&b| matches(b)).count()
    }

    fn read_name(&mut self) {
        self.cursor = self.end(self.cursor, is_name_byte);
        self.name_follows = false;
        if self.has(self.cursor, |b| b == b'.') && self.has(self.cursor + 1, is_name_byte) {
            self.read_period();
        }
    }

    fn read_period(&mut self) {
        self.cursor += 1;
        self.name_follows = self.has(self.cursor, is_name_byte);
    }

    // `0x1F`, `0b11`, digits, or digits with an exponent that has its digits. Anything else that runs on into a name
    // character is a name from its first digit.
    fn read_number(&mut self) {
        let marker = self.bytes.get(self.cursor + 1).copied();
        if self.bytes[self.cursor] == b'0' && matches!(marker, Some(b'x' | b'b')) {
            let digits = if marker == Some(b'x') {
                self.end(self.cursor + 2, |b| b.is_ascii_hexdigit())
            } else {
                self.end(self.cursor + 2, |b| matches!(b, b'0' | b'1'))
            };
            if digits > self.cursor + 2 && !self.has(digits, is_name_byte) {
                self.cursor = digits;
            } else {
                self.read_name();
            }
            return;
        }
        let digits = self.end(self.cursor, |b| b.is_ascii_digit());
        if !self.has(digits, is_name_byte) {
            if self.has(digits, |b| b == b'.') {
                self.read_real(digits + 1);
            } else {
                self.cursor = digits;
            }
            return;
        }
        if self.has(digits, is_exponent_mark) {
            let exponent = digits + 1 + usize::from(self.has(digits + 1, is_sign));
            if self.has(exponent, |b| b.is_ascii_digit()) {
                self.cursor = self.end(exponent, |b| b.is_ascii_digit());
                return;
            }
        }
        self.read_name();
    }

    fn read_real(&mut self, fraction: usize) {
        let digits = self.end(fraction, |b| b.is_ascii_digit());
        if !self.has(digits, is_exponent_mark) {
            self.cursor = digits;
            return;
        }
        let signed = self.has(digits + 1, is_sign);
        let following = digits + 1 + usize::from(signed);
        if self.has(following, |b| b.is_ascii_digit()) {
            self.cursor = self.end(following, |b| b.is_ascii_digit());
            return;
        }
        if signed && digits + 1 == self.index {
            self.part = Some(Part::Sign);
        } else if following == self.index {
            self.part = Some(Part::Following);
        }
        self.cursor = following + 1;
    }

    // `@@` opens a system variable, read as names. Any other `@` runs on as a user variable or a host name does, over
    // ASCII letters, digits, `.`, `_` and `$`.
    fn read_variable(&mut self) {
        self.cursor += 1;
        if !self.has(self.cursor, |b| b == b'@') {
            self.cursor = self.end(self.cursor, |b| b.is_ascii() && (is_name_byte(b) || b == b'.'));
            return;
        }
        self.cursor = self.end(self.cursor + 1, is_name_byte);
        if self.has(self.cursor, |b| b == b'.') {
            self.read_period();
        }
    }
}

fn is_exponent_mark(byte: u8) -> bool {
    matches!(byte, b'e' | b'E')
}

fn is_sign(byte: u8) -> bool {
    matches!(byte, b'+' | b'-')
}

// The lexer's `ident_map`: ASCII letters, digits, `_`, `$`, and every byte of a multibyte character.
fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_dashes(number: &str) -> Option<Part> {
        part(format!("{number}-- a").as_bytes(), number.len())
    }

    #[test]
    fn a_number_with_a_point_takes_the_sign_of_an_exponent_with_no_digits() {
        for number in [
            "1.e", "1.5E", ".5e", "0.e", "0b1.5e", "1e1.5e", "x-1.e", "\\N1.e", "\\N.5e", "@e-1.e",
        ] {
            assert_eq!(at_dashes(number), Some(Part::Sign), "{number}");
        }
        for name in [
            "1e",
            "0x1e",
            "0x1.e",
            "x1.e",
            "t.1.e",
            "t.5e",
            "1.1.e",
            "1.e1.e",
            "1..e",
            "@1.e",
            "@@x.5e",
            "$1.e",
            "1.0",
            "caf\u{e9}1.e",
        ] {
            assert_eq!(at_dashes(name), None, "{name}");
        }
    }

    #[test]
    fn the_character_after_an_empty_exponent_and_its_sign_is_told_apart() {
        assert_eq!(at_dashes("1.e+"), Some(Part::Following));
        assert_eq!(at_dashes("1.e-"), Some(Part::Following));
        assert_eq!(part(b"1.e--- a", 3), Some(Part::Sign));
        assert_eq!(part(b"1.e+--- a", 5), None);
        assert_eq!(at_dashes("1e+"), None);
        assert_eq!(part(b"-- a", 0), None);
    }
}
