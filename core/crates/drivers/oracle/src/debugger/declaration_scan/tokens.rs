use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenKind {
    Word,
    Quoted,
    Symbol,
    Other,
}

// An unquoted word is in upper case, as Oracle resolves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Token {
    pub(super) kind: TokenKind,
    pub(super) text: String,
    pub(super) line: u32,
}

impl Token {
    pub(super) fn is_word(&self, words: &[&str]) -> bool {
        self.kind == TokenKind::Word && words.contains(&self.text.as_str())
    }

    pub(super) fn is_symbol(&self, symbol: &str) -> bool {
        self.kind == TokenKind::Symbol && self.text == symbol
    }

    pub(super) fn is_name(&self) -> bool {
        matches!(self.kind, TokenKind::Word | TokenKind::Quoted)
    }
}

pub(super) fn of(source: &str) -> Vec<Token> {
    let settings = LexicalSettings::default_for(SqlGrammar::Oracle);
    let plan = ScriptPlan::build(source, SqlGrammar::Oracle, settings);
    let mut tokens: Vec<Token> = Vec::new();
    let (mut line, mut counted, mut symbol_end) = (1, 0, None);
    for token in plan.tokens(0..source.len()) {
        let before = source.get(counted..token.range.start).unwrap_or_default();
        line += u32::try_from(before.matches('\n').count()).unwrap_or(u32::MAX);
        counted = token.range.start;
        let text = source.get(token.range.clone()).unwrap_or_default();
        let (kind, text) = match token.kind {
            kind if kind.is_trivia() => continue,
            ScriptTokenKind::Word => (TokenKind::Word, text.to_uppercase()),
            ScriptTokenKind::QuotedIdentifier => (TokenKind::Quoted, text.trim_matches('"').to_owned()),
            ScriptTokenKind::Semicolon
            | ScriptTokenKind::OpenParen
            | ScriptTokenKind::CloseParen
            | ScriptTokenKind::Punct => (TokenKind::Symbol, text.to_owned()),
            _ => (TokenKind::Other, text.to_owned()),
        };
        // `:=` and `=>` are two tokens to the scanner.
        let joins = symbol_end == Some(token.range.start)
            && tokens
                .last()
                .is_some_and(|last| matches!((last.text.as_str(), text.as_str()), (":", "=") | ("=", ">")));
        symbol_end = (kind == TokenKind::Symbol).then_some(token.range.end);
        match tokens.last_mut().filter(|_| joins) {
            Some(last) => last.text.push_str(&text),
            None => tokens.push(Token { kind, text, line }),
        }
    }
    tokens
}
