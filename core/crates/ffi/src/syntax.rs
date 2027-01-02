use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_core::sql_syntax::{SqlGrammar, SyntaxKind, syntax_tokens};

use crate::window_abi::{TpStatementSpan, TpSyntaxToken};

// Indexed by the grammar codes of `tablepro_syntax_tokens`, in `SqlGrammar`'s declaration order.
// Etcd keeps its slot though no driver links it yet, so the codes past it stay put.
const GRAMMARS: [SqlGrammar; 24] = [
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
    SqlGrammar::CockroachDb,
    SqlGrammar::KingbaseEs,
    SqlGrammar::Trino,
    SqlGrammar::Snowflake,
    SqlGrammar::BigQuery,
    SqlGrammar::Hana,
    SqlGrammar::CloudflareR2Sql,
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
    CockroachDb,
    KingbaseEs,
    Trino,
    Snowflake,
    BigQuery,
    Hana,
    CloudflareR2Sql,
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
            SqlGrammarTag::CockroachDb => Self::CockroachDb,
            SqlGrammarTag::KingbaseEs => Self::KingbaseEs,
            SqlGrammarTag::Trino => Self::Trino,
            SqlGrammarTag::Snowflake => Self::Snowflake,
            SqlGrammarTag::BigQuery => Self::BigQuery,
            SqlGrammarTag::Hana => Self::Hana,
            SqlGrammarTag::CloudflareR2Sql => Self::CloudflareR2Sql,
        }
    }
}

impl From<SqlGrammar> for SqlGrammarTag {
    fn from(grammar: SqlGrammar) -> Self {
        match grammar {
            SqlGrammar::PostgreSql => Self::PostgreSql,
            SqlGrammar::MySql => Self::MySql,
            SqlGrammar::Sqlite => Self::Sqlite,
            SqlGrammar::MsSql => Self::MsSql,
            SqlGrammar::ClickHouse => Self::ClickHouse,
            SqlGrammar::DuckDb => Self::DuckDb,
            SqlGrammar::Cql => Self::Cql,
            SqlGrammar::Oracle => Self::Oracle,
            SqlGrammar::Redis => Self::Redis,
            SqlGrammar::Mongo => Self::Mongo,
            SqlGrammar::Surreal => Self::Surreal,
            SqlGrammar::Cypher => Self::Cypher,
            SqlGrammar::Etcd => Self::Etcd,
            SqlGrammar::Elasticsearch => Self::Elasticsearch,
            SqlGrammar::Influx => Self::Influx,
            SqlGrammar::Typesense => Self::Typesense,
            SqlGrammar::StarRocks => Self::StarRocks,
            SqlGrammar::CockroachDb => Self::CockroachDb,
            SqlGrammar::KingbaseEs => Self::KingbaseEs,
            SqlGrammar::Trino => Self::Trino,
            SqlGrammar::Snowflake => Self::Snowflake,
            SqlGrammar::BigQuery => Self::BigQuery,
            SqlGrammar::Hana => Self::Hana,
            SqlGrammar::CloudflareR2Sql => Self::CloudflareR2Sql,
        }
    }
}

// Whether the formatter and the SQL commands take a text of this grammar.
#[uniffi::export]
pub fn is_sql_grammar(grammar: SqlGrammarTag) -> bool {
    SqlGrammar::from(grammar).is_sql()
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

#[cfg(test)]
mod tests {
    use tablepro_core::SafeModeLevel;

    use super::*;
    use crate::{script, statement_at};

    #[test]
    fn a_grammars_code_is_its_tags_place() {
        for (code, grammar) in GRAMMARS.into_iter().enumerate() {
            let tag = SqlGrammarTag::from(grammar);
            assert_eq!(SqlGrammar::from(tag), grammar);
            assert_eq!(tag as usize, code, "{grammar:?}");
        }
    }

    #[test]
    fn the_editor_the_caret_and_safe_mode_split_a_text_alike() {
        let body = "CREATE FUNCTION f() RETURNS int AS $$ BEGIN x := 1; RETURN x; END; $$ LANGUAGE plpgsql;\nSELECT 2";
        let hash = "SELECT 1 # one; two\n;SELECT 2";
        let dashes = "SELECT 1 --1; SELECT 2\n;SELECT 3";
        // Run All sends a text whole where the mysql client can't tell its statements apart, as at a `#` that opens no comment.
        for (grammar, sql, count, goes_whole) in [
            (SqlGrammar::KingbaseEs, body, 2, false),
            (SqlGrammar::StarRocks, hash, 3, true),
            (SqlGrammar::MySql, hash, 2, false),
            (SqlGrammar::StarRocks, dashes, 2, false),
            (SqlGrammar::MySql, dashes, 3, false),
        ] {
            let units: Vec<u16> = sql.encode_utf16().collect();
            let mut spans = vec![TpStatementSpan { start: 0, end: 0 }; 8];
            let code = SqlGrammarTag::from(grammar) as u32;
            let found = statements(code, 2, &units, &mut spans).expect("a grammar the core knows");
            let editor: Vec<(u32, u32)> = spans[..found].iter().map(|span| (span.start, span.end)).collect();

            let caret: Vec<(u32, u32)> = editor
                .iter()
                .filter_map(|(start, _)| statement_at::statement_at(sql, *start, grammar))
                .map(|span| (span.start, span.end))
                .collect();
            // A batch leaves out the comments at a statement's edges, so only the starts compare.
            let gate: Vec<u32> = script::plan(sql, grammar, SafeModeLevel::Silent)
                .batches
                .iter()
                .map(|batch| batch.start)
                .collect();
            let sent: Vec<u32> = if goes_whole {
                vec![0]
            } else {
                editor.iter().map(|(start, _)| *start).collect()
            };

            assert_eq!(found, count, "{grammar:?}");
            assert_eq!(caret, editor, "{grammar:?}");
            assert_eq!(gate, sent, "{grammar:?}");
        }
    }
}
