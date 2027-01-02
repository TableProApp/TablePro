use super::column_type::CLAUSE_WORDS;
use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::script::{ScriptToken, ScriptTokenKind};

#[derive(Debug)]
pub(super) struct Lexeme<'a> {
    pub(super) kind: ScriptTokenKind,
    pub(super) text: &'a str,
    pub(super) start: usize,
    pub(super) end: usize,
}

impl<'a> Lexeme<'a> {
    pub(super) fn new(source: &'a str, token: ScriptToken) -> Option<Self> {
        Some(Self {
            kind: token.kind,
            text: source.get(token.range.clone())?,
            start: token.range.start,
            end: token.range.end,
        })
    }

    pub(super) fn is_word(&self, word: &str) -> bool {
        self.kind == ScriptTokenKind::Word && self.text.eq_ignore_ascii_case(word)
    }

    pub(super) fn is_punct(&self, punct: &str) -> bool {
        self.kind == ScriptTokenKind::Punct && self.text == punct
    }

    pub(super) fn opens_group(&self) -> bool {
        self.kind == ScriptTokenKind::OpenParen
    }

    // How many brackets this opens and closes; `angles` counts `<` and `>`, so `>>` closes two.
    pub(super) fn brackets(&self, angles: bool) -> (usize, usize) {
        let all = |c: char| self.kind == ScriptTokenKind::Punct && self.text.chars().all(|found| found == c);
        match self.kind {
            ScriptTokenKind::OpenParen => (1, 0),
            ScriptTokenKind::CloseParen => (0, 1),
            _ if self.is_punct("[") || self.is_punct("{") => (1, 0),
            _ if self.is_punct("]") || self.is_punct("}") => (0, 1),
            _ if angles && all('<') => (self.text.len(), 0),
            _ if angles && all('>') => (0, self.text.len()),
            _ => (0, 0),
        }
    }

    pub(super) fn is_keyword(&self, grammar: SqlGrammar) -> bool {
        self.kind == ScriptTokenKind::Word
            && (grammar.keywords().any(|keyword| self.is_word(keyword))
                || CLAUSE_WORDS.iter().any(|keyword| self.is_word(keyword)))
    }

    // SQLite's `FROM window w` names a table, where WINDOW elsewhere starts a clause.
    pub(super) fn names_a_table(&self, grammar: SqlGrammar) -> bool {
        // MySQL's `INTO @saved` writes a user variable, which the lexer reads as one word.
        let user_variable = grammar.lexes_like() == SqlGrammar::MySql && self.text.starts_with('@');
        self.kind != ScriptTokenKind::Word
            || (!user_variable && grammar.takes_keyword_as_name(self.text))
            || (!user_variable
                && !grammar.is_reserved(self.text)
                && !CLAUSE_WORDS.iter().any(|keyword| self.is_word(keyword)))
    }

    pub(super) fn identifier(&self) -> Option<String> {
        match self.kind {
            ScriptTokenKind::Word => Some(self.text.to_owned()),
            ScriptTokenKind::QuotedIdentifier => Some(unquote(self.text)),
            _ => None,
        }
    }
}

fn unquote(text: &str) -> String {
    let close = match text.chars().next() {
        Some('"') => '"',
        Some('`') => '`',
        Some('[') => ']',
        _ => return text.to_owned(),
    };
    let inner = text
        .get(1..text.len().saturating_sub(close.len_utf8()))
        .unwrap_or_default();
    inner.replace(&format!("{close}{close}"), &close.to_string())
}
