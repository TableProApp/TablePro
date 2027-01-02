use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_core::sql_syntax::{SqlGrammar, SyntaxKind, syntax_tokens};

use crate::window_abi::{TpStatementSpan, TpSyntaxToken};

// Indexed by the grammar codes of `tablepro_syntax_tokens`, in `SqlGrammar`'s declaration order.
// Etcd keeps its slot though no driver links it yet, so the codes past it stay put.
const GRAMMARS: [SqlGrammar; 17] = [
    SqlGrammar::PostgreSql,
    SqlGrammar::MySql,
    SqlGrammar::Sqlite,
    SqlGrammar::MsSql,
    SqlGrammar::ClickHouse,
    SqlGrammar::DuckDb,
    SqlGrammar::Cql,
    SqlGrammar::Oracle,
    SqlGrammar::Redis,
    SqlGrammar::Mongo,
    SqlGrammar::Surreal,
    SqlGrammar::Cypher,
    SqlGrammar::Etcd,
    SqlGrammar::Elasticsearch,
    SqlGrammar::Influx,
    SqlGrammar::Typesense,
    SqlGrammar::StarRocks,
];

// How an editor reads its text, for the calls that take no session; in `SqlGrammar`'s declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SqlGrammarTag {
    PostgreSql,
    MySql,
    Sqlite,
    MsSql,
    ClickHouse,
    DuckDb,
    Cql,
    Oracle,
    Redis,
    Mongo,
    Surreal,
    Cypher,
    Etcd,
    Elasticsearch,
    Influx,
    Typesense,
    StarRocks,
}

impl From<SqlGrammarTag> for SqlGrammar {
    fn from(grammar: SqlGrammarTag) -> Self {
        match grammar {
            SqlGrammarTag::PostgreSql => Self::PostgreSql,
            SqlGrammarTag::MySql => Self::MySql,
            SqlGrammarTag::Sqlite => Self::Sqlite,
            SqlGrammarTag::MsSql => Self::MsSql,
            SqlGrammarTag::ClickHouse => Self::ClickHouse,
            SqlGrammarTag::DuckDb => Self::DuckDb,
            SqlGrammarTag::Cql => Self::Cql,
            SqlGrammarTag::Oracle => Self::Oracle,
            SqlGrammarTag::Redis => Self::Redis,
            SqlGrammarTag::Mongo => Self::Mongo,
            SqlGrammarTag::Surreal => Self::Surreal,
            SqlGrammarTag::Cypher => Self::Cypher,
            SqlGrammarTag::Etcd => Self::Etcd,
            SqlGrammarTag::Elasticsearch => Self::Elasticsearch,
            SqlGrammarTag::Influx => Self::Influx,
            SqlGrammarTag::Typesense => Self::Typesense,
            SqlGrammarTag::StarRocks => Self::StarRocks,
        }
    }
}

// `None` for an unknown grammar code.
pub(crate) fn scan(grammar: u32, backslash_escapes: u32, units: &[u16], out: &mut [TpSyntaxToken]) -> Option<usize> {
    let (text, grammar, settings) = decode(grammar, backslash_escapes, units)?;
    let mut units_at = Utf16Offsets::new(&text);
    let mut written = 0;
    for (token, slot) in syntax_tokens(&text, grammar, settings).into_iter().zip(out.iter_mut()) {
        let start = units_at.at(token.range.start);
        let end = units_at.at(token.range.end);
        *slot = TpSyntaxToken {
            start: u32::try_from(start).ok()?,
            length: u32::try_from(end - start).ok()?,
            kind: kind_code(token.kind),
        };
        written += 1;
    }
    Some(written)
}

// The count of statements the text holds, which may pass `out.len()`; `None` for an unknown grammar code.
pub(crate) fn statements(
    grammar: u32,
    backslash_escapes: u32,
    units: &[u16],
    out: &mut [TpStatementSpan],
) -> Option<usize> {
    let (text, grammar, settings) = decode(grammar, backslash_escapes, units)?;
    let plan = ScriptPlan::build(&text, grammar, settings);
    let mut units_at = Utf16Offsets::new(&text);
    for (statement, slot) in plan.statements().iter().zip(out.iter_mut()) {
        *slot = TpStatementSpan {
            start: u32::try_from(units_at.at(statement.range.start)).ok()?,
            end: u32::try_from(units_at.at(statement.range.end)).ok()?,
        };
    }
    Some(plan.statements().len())
}

fn decode(grammar: u32, backslash_escapes: u32, units: &[u16]) -> Option<(String, SqlGrammar, LexicalSettings)> {
    let grammar = *GRAMMARS.get(usize::try_from(grammar).ok()?)?;
    let settings = match backslash_escapes {
        0 => LexicalSettings {
            backslash_escapes: false,
        },
        1 => LexicalSettings {
            backslash_escapes: true,
        },
        _ => LexicalSettings::default_for(grammar),
    };
    // A lone surrogate becomes U+FFFD, one unit too, so the offsets mapped back still index `units`.
    Some((String::from_utf16_lossy(units), grammar, settings))
}

fn kind_code(kind: SyntaxKind) -> u32 {
    match kind {
        SyntaxKind::Identifier => 0,
        SyntaxKind::Keyword => 1,
        SyntaxKind::String => 2,
        SyntaxKind::QuotedIdentifier => 3,
        SyntaxKind::Number => 4,
        SyntaxKind::Comment => 5,
        SyntaxKind::Operator => 6,
        SyntaxKind::Punctuation => 7,
    }
}

// Byte offsets never go back, so a whole token or statement list maps in one pass over the text.
pub(crate) struct Utf16Offsets<'a> {
    text: &'a str,
    byte: usize,
    units: usize,
}

impl<'a> Utf16Offsets<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            byte: 0,
            units: 0,
        }
    }

    pub(crate) fn at(&mut self, byte: usize) -> usize {
        let mut next = self.byte;
        for c in self.text.get(self.byte..).unwrap_or_default().chars() {
            if next >= byte {
                break;
            }
            self.units += c.len_utf16();
            next += c.len_utf8();
        }
        self.byte = next;
        self.units
    }
}
