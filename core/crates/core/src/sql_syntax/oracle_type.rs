use std::ops::Range;

use super::SqlGrammar;
use super::catalog_text::tokens;
use super::parse_type::{TypeShape, ValidatedType};
use super::script::ScriptTokenKind;

// sqlparser refuses `NUMBER(*,2)`, `INTERVAL DAY(2) TO SECOND(6)`, `LONG RAW` and `VECTOR(3, FLOAT32)`.
const BUILT_IN: &[&str] = &[
    "BFILE",
    "BIGINT",
    "BINARY_DOUBLE",
    "BINARY_FLOAT",
    "BLOB",
    "BOOL",
    "BOOLEAN",
    "CHAR",
    "CHARACTER",
    "CLOB",
    "DATE",
    "DEC",
    "DECIMAL",
    "FLOAT",
    "INT",
    "INTEGER",
    "JSON",
    "LONG",
    "NCHAR",
    "NCLOB",
    "NUMBER",
    "NUMERIC",
    "NVARCHAR2",
    "RAW",
    "REAL",
    "ROWID",
    "SMALLINT",
    "TINYINT",
    "UROWID",
    "VARCHAR",
    "VARCHAR2",
    "VECTOR",
];

struct Reader<'a> {
    text: &'a str,
    tokens: &'a [(ScriptTokenKind, Range<usize>)],
}

pub(super) fn parse(text: &str) -> Option<ValidatedType> {
    let tokens = tokens(text, SqlGrammar::Oracle);
    let mut reader = Reader { text, tokens: &tokens };
    let shape = reader.data_type()?;
    reader.tokens.is_empty().then(|| ValidatedType {
        text: text.to_owned(),
        shape,
    })
}

impl<'a> Reader<'a> {
    fn data_type(&mut self) -> Option<TypeShape> {
        const NAMED: TypeShape = TypeShape::Named { unsigned: false };
        if self.words(&["INTERVAL"]) {
            return self.interval().map(|()| NAMED);
        }
        if self.words(&["TIMESTAMP"]) {
            self.arguments()?;
            if self.words(&["WITH"]) {
                self.words(&["LOCAL"]);
                self.words(&["TIME", "ZONE"]).then_some(())?;
            }
            return Some(NAMED);
        }
        if self.words(&["DOUBLE", "PRECISION"]) || self.words(&["LONG", "RAW"]) {
            return Some(NAMED);
        }
        if self.words(&["NATIONAL", "CHARACTER"])
            || self.words(&["NATIONAL", "CHAR"])
            || self.words(&["CHARACTER", "VARYING"])
            || self.words(&["CHAR", "VARYING"])
            || self.words(&["NCHAR", "VARYING"])
        {
            self.words(&["VARYING"]);
            return self.arguments().map(|()| NAMED);
        }
        if self.words(&["REF"]) {
            self.name()?;
            return self.name_after_dot().map(|_| TypeShape::Custom);
        }
        let (kind, first) = self.name()?;
        let qualified = self.name_after_dot()?;
        let built_in =
            !qualified && kind == ScriptTokenKind::Word && BUILT_IN.iter().any(|name| name.eq_ignore_ascii_case(first));
        if built_in {
            return self.arguments().map(|()| NAMED);
        }
        let reserved = kind == ScriptTokenKind::Word && SqlGrammar::Oracle.is_reserved(first);
        (!reserved).then_some(TypeShape::Custom)
    }

    fn interval(&mut self) -> Option<()> {
        if self.words(&["YEAR"]) {
            self.arguments()?;
            return self.words(&["TO", "MONTH"]).then_some(());
        }
        self.words(&["DAY"]).then_some(())?;
        self.arguments()?;
        self.words(&["TO", "SECOND"]).then_some(())?;
        self.arguments()
    }

    // Numbers, signs, `*`, words and nested parentheses, as `(10 CHAR)`, `(*, -2)` and `(ARRAY(NUMBER, 5))` hold. Nothing
    // among them ends the list or the statement.
    fn arguments(&mut self) -> Option<()> {
        if self.kind() != Some(ScriptTokenKind::OpenParen) {
            return Some(());
        }
        let mut depth = 0usize;
        while let Some(((kind, range), rest)) = self.tokens.split_first() {
            let allowed = match kind {
                ScriptTokenKind::OpenParen => {
                    depth += 1;
                    true
                }
                ScriptTokenKind::CloseParen => {
                    depth -= 1;
                    true
                }
                ScriptTokenKind::Number | ScriptTokenKind::Word => true,
                ScriptTokenKind::Punct => {
                    matches!(self.text.get(range.clone()), Some("," | "*" | "+" | "-"))
                }
                _ => false,
            };
            if !allowed {
                return None;
            }
            self.tokens = rest;
            if depth == 0 {
                return Some(());
            }
        }
        None
    }

    fn name(&mut self) -> Option<(ScriptTokenKind, &'a str)> {
        let ((kind, range), rest) = self.tokens.split_first()?;
        let named = matches!(kind, ScriptTokenKind::Word | ScriptTokenKind::QuotedIdentifier);
        let text = self.text.get(range.clone()).filter(|_| named)?;
        self.tokens = rest;
        Some((*kind, text))
    }

    // `"SHOP"."POINT"`; None when nothing the dot can lead to follows it.
    fn name_after_dot(&mut self) -> Option<bool> {
        let dot = self
            .tokens
            .first()
            .is_some_and(|(_, range)| self.text.get(range.clone()) == Some("."));
        if !dot {
            return Some(false);
        }
        self.tokens = self.tokens.get(1..)?;
        self.name().map(|_| true)
    }

    fn kind(&self) -> Option<ScriptTokenKind> {
        self.tokens.first().map(|(kind, _)| *kind)
    }

    fn words(&mut self, words: &[&str]) -> bool {
        let found = self.tokens.len() >= words.len()
            && words.iter().zip(self.tokens).all(|(word, (kind, range))| {
                *kind == ScriptTokenKind::Word
                    && self
                        .text
                        .get(range.clone())
                        .is_some_and(|text| text.eq_ignore_ascii_case(word))
            });
        if found {
            self.tokens = self.tokens.get(words.len()..).unwrap_or_default();
        }
        found
    }
}
