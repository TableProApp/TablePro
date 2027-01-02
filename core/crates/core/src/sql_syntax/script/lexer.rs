use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::Range;

use crate::sql_syntax::script::mysql_empty_exponent::{self, Part};
use crate::sql_syntax::script::script_rules::{
    BackslashPolicy, BracketIdentifier, DollarQuote, HashComment, NumberEnd, QuoteKind, QuoteRule, ScriptSyntax,
};
use crate::sql_syntax::script::server_reading::{
    CommentRead, EmptyExponents, NameQuotes, ServerReading, dollar_tag_end, is_tsql_sign, read_at,
};
use crate::sql_syntax::script::unicode_spaces::{self, UnicodeSpaces};
use crate::sql_syntax::script::{LexicalSettings, OpenConstruct, ScriptTokenKind};

/// MariaDB's MSSQL mode ends a `[name]` at a `]` that is not doubled.
const MARIADB_BRACKETS: BracketIdentifier = BracketIdentifier::Doubling;

/// U+FEFF as UTF-8.
const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

#[derive(Clone, Copy)]
struct UnicodeQuote {
    open: &'static str,
    close: &'static str,
    kind: ScriptTokenKind,
    construct: OpenConstruct,
}

const UNICODE_STRING_QUOTE: UnicodeQuote = UnicodeQuote {
    open: "\u{2018}",
    close: "\u{2019}",
    kind: ScriptTokenKind::StringLiteral,
    construct: OpenConstruct::StringLiteral,
};

const UNICODE_NAME_QUOTE: UnicodeQuote = UnicodeQuote {
    open: "\u{201c}",
    close: "\u{201d}",
    kind: ScriptTokenKind::QuotedIdentifier,
    construct: OpenConstruct::QuotedIdentifier,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LexedToken {
    pub kind: ScriptTokenKind,
    pub range: Range<usize>,
    pub open: Option<OpenConstruct>,
}

pub(crate) struct Lexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    syntax: ScriptSyntax,
    settings: LexicalSettings,
    reading: ServerReading,
    pos: usize,
    missing_heredoc_closers: HashSet<&'a str>,
    /// Where the executable comment the lexer is inside opened.
    executable: Option<usize>,
    /// DuckDB's pass over the statement being read, when the text holds a
    /// space it may blank.
    unicode_spaces: Option<RefCell<UnicodeSpaces>>,
    /// The statement being read has had its first code token.
    in_statement: bool,
}

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str, syntax: ScriptSyntax, settings: LexicalSettings, reading: ServerReading) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            syntax,
            settings,
            reading,
            pos: 0,
            missing_heredoc_closers: HashSet::new(),
            executable: None,
            unicode_spaces: (syntax.blanks_unicode_spaces
                && reading.blanks_unicode_spaces()
                && unicode_spaces::any(text.as_bytes()))
            .then(|| RefCell::new(UnicodeSpaces::new(0))),
            in_statement: false,
        }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn open_executable_comment(&self) -> Option<usize> {
        self.executable
    }

    pub fn at_line_start(&self) -> bool {
        self.pos == 0 || self.bytes.get(self.pos - 1) == Some(&b'\n')
    }

    pub fn skip_to(&mut self, end: usize) {
        self.pos = end.min(self.bytes.len());
    }

    pub fn next_token(&mut self, delimiter: Option<&str>) -> Option<LexedToken> {
        let start = self.pos;
        let first = *self.bytes.get(start)?;
        // Each statement goes to DuckDB from its first code token on, and
        // DuckDB starts its pass there.
        if !self.in_statement
            && let Some(spaces) = &self.unicode_spaces
        {
            *spaces.borrow_mut() = UnicodeSpaces::new(start);
        }
        let token = match delimiter {
            // The server ends an executable comment at the first `*/`
            // that stands where a token could start.
            _ if self.executable.is_some() && self.text[start..].starts_with("*/") => {
                self.executable = None;
                self.plain(ScriptTokenKind::ExecutableMarker, start + 2)
            }
            Some(delimiter) if !delimiter.is_empty() && self.text[start..].starts_with(delimiter) => {
                self.plain(ScriptTokenKind::Semicolon, start + delimiter.len())
            }
            _ => self.lex_at(start, first, delimiter),
        };
        self.pos = token.range.end;
        if token.kind == ScriptTokenKind::Semicolon {
            self.in_statement = false;
        } else if !token.kind.is_trivia() {
            self.in_statement = true;
        }
        Some(token)
    }

    fn lex_at(&mut self, start: usize, first: u8, delimiter: Option<&str>) -> LexedToken {
        let next = self.bytes.get(start + 1).copied();
        if self.syntax.tcl_parameters
            && let Some(end) = self.tcl_parameter_end(start, first)
        {
            return self.plain(ScriptTokenKind::Word, end);
        }
        if let Some(token) = self.oracle_wide_form(start) {
            return token;
        }
        if let Some(len) = self.sign_at(start) {
            return self.plain(ScriptTokenKind::Punct, start + len);
        }
        match first {
            b if is_space(b) => self.plain(ScriptTokenKind::Whitespace, self.whitespace_end(start)),
            _ if self.blank_at(start).is_some() => self.plain(ScriptTokenKind::Whitespace, self.whitespace_end(start)),
            0xEF if self.syntax.byte_order_mark_is_space && self.bytes[start..].starts_with(BYTE_ORDER_MARK) => {
                self.plain(ScriptTokenKind::Whitespace, start + BYTE_ORDER_MARK.len())
            }
            b'-' if next == Some(b'-') && self.dash_comment_starts(start) => self.line_comment(start),
            b'-' if self.syntax.pipe_chains && self.text[start..].starts_with("->>") => {
                self.plain(ScriptTokenKind::Semicolon, start + 3)
            }
            b'#' if self.hash_comment_starts(next) => self.line_comment(start),
            b'/' if next == Some(b'*') => self.comment(start),
            b'/' if next == Some(b'/') && self.syntax.slash_slash_comment => self.line_comment(start),
            b'\'' => self.quoted(start, self.syntax.single_quote),
            b'"' => self.quoted(start, self.double_quote()),
            b'`' => match self.syntax.backtick {
                Some(rule) => self.quoted(start, rule),
                None => self.plain(ScriptTokenKind::Punct, start + 1),
            },
            0xE2 if self.unicode_quote_at(start).is_some() => self.unicode_quoted(start),
            b'[' => self.bracketed(start),
            b'$' => self.dollar(start, delimiter),
            b';' if delimiter.is_none() => self.plain(ScriptTokenKind::Semicolon, start + 1),
            b'(' => self.plain(ScriptTokenKind::OpenParen, start + 1),
            b')' => self.plain(ScriptTokenKind::CloseParen, start + 1),
            b'@' if self.syntax.user_variables => self.user_variable(start, delimiter),
            b if b.is_ascii_digit() => match self.digit_led_name_end(start, delimiter) {
                Some(end) => self.plain(ScriptTokenKind::Word, end),
                None => self.plain(ScriptTokenKind::Number, self.number_end(start, delimiter)),
            },
            b'.' if next.is_some_and(|b| b.is_ascii_digit())
                && !self.follows_dot(start)
                && !self.qualifies_a_name(start) =>
            {
                self.plain(ScriptTokenKind::Number, self.number_end(start, delimiter))
            }
            b if self.is_word_start(b) => self.word(start, delimiter),
            b if b >= 0x80 => self.plain(ScriptTokenKind::Punct, start + char_len(self.text, start)),
            _ => self.plain(ScriptTokenKind::Punct, start + 1),
        }
    }

    fn plain(&self, kind: ScriptTokenKind, end: usize) -> LexedToken {
        LexedToken {
            kind,
            range: self.pos..end,
            open: None,
        }
    }

    fn unterminated(&self, start: usize, construct: OpenConstruct) -> LexedToken {
        LexedToken {
            kind: ScriptTokenKind::Unterminated,
            range: start..self.bytes.len(),
            open: Some(construct),
        }
    }

    fn whitespace_end(&self, start: usize) -> usize {
        let mut end = start;
        while let Some(&b) = self.bytes.get(end) {
            if let Some(len) = self.blank_at(end) {
                end += len;
                continue;
            }
            if !is_space(b) {
                break;
            }
            end += 1;
            if b == b'\n' {
                break;
            }
        }
        end
    }

    fn dash_comment_starts(&self, start: usize) -> bool {
        let spaced = !self.syntax.dash_comment_needs_space
            || self
                .bytes
                .get(start + 2)
                .is_none_or(|b| b.is_ascii_whitespace() || b.is_ascii_control());
        spaced && !self.empty_exponent_takes(start)
    }

    // Whether this reading's server took the `-` at `dash` with the exponent before it, so no comment starts there.
    fn empty_exponent_takes(&self, dash: usize) -> bool {
        let exponents = self.reading.empty_exponents();
        exponents != EmptyExponents::Unsigned
            && match mysql_empty_exponent::part(self.bytes, dash) {
                Some(Part::Sign) => true,
                Some(Part::Following) => exponents == EmptyExponents::SignedBeforeOneCharacter,
                None => false,
            }
    }

    fn hash_comment_starts(&self, next: Option<u8>) -> bool {
        match self.syntax.hash_comment {
            HashComment::None => false,
            HashComment::Always => true,
            HashComment::SpaceOrBang => matches!(next, Some(b' ' | b'!')),
        }
    }

    fn line_comment(&self, start: usize) -> LexedToken {
        let ends_at_cr = self.syntax.line_comment_ends_at_cr;
        let end = self
            .bytes
            .get(start..)
            .and_then(|rest| rest.iter().position(|&b| b == b'\n' || (ends_at_cr && b == b'\r')))
            .map_or(self.bytes.len(), |offset| start + offset);
        self.plain(ScriptTokenKind::LineComment, end)
    }

    fn comment(&mut self, start: usize) -> LexedToken {
        let read = match self.syntax.executable_comments {
            true => read_at(&self.bytes[start..], self.reading),
            false => None,
        };
        match read {
            None => self.block_comment(start),
            Some(CommentRead::Runs { content_start }) => {
                self.executable.get_or_insert(start);
                self.plain(ScriptTokenKind::ExecutableMarker, start + content_start)
            }
            Some(CommentRead::Skipped) => self.skipped_comment(start),
        }
    }

    /// A comment a server's version skips, read as its `consume_comment`
    /// reads it: bytes to the first `*/`, past one level of `/* */`.
    fn skipped_comment(&self, start: usize) -> LexedToken {
        let close = |from: usize| {
            self.text
                .get(from..)
                .and_then(|rest| rest.find("*/"))
                .map(|offset| from + offset + 2)
        };
        let mut index = start + 2;
        while let Some(&b) = self.bytes.get(index) {
            let next = self.bytes.get(index + 1).copied();
            if b == b'/' && next == Some(b'*') {
                match close(index + 2) {
                    Some(end) => index = end,
                    None => break,
                }
            } else if b == b'*' && next == Some(b'/') {
                return self.plain(ScriptTokenKind::BlockComment, index + 2);
            } else {
                index += 1;
            }
        }
        self.unterminated(start, OpenConstruct::BlockComment)
    }

    fn block_comment(&self, start: usize) -> LexedToken {
        let mut depth = 1u32;
        let mut index = start + 2;
        while let Some(&b) = self.bytes.get(index) {
            let next = self.bytes.get(index + 1).copied();
            if b == b'*' && next == Some(b'/') {
                depth -= 1;
                index += 2;
                if depth == 0 {
                    return self.plain(ScriptTokenKind::BlockComment, index);
                }
            } else if b == b'/' && next == Some(b'*') && self.syntax.nested_block_comments {
                depth += 1;
                index += 2;
            } else {
                index += 1;
            }
        }
        self.unterminated(start, OpenConstruct::BlockComment)
    }

    fn quoted(&self, start: usize, rule: QuoteRule) -> LexedToken {
        let backslash = match rule.backslash {
            BackslashPolicy::Never => false,
            BackslashPolicy::Always => true,
            BackslashPolicy::WhenEnabled => self.settings.backslash_escapes,
        };
        let (kind, construct) = match rule.kind {
            QuoteKind::StringLiteral => (ScriptTokenKind::StringLiteral, OpenConstruct::StringLiteral),
            QuoteKind::QuotedIdentifier => (ScriptTokenKind::QuotedIdentifier, OpenConstruct::QuotedIdentifier),
        };
        let quote = self.bytes[start];
        let end = match self.syntax.triple_quotes {
            true => self.googlesql_quote_end(start, quote, rule.kind),
            false => self.quote_end(start + 1, quote, backslash),
        };
        match end {
            Some(end) => self.plain(kind, end),
            None => self.unterminated(start, construct),
        }
    }

    fn googlesql_quote_end(&self, start: usize, quote: u8, kind: QuoteKind) -> Option<usize> {
        let triple = [quote; 3];
        let closer = match kind == QuoteKind::StringLiteral && self.bytes[start..].starts_with(&triple) {
            true => &triple[..],
            false => &triple[..1],
        };
        let mut index = start + closer.len();
        while let Some(&b) = self.bytes.get(index) {
            if b == b'\\' {
                index += 2;
            } else if self.bytes[index..].starts_with(closer) {
                return Some(index + closer.len());
            } else {
                index += 1;
            }
        }
        None
    }

    fn quote_end(&self, from: usize, quote: u8, backslash: bool) -> Option<usize> {
        let mut index = from;
        while let Some(&b) = self.bytes.get(index) {
            if backslash && b == b'\\' {
                index += 2;
            } else if b == quote {
                if self.bytes.get(index + 1) == Some(&quote) {
                    index += 2;
                } else {
                    return Some(index + 1);
                }
            } else {
                index += 1;
            }
        }
        None
    }

    /// An `E'...'` string, and on PostgreSQL every `'...'` that continues
    /// it: the server reads those by the rules of the first piece, so a
    /// backslash escapes in them whatever `standard_conforming_strings` says.
    fn escape_string(&self, start: usize) -> LexedToken {
        let mut from = start + 2;
        loop {
            let Some(end) = self.quote_end(from, b'\'', true) else {
                return self.unterminated(start, OpenConstruct::StringLiteral);
            };
            let continued = match self.syntax.escape_string_continues {
                true => self.continuing_quote(end),
                false => None,
            };
            match continued {
                Some(quote) => from = quote + 1,
                None => return self.plain(ScriptTokenKind::StringLiteral, end),
            }
        }
    }

    /// The quote that carries on the string that closed just before
    /// `from`, as PostgreSQL's `quotecontinue` rule finds it: only blanks
    /// and `--` comments in between, a line break among them. PostgreSQL
    /// 16 takes a vertical tab for a blank; older servers refuse the text.
    fn continuing_quote(&self, from: usize) -> Option<usize> {
        let mut index = from;
        let mut line_broke = false;
        loop {
            match *self.bytes.get(index)? {
                b'\n' | b'\r' => {
                    line_broke = true;
                    index += 1;
                }
                b' ' | b'\t' | 0x0b | 0x0c => index += 1,
                b'-' if self.bytes.get(index + 1) == Some(&b'-') => {
                    index += self.bytes[index..].iter().position(|&b| b == b'\n' || b == b'\r')?;
                }
                b'\'' if line_broke => return Some(index),
                _ => return None,
            }
        }
    }

    fn unicode_quote_at(&self, at: usize) -> Option<UnicodeQuote> {
        if !self.syntax.unicode_quotes {
            return None;
        }
        let rest = self.bytes.get(at..)?;
        [UNICODE_STRING_QUOTE, UNICODE_NAME_QUOTE]
            .into_iter()
            .find(|quote| rest.starts_with(quote.open.as_bytes()))
    }

    fn unicode_quoted(&self, start: usize) -> LexedToken {
        let Some(quote) = self.unicode_quote_at(start) else {
            return self.plain(ScriptTokenKind::Punct, start + 1);
        };
        let from = start + quote.open.len();
        match self.text.get(from..).and_then(|rest| rest.find(quote.close)) {
            Some(offset) => self.plain(quote.kind, from + offset + quote.close.len()),
            None => self.unterminated(start, quote.construct),
        }
    }

    fn double_quote(&self) -> QuoteRule {
        match self.reading.name_quotes() {
            NameQuotes::Default => self.syntax.double_quote,
            NameQuotes::Ansi | NameQuotes::Brackets => QuoteRule {
                kind: QuoteKind::QuotedIdentifier,
                backslash: BackslashPolicy::Never,
            },
        }
    }

    fn bracketed(&self, start: usize) -> LexedToken {
        let rule = match self.reading.name_quotes() {
            NameQuotes::Brackets => MARIADB_BRACKETS,
            NameQuotes::Default | NameQuotes::Ansi => self.syntax.bracket_identifier,
        };
        let doubling = match rule {
            BracketIdentifier::None => return self.plain(ScriptTokenKind::Punct, start + 1),
            BracketIdentifier::NoDoubling => false,
            BracketIdentifier::Doubling => true,
        };
        let mut index = start + 1;
        while let Some(close) = find_byte(self.bytes, index, b']') {
            if doubling && self.bytes.get(close + 1) == Some(&b']') {
                index = close + 2;
            } else {
                return self.plain(ScriptTokenKind::QuotedIdentifier, close + 1);
            }
        }
        self.unterminated(start, OpenConstruct::QuotedIdentifier)
    }

    fn dollar(&mut self, start: usize, delimiter: Option<&str>) -> LexedToken {
        if self.reading.quotes_dollar_tags()
            && let Some(token) = self.mysql_dollar_quote(start)
        {
            return token;
        }
        match self.syntax.dollar_quote {
            DollarQuote::Tagged => {
                if let Some(opener_end) = self.tagged_opener_end(start) {
                    let opener = &self.text[start..opener_end];
                    return match self.closer(opener_end, opener) {
                        Some(closer) => self.plain(ScriptTokenKind::DollarQuoted, closer + opener.len()),
                        None => self.unterminated(start, OpenConstruct::DollarQuoted),
                    };
                }
            }
            DollarQuote::Heredoc => {
                if let Some(end) = self.heredoc_end(start) {
                    return self.plain(ScriptTokenKind::DollarQuoted, end);
                }
                // A `$` before anything but a word character is a token of its own on ClickHouse, so a `$` right
                // after it may still open a heredoc.
                if !self
                    .bytes
                    .get(start + 1)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    return self.plain(ScriptTokenKind::Punct, start + 1);
                }
            }
            DollarQuote::Untagged if self.bytes.get(start + 1) == Some(&b'$') => {
                return match self.text[start + 2..].find("$$") {
                    Some(offset) => self.plain(ScriptTokenKind::DollarQuoted, start + 2 + offset + 2),
                    None => self.unterminated(start, OpenConstruct::DollarQuoted),
                };
            }
            DollarQuote::Untagged | DollarQuote::None => {}
        }
        if self.is_word_start(b'$') {
            return self.word(start, delimiter);
        }
        self.plain(ScriptTokenKind::Punct, start + 1)
    }

    /// SQLite reads `$space::name(…)` as one token, and the same after `@`,
    /// `:` and `#`, as `sqlite3GetToken` reads it: a parameter whose name
    /// runs from the parenthesis to the next `)` whatever stands between,
    /// a quote or a `;` included. White space or the end of the text ends
    /// it first, as a token SQLite refuses. `None` for a name that is one
    /// word, which needs no rule of its own.
    fn tcl_parameter_end(&self, start: usize, first: u8) -> Option<usize> {
        if !matches!(first, b'$' | b'@' | b':' | b'#') {
            return None;
        }
        let mut named = false;
        let mut qualified = false;
        let mut index = start + 1;
        while let Some(&b) = self.bytes.get(index) {
            match b {
                b if self.is_word_part(b) => {
                    named = true;
                    index += 1;
                }
                b':' if self.bytes.get(index + 1) == Some(&b':') => {
                    qualified = true;
                    index += 2;
                }
                b'(' if named => {
                    let stop = self.bytes[index..]
                        .iter()
                        .position(|&b| matches!(b, b')' | 0) || is_space(b))
                        .map_or(self.bytes.len(), |offset| index + offset);
                    return Some(stop + usize::from(self.bytes.get(stop) == Some(&b')')));
                }
                _ => break,
            }
        }
        qualified.then_some(index)
    }

    /// MySQL 8.1 and later quote text in `$tag$ … $tag$` where a token
    /// starts, as `get_dollar_quoted_text` reads it. A `$` that breaks a
    /// partial match of the closer cannot start the next one.
    fn mysql_dollar_quote(&self, start: usize) -> Option<LexedToken> {
        // After `.` or `@` the server is inside a name.
        if start
            .checked_sub(1)
            .and_then(|before| self.bytes.get(before))
            .is_some_and(|b| matches!(b, b'.' | b'@'))
        {
            return None;
        }
        let opener_end = dollar_tag_end(self.bytes, start)?;
        let closer = &self.bytes[start..opener_end];
        let mut matched = 0;
        for (index, &b) in self.bytes.iter().enumerate().skip(opener_end) {
            if matched > 0 && b == closer[matched] {
                matched += 1;
                if matched == closer.len() {
                    return Some(self.plain(ScriptTokenKind::DollarQuoted, index + 1));
                }
            } else {
                matched = usize::from(matched == 0 && b == b'$');
            }
        }
        Some(self.unterminated(start, OpenConstruct::DollarQuoted))
    }

    /// After `@` MySQL reads a quoted name, a second `@` that opens a
    /// system variable, or a run of ASCII letters, digits, `.`, `_` and
    /// `$` (`MY_LEX_USER_END` and `MY_LEX_HOSTNAME` in `sql/sql_lex.cc`).
    /// The run is one word read in one pass, so its dots never qualify a
    /// name. A client DELIMITER ends it, as the client splits first.
    fn user_variable(&self, start: usize, delimiter: Option<&str>) -> LexedToken {
        let delimiter = delimiter.filter(|delimiter| !delimiter.is_empty());
        let opens_system_variable = start
            .checked_sub(1)
            .is_some_and(|before| self.bytes.get(before) == Some(&b'@'));
        let mut end = start + 1;
        while !opens_system_variable
            && let Some(&b) = self.bytes.get(end)
            && (b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$'))
            && !delimiter.is_some_and(|delimiter| self.bytes[end..].starts_with(delimiter.as_bytes()))
        {
            end += 1;
        }
        let kind = if end > start + 1 {
            ScriptTokenKind::Word
        } else {
            ScriptTokenKind::Punct
        };
        self.plain(kind, end)
    }

    fn tagged_opener_end(&self, start: usize) -> Option<usize> {
        let mut index = start + 1;
        let first = *self.bytes.get(index)?;
        if first != b'$' {
            if !(first.is_ascii_alphabetic() || first == b'_' || self.non_ascii_name_byte(index)) {
                return None;
            }
            while self
                .bytes
                .get(index)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || self.non_ascii_name_byte(index))
            {
                index += 1;
            }
            if self.bytes.get(index) != Some(&b'$') {
                return None;
            }
        }
        Some(index + 1)
    }

    /// Where the first `opener` after `from` starts. One that holds a space
    /// DuckDB's pass blanks is no longer the opener's text.
    fn closer(&self, from: usize, opener: &str) -> Option<usize> {
        let holds_space = (0..opener.len()).any(|at| unicode_spaces::space_len(opener.as_bytes(), at).is_some());
        let mut search = from;
        loop {
            let at = search + self.text.get(search..)?.find(opener)?;
            if !holds_space || (at..at + opener.len()).all(|byte| self.blank_at(byte).is_none()) {
                return Some(at);
            }
            // The opener starts with `$`, so the next byte starts a character.
            search = at + 1;
        }
    }

    fn heredoc_end(&mut self, start: usize) -> Option<usize> {
        let close = find_byte(self.bytes, start + 1, b'$')?;
        let opener = &self.text[start..=close];
        if self.reading.heredoc_word_tags()
            && !opener[1..opener.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return None;
        }
        if self.missing_heredoc_closers.contains(opener) {
            return None;
        }
        match self.text[close + 1..].find(opener) {
            Some(offset) => Some(close + 1 + offset + opener.len()),
            None => {
                self.missing_heredoc_closers.insert(opener);
                None
            }
        }
    }

    fn word(&self, start: usize, delimiter: Option<&str>) -> LexedToken {
        let end = self.word_end(start + 1, delimiter);
        if self.syntax.alternative_quotes
            && let Some(token) = self.alternative_quote(start, end)
        {
            return token;
        }
        let is_escape_prefix = match self.bytes[start] {
            b'e' | b'E' => self.syntax.escape_string_prefix,
            b'b' | b'B' => self.syntax.escape_bytes_prefix,
            _ => false,
        };
        if is_escape_prefix && end == start + 1 && self.bytes.get(end) == Some(&b'\'') {
            return self.escape_string(start);
        }
        self.plain(ScriptTokenKind::Word, end)
    }

    // `q'[...]'` and `nq'{...}'`. A blank or a quote is no delimiter (ORA-00911), so there the prefix stays a name.
    fn alternative_quote(&self, start: usize, prefix_end: usize) -> Option<LexedToken> {
        let prefix = self.text.get(start..prefix_end)?;
        if !(prefix.eq_ignore_ascii_case("q") || prefix.eq_ignore_ascii_case("nq")) {
            return None;
        }
        let quoted = self.text.get(prefix_end..)?.strip_prefix('\'')?;
        let (closer, content) = alternative_closer(quoted)?;
        let from = self.text.len() - content.len();
        Some(match content.find(&format!("{closer}'")) {
            Some(offset) => self.plain(ScriptTokenKind::StringLiteral, from + offset + closer.len_utf8() + 1),
            None => self.unterminated(start, OpenConstruct::StringLiteral),
        })
    }

    fn oracle_wide_form(&self, start: usize) -> Option<LexedToken> {
        if !self.syntax.oracle_wide_forms {
            return None;
        }
        let rest = self.text.get(start..)?;
        if rest.starts_with("\u{ff0d}-") {
            return Some(self.line_comment(start));
        }
        if rest.starts_with("\u{ff0f}*") {
            let content = start + "\u{ff0f}*".len();
            return Some(match self.text[content..].find("*/") {
                Some(offset) => self.plain(ScriptTokenKind::BlockComment, content + offset + 2),
                None => self.unterminated(start, OpenConstruct::BlockComment),
            });
        }
        let kind = match rest.chars().next()? {
            '\u{ff08}' => ScriptTokenKind::OpenParen,
            '\u{ff09}' => ScriptTokenKind::CloseParen,
            _ => return None,
        };
        Some(self.plain(kind, start + '\u{ff08}'.len_utf8()))
    }

    fn word_end(&self, from: usize, delimiter: Option<&str>) -> usize {
        let delimiter = delimiter.filter(|d| d.bytes().next().is_some_and(|b| self.is_word_part(b)));
        let mut end = from;
        while let Some(&b) = self.bytes.get(end) {
            if !self.is_word_part(b)
                || (b >= 0x80
                    && (self.blank_at(end).is_some()
                        || self.sign_at(end).is_some()
                        || self.unicode_quote_at(end).is_some()))
                || delimiter.is_some_and(|d| self.bytes[end..].starts_with(d.as_bytes()))
            {
                break;
            }
            end += 1;
        }
        end
    }

    /// A numeric constant as SQL spells it: digits, an optional fraction
    /// and an optional exponent, so `0.5` and `1.5e-3` stay one token.
    /// Letters and underscores glued on after that (`0x1F`, `1_000`, a
    /// malformed `1abc`) stay part of it, as they did before. An exponent
    /// needs a digit.
    fn number_end(&self, start: usize, delimiter: Option<&str>) -> usize {
        if self.syntax.number_end == NumberEnd::TSql {
            return self.tsql_number_end(start);
        }
        let digit_at = |at: usize| self.bytes.get(at).is_some_and(u8::is_ascii_digit);
        let digits_end = |mut at: usize| {
            loop {
                while digit_at(at) {
                    at += 1;
                }
                let separator = self.syntax.digit_separators
                    && self.bytes.get(at) == Some(&b'_')
                    && at.checked_sub(1).is_some_and(digit_at)
                    && digit_at(at + 1);
                if !separator {
                    return at;
                }
                at += 1;
            }
        };
        let mut end = digits_end(start);
        if self.bytes.get(end) == Some(&b'.') && self.bytes.get(end + 1) != Some(&b'.') {
            end = digits_end(end + 1);
        }
        if matches!(self.bytes.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(self.bytes.get(end + 1), Some(b'+' | b'-')));
            if digit_at(end + 1 + sign) {
                end = digits_end(end + 1 + sign);
            }
        }
        if self.syntax.number_end == NumberEnd::TypeSuffix {
            return end + usize::from(matches!(self.bytes.get(end), Some(b'f' | b'F' | b'd' | b'D')));
        }
        if self.syntax.ascii_words {
            return end
                + self.bytes[end..]
                    .iter()
                    .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
                    .count();
        }
        self.word_end(end, delimiter)
    }

    // T-SQL ends a constant where its digits end, so whatever is glued on starts the next token: `1DELETE`, `1E+DELETE`
    // (an `e` with no digits is the number's) and `0xDELETE` (the hex digits `DE`). Measured on Azure SQL Edge; the
    // readings in `TSqlConstants` cover what was not.
    fn tsql_number_end(&self, start: usize) -> usize {
        let constants = self.reading.tsql();
        let digits_end = |from: usize| from + self.bytes[from..].iter().take_while(|b| b.is_ascii_digit()).count();
        if matches!(self.bytes.get(start..start + 2), Some([b'0', b'x' | b'X'])) {
            let mut end = start + 2;
            loop {
                end += self.bytes[end..].iter().take_while(|b| b.is_ascii_hexdigit()).count();
                let line_break = match self.bytes.get(end..end + 3) {
                    _ if !constants.continued_binaries || self.bytes.get(end) != Some(&b'\\') => 0,
                    Some([_, b'\r', b'\n']) => 2,
                    _ if self.bytes.get(end + 1) == Some(&b'\n') => 1,
                    _ => 0,
                };
                if line_break == 0 {
                    return end;
                }
                end += 1 + line_break;
            }
        }
        let mut end = digits_end(start);
        if self.bytes.get(end) == Some(&b'.') {
            end = digits_end(end + 1);
        }
        if !matches!(self.bytes.get(end), Some(b'e' | b'E'))
            || (constants.money_without_exponents && self.follows_currency(start))
        {
            return end;
        }
        let sign = matches!(self.bytes.get(end + 1), Some(b'+' | b'-'));
        let dashes = self.bytes.get(end + 1..end + 3) == Some(b"--".as_slice());
        if digits_end(end + 1 + usize::from(sign)) > end + 1 + usize::from(sign)
            || (dashes && constants.signed_empty_exponents)
        {
            return digits_end(end + 1 + usize::from(sign));
        }
        end + 1
    }

    // `$`, `£` or another sign before the number, with only blanks and a sign between, makes it money.
    fn follows_currency(&self, start: usize) -> bool {
        let before = self.text[..start].trim_end_matches(|c: char| is_space_char(c) || c == '+' || c == '-');
        before.chars().next_back().is_some_and(|c| c == '$' || is_tsql_sign(c))
    }

    /// The second dot of a `1..2` range is punctuation, not the start of `.2`.
    fn follows_dot(&self, at: usize) -> bool {
        at.checked_sub(1).and_then(|before| self.bytes.get(before)) == Some(&b'.')
    }

    // The `.` at `dot` comes right after a bare name, so MySQL reads what follows it as a name, digits and all:
    // `t.2fa`. After a quoted name MySQL starts afresh, so `` `t`.5 `` is a number.
    fn qualifies_a_name(&self, dot: usize) -> bool {
        self.syntax.digit_led_names
            && dot
                .checked_sub(1)
                .and_then(|before| self.bytes.get(before))
                .is_some_and(|&b| self.is_word_part(b))
    }

    // Where a MySQL name that starts with a digit ends, from `MY_LEX_NUMBER_IDENT` in `sql/sql_lex.cc`: digits glued to
    // a name character are a name, unless they make `0x` hex, `0b` bits or an exponent with its digits.
    fn digit_led_name_end(&self, start: usize, delimiter: Option<&str>) -> Option<usize> {
        if !self.syntax.digit_led_names {
            return None;
        }
        let name_end = || self.word_end(start, delimiter);
        if start
            .checked_sub(1)
            .is_some_and(|dot| self.qualifies_a_name(dot) && self.follows_dot(start))
        {
            return Some(name_end());
        }
        let digits = |from: usize, is: fn(&u8) -> bool| {
            from + self
                .bytes
                .get(from..)
                .unwrap_or_default()
                .iter()
                .take_while(|b| is(b))
                .count()
        };
        // A MySQL DELIMITER such as `$$` ends the number, not the name.
        let name_byte = |at: usize| self.word_end(at, delimiter) > at;
        if let Some(&marker @ (b'x' | b'b')) = self.bytes.get(start + 1)
            && self.bytes[start] == b'0'
        {
            let end = if marker == b'x' {
                digits(start + 2, u8::is_ascii_hexdigit)
            } else {
                digits(start + 2, |b: &u8| matches!(*b, b'0' | b'1'))
            };
            return (end == start + 2 || name_byte(end)).then(name_end);
        }
        let end = digits(start, u8::is_ascii_digit);
        if !name_byte(end) {
            return None;
        }
        if matches!(self.bytes.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(self.bytes.get(end + 1), Some(b'+' | b'-')));
            if self.bytes.get(end + 1 + sign).is_some_and(u8::is_ascii_digit) {
                return None;
            }
        }
        Some(name_end())
    }

    fn is_word_start(&self, b: u8) -> bool {
        b.is_ascii_alphabetic()
            || b == b'_'
            || (b >= 0x80 && !self.syntax.ascii_words)
            || self.syntax.word_start_extra.contains(&b)
    }

    fn is_word_part(&self, b: u8) -> bool {
        b.is_ascii_alphanumeric()
            || b == b'_'
            || (b >= 0x80 && !self.syntax.ascii_words)
            || self.syntax.word_part_extra.contains(&b)
    }

    // A character outside ASCII that T-SQL keeps out of every name ends a word and stands alone.
    fn sign_at(&self, at: usize) -> Option<usize> {
        if !self.syntax.non_ascii_signs_end_words || self.bytes.get(at).is_none_or(|b| b.is_ascii()) {
            return None;
        }
        let sign = self.text.get(at..)?.chars().next()?;
        is_tsql_sign(sign).then_some(sign.len_utf8())
    }

    fn non_ascii_name_byte(&self, at: usize) -> bool {
        self.bytes.get(at).is_some_and(|&b| b >= 0x80) && self.blank_at(at).is_none()
    }

    /// How long the non-ASCII space at `at` is, when DuckDB's pass turns it
    /// into a space.
    fn blank_at(&self, at: usize) -> Option<usize> {
        if self.syntax.ascii_words {
            return clickhouse_space_len(self.bytes, at);
        }
        if self.syntax.oracle_wide_forms {
            return match self.bytes.get(at..)? {
                [0, ..] => Some(1),
                [0xE3, 0x80, 0x80, ..] => Some(3),
                _ => None,
            };
        }
        let spaces = self.unicode_spaces.as_ref()?;
        let len = unicode_spaces::space_len(self.bytes, at)?;
        spaces.borrow_mut().blanks(self.bytes, at).then_some(len)
    }
}

// What ends an alternative-quoted string whose text after `q'` is `quoted`, and the text after its delimiter.
pub(crate) fn alternative_closer(quoted: &str) -> Option<(char, &str)> {
    let delimiter = quoted.chars().next()?;
    let closer = match delimiter {
        '\'' | ' ' | '\t' | '\n' | '\r' => return None,
        '[' => ']',
        '{' => '}',
        '(' => ')',
        '<' => '>',
        same => same,
    };
    Some((closer, &quoted[delimiter.len_utf8()..]))
}

pub(crate) fn unquoted_name(text: &str) -> &str {
    text.strip_prefix(UNICODE_NAME_QUOTE.open)
        .and_then(|inner| inner.strip_suffix(UNICODE_NAME_QUOTE.close))
        .or_else(|| text.get(1..text.len().saturating_sub(1)))
        .unwrap_or_default()
}

// The spaces outside ASCII that ClickHouse's `skipWhitespacesUTF8` skips.
fn clickhouse_space_len(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at..)? {
        [0xC2, 0x85 | 0xA0, ..] => Some(2),
        [0xE1, 0xA0, 0x8E, ..]
        | [0xE2, 0x80, 0x80..=0x8D | 0xA8 | 0xA9 | 0xAF, ..]
        | [0xE2, 0x81, 0x9F | 0xA0, ..]
        | [0xE3, 0x80, 0x80, ..]
        | [0xEF, 0xBB, 0xBF, ..] => Some(3),
        _ => None,
    }
}

fn char_len(text: &str, at: usize) -> usize {
    text.get(at..)
        .and_then(|rest| rest.chars().next())
        .map_or(1, char::len_utf8)
}

fn is_space_char(c: char) -> bool {
    c.is_ascii() && is_space(c as u8)
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn find_byte(bytes: &[u8], from: usize, needle: u8) -> Option<usize> {
    bytes
        .get(from..)?
        .iter()
        .position(|&b| b == needle)
        .map(|offset| from + offset)
}
