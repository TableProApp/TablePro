use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::script::BatchErrorPolicy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boundary {
    Semicolon,
    DelimiterDirectives,
    GoBatch,
    // A `;`, and a line that holds only `/`, as SQL*Plus reads a script.
    SlashLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompoundRule {
    None,
    RoutineBody,
    TriggerBody,
    /// CQL's `BEGIN [UNLOGGED | COUNTER] BATCH ... APPLY BATCH`, whose
    /// statements cqlsh sends as one.
    Batch,
    PlSql,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackslashPolicy {
    Never,
    Always,
    WhenEnabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuoteKind {
    StringLiteral,
    QuotedIdentifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuoteRule {
    pub kind: QuoteKind,
    pub backslash: BackslashPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BracketIdentifier {
    None,
    NoDoubling,
    Doubling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HashComment {
    None,
    Always,
    SpaceOrBang,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DollarQuote {
    None,
    Tagged,
    Heredoc,
    /// `$$ ... $$` with no tag, as CQL takes a function body.
    Untagged,
}

// Where a number with letters straight after it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumberEnd {
    // The letters stay part of the token.
    AfterLetters,
    // T-SQL ends a constant where its digits end, so `1DELETE` is a number and a keyword.
    TSql,
    // Oracle takes one `f` or `d` with the digits, so `1dor 2=2` is `1d` and `or`.
    TypeSuffix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScriptSyntax {
    pub single_quote: QuoteRule,
    pub double_quote: QuoteRule,
    pub backtick: Option<QuoteRule>,
    pub bracket_identifier: BracketIdentifier,
    pub escape_string_prefix: bool,
    /// A string after a line break carries on an `E'...'` string with its
    /// backslash escapes, as PostgreSQL's `quotecontinue` rule reads it.
    pub escape_string_continues: bool,
    pub dash_comment_needs_space: bool,
    /// A line comment ends at a carriage return as well as a line feed,
    /// as PostgreSQL's scanner and SQL Server read it. Elsewhere only a
    /// line feed ends it.
    pub line_comment_ends_at_cr: bool,
    pub hash_comment: HashComment,
    pub slash_slash_comment: bool,
    pub nested_block_comments: bool,
    /// MySQL and MariaDB run what `/*!` and `/*M!` comments hold.
    pub executable_comments: bool,
    pub dollar_quote: DollarQuote,
    /// An underscore between two digits is part of a number, as in
    /// `1_000.5e1_0`: PostgreSQL 16, SQLite 3.46 and ClickHouse read it
    /// so. MySQL reads `1_0e` as a name.
    pub digit_separators: bool,
    /// A parameter is named as a Tcl variable is, so after `$`, `@`, `:`
    /// or `#` the name can hold `::` and end in `(…)`, which runs to the
    /// next `)` whatever it holds: SQLite's `$space::name(index)`.
    pub tcl_parameters: bool,
    /// A UTF-8 byte-order mark where a token starts is a space, as
    /// SQLite's `sqlite3GetToken` reads it. Inside a name it stays a name
    /// character, there as elsewhere.
    pub byte_order_mark_is_space: bool,
    /// DuckDB turns its non-ASCII spaces into spaces before it lexes, where
    /// its own reading of quotes is outside one (`unicode_spaces`). The
    /// driver sends each statement alone, from its first code token, and
    /// DuckDB reads each text it gets afresh, so the reading starts again
    /// there.
    pub blanks_unicode_spaces: bool,
    pub number_end: NumberEnd,
    // T-SQL keeps a non-ASCII character that is no letter, digit, blank or control out of every name: `AND£1`.
    pub non_ascii_signs_end_words: bool,
    // ClickHouse reads `‘…’` as a string and `“…”` as a name, each to the first closer of its pair, with no escape.
    pub unicode_quotes: bool,
    // ClickHouse's word is ASCII letters, digits, `_` and `$`, and a number glues no `$`. Any other character outside
    // ASCII is a space it skips, its U+2212 minus, or an error that fails the query.
    pub ascii_words: bool,
    // MySQL reads a run of digits glued to a name character as a name, `2fa_enabled`, unless it is a number such as
    // `1e5`, `0x1F` or `0b11`; after `name.` digits are a name too.
    pub digit_led_names: bool,
    // MySQL reads `@` and what follows it as one user variable or host name, over ASCII letters, digits, `.`, `_` and `$`
    // (`MY_LEX_HOSTNAME` in `sql/sql_lex.cc`), so `@u.2` is one name and its dot qualifies nothing.
    pub user_variables: bool,
    // Oracle quotes a string as `q'[it's]'`, up to the bracket's partner or the same character, and a quote.
    pub alternative_quotes: bool,
    // Oracle's SQL reads U+0000 and U+3000 as spaces, and `（`, `）`, `－-` and `／*` as `(`, `)`, `--` and `/*`.
    // Measured on 23ai.
    pub oracle_wide_forms: bool,
    pub word_start_extra: &'static [u8],
    pub word_part_extra: &'static [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScriptRules {
    pub boundary: Boundary,
    pub compound: CompoundRule,
    pub parens_hold_semicolons: bool,
    pub batch_error: BatchErrorPolicy,
    pub syntax: ScriptSyntax,
    pub either: Either,
}

// The facts the servers behind one grammar disagree on. Nothing tells them apart before the text is sent, so a gate
// reads it both ways; the editor splits it as `syntax` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Either {
    pub line_comment_ends_at_cr: bool,
}

impl Either {
    const NOTHING: Either = Either {
        line_comment_ends_at_cr: false,
    };
}

impl ScriptRules {
    // These rules first, then each other way a server may read `text`.
    pub fn every_way(&self, text: &str) -> Vec<ScriptRules> {
        let mut ways = vec![*self];
        if self.either.line_comment_ends_at_cr && holds_lone_carriage_return(text) {
            let ends_at_cr = !self.syntax.line_comment_ends_at_cr;
            ways.extend(ways.clone().into_iter().map(|mut rules| {
                rules.syntax.line_comment_ends_at_cr = ends_at_cr;
                rules
            }));
        }
        ways
    }
}

// Before a line feed, a carriage return ends a line comment no earlier than the line does.
fn holds_lone_carriage_return(text: &str) -> bool {
    text.as_bytes()
        .windows(2)
        .any(|pair| pair[0] == b'\r' && pair[1] != b'\n')
}

const fn quote(kind: QuoteKind, backslash: BackslashPolicy) -> QuoteRule {
    QuoteRule { kind, backslash }
}

const POSTGRESQL: ScriptRules = ScriptRules {
    boundary: Boundary::Semicolon,
    compound: CompoundRule::RoutineBody,
    parens_hold_semicolons: true,
    batch_error: BatchErrorPolicy::StopScript,
    syntax: ScriptSyntax {
        single_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::WhenEnabled),
        double_quote: quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never),
        backtick: None,
        bracket_identifier: BracketIdentifier::None,
        escape_string_prefix: true,
        escape_string_continues: true,
        dash_comment_needs_space: false,
        line_comment_ends_at_cr: true,
        hash_comment: HashComment::None,
        slash_slash_comment: false,
        nested_block_comments: true,
        executable_comments: false,
        dollar_quote: DollarQuote::Tagged,
        digit_separators: true,
        tcl_parameters: false,
        byte_order_mark_is_space: false,
        blanks_unicode_spaces: false,
        number_end: NumberEnd::AfterLetters,
        non_ascii_signs_end_words: false,
        unicode_quotes: false,
        ascii_words: false,
        digit_led_names: false,
        user_variables: false,
        alternative_quotes: false,
        oracle_wide_forms: false,
        word_start_extra: b"",
        word_part_extra: b"$",
    },
    either: Either::NOTHING,
};

const MYSQL: ScriptRules = ScriptRules {
    boundary: Boundary::DelimiterDirectives,
    compound: CompoundRule::None,
    parens_hold_semicolons: false,
    batch_error: BatchErrorPolicy::StopScript,
    syntax: ScriptSyntax {
        single_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::WhenEnabled),
        double_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::WhenEnabled),
        backtick: Some(quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never)),
        bracket_identifier: BracketIdentifier::None,
        escape_string_prefix: false,
        escape_string_continues: false,
        dash_comment_needs_space: true,
        line_comment_ends_at_cr: false,
        hash_comment: HashComment::Always,
        slash_slash_comment: false,
        nested_block_comments: false,
        executable_comments: true,
        dollar_quote: DollarQuote::None,
        digit_separators: false,
        tcl_parameters: false,
        byte_order_mark_is_space: false,
        blanks_unicode_spaces: false,
        number_end: NumberEnd::AfterLetters,
        non_ascii_signs_end_words: false,
        unicode_quotes: false,
        ascii_words: false,
        digit_led_names: true,
        user_variables: true,
        alternative_quotes: false,
        oracle_wide_forms: false,
        word_start_extra: b"$",
        word_part_extra: b"$",
    },
    // MySQL and MariaDB end a line comment at a line feed only, OceanBase at a carriage return too. Measured on 8.4,
    // 11.8 and OceanBase 4.3.5.
    either: Either {
        line_comment_ends_at_cr: true,
    },
};

// MySQL wire, but it reads comments as StarRocks does: `--` opens a comment with no blank after it, `#`
// opens none, a line comment ends at a lone carriage return too, and `/*! */` is a plain comment it never runs.
const STARROCKS: ScriptRules = ScriptRules {
    syntax: ScriptSyntax {
        dash_comment_needs_space: false,
        line_comment_ends_at_cr: true,
        hash_comment: HashComment::None,
        executable_comments: false,
        ..MYSQL.syntax
    },
    ..MYSQL
};

const SQLITE: ScriptRules = ScriptRules {
    boundary: Boundary::Semicolon,
    compound: CompoundRule::TriggerBody,
    parens_hold_semicolons: false,
    batch_error: BatchErrorPolicy::StopScript,
    syntax: ScriptSyntax {
        single_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::Never),
        double_quote: quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never),
        backtick: Some(quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never)),
        bracket_identifier: BracketIdentifier::NoDoubling,
        escape_string_prefix: false,
        escape_string_continues: false,
        dash_comment_needs_space: false,
        line_comment_ends_at_cr: false,
        hash_comment: HashComment::None,
        slash_slash_comment: false,
        nested_block_comments: false,
        executable_comments: false,
        dollar_quote: DollarQuote::None,
        digit_separators: true,
        tcl_parameters: true,
        byte_order_mark_is_space: true,
        blanks_unicode_spaces: false,
        number_end: NumberEnd::AfterLetters,
        non_ascii_signs_end_words: false,
        unicode_quotes: false,
        ascii_words: false,
        digit_led_names: false,
        user_variables: false,
        alternative_quotes: false,
        oracle_wide_forms: false,
        word_start_extra: b"$",
        word_part_extra: b"$",
    },
    either: Either::NOTHING,
};

const MSSQL: ScriptRules = ScriptRules {
    boundary: Boundary::GoBatch,
    compound: CompoundRule::None,
    parens_hold_semicolons: false,
    batch_error: BatchErrorPolicy::ContinueNextBatch,
    syntax: ScriptSyntax {
        single_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::Never),
        double_quote: quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never),
        backtick: None,
        bracket_identifier: BracketIdentifier::Doubling,
        escape_string_prefix: false,
        escape_string_continues: false,
        dash_comment_needs_space: false,
        line_comment_ends_at_cr: true,
        hash_comment: HashComment::None,
        slash_slash_comment: false,
        nested_block_comments: true,
        executable_comments: false,
        dollar_quote: DollarQuote::None,
        digit_separators: false,
        tcl_parameters: false,
        byte_order_mark_is_space: false,
        blanks_unicode_spaces: false,
        number_end: NumberEnd::TSql,
        non_ascii_signs_end_words: true,
        unicode_quotes: false,
        ascii_words: false,
        digit_led_names: false,
        user_variables: false,
        alternative_quotes: false,
        oracle_wide_forms: false,
        word_start_extra: b"@#",
        word_part_extra: b"@#$",
    },
    either: Either::NOTHING,
};

const CLICKHOUSE: ScriptRules = ScriptRules {
    boundary: Boundary::Semicolon,
    compound: CompoundRule::None,
    parens_hold_semicolons: false,
    batch_error: BatchErrorPolicy::StopScript,
    syntax: ScriptSyntax {
        single_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::Always),
        double_quote: quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Always),
        backtick: Some(quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Always)),
        bracket_identifier: BracketIdentifier::None,
        escape_string_prefix: false,
        escape_string_continues: false,
        dash_comment_needs_space: false,
        line_comment_ends_at_cr: false,
        hash_comment: HashComment::SpaceOrBang,
        slash_slash_comment: true,
        nested_block_comments: true,
        executable_comments: false,
        dollar_quote: DollarQuote::Heredoc,
        digit_separators: true,
        tcl_parameters: false,
        byte_order_mark_is_space: false,
        blanks_unicode_spaces: false,
        number_end: NumberEnd::AfterLetters,
        non_ascii_signs_end_words: false,
        unicode_quotes: true,
        ascii_words: true,
        digit_led_names: false,
        user_variables: false,
        alternative_quotes: false,
        oracle_wide_forms: false,
        word_start_extra: b"$",
        word_part_extra: b"$",
    },
    either: Either::NOTHING,
};

const CQL: ScriptRules = ScriptRules {
    boundary: Boundary::Semicolon,
    compound: CompoundRule::Batch,
    parens_hold_semicolons: false,
    batch_error: BatchErrorPolicy::StopScript,
    syntax: ScriptSyntax {
        single_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::Never),
        double_quote: quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never),
        backtick: None,
        bracket_identifier: BracketIdentifier::None,
        escape_string_prefix: false,
        escape_string_continues: false,
        dash_comment_needs_space: false,
        line_comment_ends_at_cr: true,
        hash_comment: HashComment::None,
        slash_slash_comment: true,
        nested_block_comments: false,
        executable_comments: false,
        dollar_quote: DollarQuote::Untagged,
        digit_separators: false,
        tcl_parameters: false,
        byte_order_mark_is_space: false,
        blanks_unicode_spaces: false,
        number_end: NumberEnd::AfterLetters,
        non_ascii_signs_end_words: false,
        unicode_quotes: false,
        ascii_words: false,
        digit_led_names: false,
        user_variables: false,
        alternative_quotes: false,
        oracle_wide_forms: false,
        word_start_extra: b"",
        word_part_extra: b"",
    },
    either: Either::NOTHING,
};

// DuckDB 2.0 keeps these controls inside a name; U+0000 ends the text it reads as a C string.
const DUCKDB_NAME_CONTROLS: &[u8] =
    b"\x01\x02\x03\x04\x05\x06\x07\x08\x0e\x0f\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1a\x1b\x1c\x1d\x1e\x1f\x7f";
const DUCKDB_NAME_PARTS: &[u8] =
    b"$\x01\x02\x03\x04\x05\x06\x07\x08\x0e\x0f\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1a\x1b\x1c\x1d\x1e\x1f\x7f";

/// DuckDB 2.0's PEG tokenizer: a string escapes only with an `E` prefix
/// and ends at its quote, with no continuation on the next line; block
/// comments nest, `$tag$` quotes, and a backtick quotes a name as `"` does.
/// A byte from 0x80 up is a name byte, except a space its pass blanks.
const DUCKDB: ScriptRules = ScriptRules {
    boundary: Boundary::Semicolon,
    compound: CompoundRule::None,
    parens_hold_semicolons: false,
    batch_error: BatchErrorPolicy::StopScript,
    syntax: ScriptSyntax {
        single_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::Never),
        double_quote: quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never),
        backtick: Some(quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never)),
        bracket_identifier: BracketIdentifier::None,
        escape_string_prefix: true,
        escape_string_continues: false,
        dash_comment_needs_space: false,
        line_comment_ends_at_cr: true,
        hash_comment: HashComment::None,
        slash_slash_comment: false,
        nested_block_comments: true,
        executable_comments: false,
        dollar_quote: DollarQuote::Tagged,
        digit_separators: true,
        tcl_parameters: false,
        byte_order_mark_is_space: false,
        blanks_unicode_spaces: true,
        number_end: NumberEnd::AfterLetters,
        non_ascii_signs_end_words: false,
        unicode_quotes: false,
        ascii_words: false,
        digit_led_names: false,
        user_variables: false,
        alternative_quotes: false,
        oracle_wide_forms: false,
        word_start_extra: DUCKDB_NAME_CONTROLS,
        word_part_extra: DUCKDB_NAME_PARTS,
    },
    either: Either::NOTHING,
};

const ORACLE: ScriptRules = ScriptRules {
    boundary: Boundary::SlashLine,
    compound: CompoundRule::PlSql,
    parens_hold_semicolons: false,
    batch_error: BatchErrorPolicy::StopScript,
    syntax: ScriptSyntax {
        single_quote: quote(QuoteKind::StringLiteral, BackslashPolicy::Never),
        double_quote: quote(QuoteKind::QuotedIdentifier, BackslashPolicy::Never),
        backtick: None,
        bracket_identifier: BracketIdentifier::None,
        escape_string_prefix: false,
        escape_string_continues: false,
        dash_comment_needs_space: false,
        line_comment_ends_at_cr: false,
        hash_comment: HashComment::None,
        slash_slash_comment: false,
        nested_block_comments: false,
        executable_comments: false,
        dollar_quote: DollarQuote::None,
        digit_separators: false,
        tcl_parameters: false,
        byte_order_mark_is_space: false,
        blanks_unicode_spaces: false,
        number_end: NumberEnd::TypeSuffix,
        non_ascii_signs_end_words: true,
        unicode_quotes: false,
        ascii_words: false,
        digit_led_names: false,
        user_variables: false,
        alternative_quotes: true,
        oracle_wide_forms: true,
        // `$IF`, `$END` and `$$PLSQL_UNIT` are PL/SQL's compile-time words.
        word_start_extra: b"$",
        word_part_extra: b"$#",
    },
    either: Either::NOTHING,
};

/// `None` for an engine whose language is not SQL.
pub(crate) fn rules_for(grammar: SqlGrammar) -> Option<&'static ScriptRules> {
    match grammar {
        SqlGrammar::PostgreSql => Some(&POSTGRESQL),
        SqlGrammar::MySql => Some(&MYSQL),
        SqlGrammar::StarRocks => Some(&STARROCKS),
        SqlGrammar::Sqlite => Some(&SQLITE),
        SqlGrammar::MsSql => Some(&MSSQL),
        SqlGrammar::ClickHouse => Some(&CLICKHOUSE),
        SqlGrammar::DuckDb => Some(&DUCKDB),
        SqlGrammar::Cql => Some(&CQL),
        SqlGrammar::Oracle => Some(&ORACLE),
        SqlGrammar::Redis
        | SqlGrammar::Mongo
        | SqlGrammar::Surreal
        | SqlGrammar::Cypher
        | SqlGrammar::Etcd
        | SqlGrammar::Elasticsearch
        | SqlGrammar::Influx
        | SqlGrammar::Typesense => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starrocks_differs_from_mysql_only_in_how_it_reads_comments() {
        let sr = rules_for(SqlGrammar::StarRocks).expect("starrocks rules");
        let my = rules_for(SqlGrammar::MySql).expect("mysql rules");
        assert!(!sr.syntax.dash_comment_needs_space);
        assert!(sr.syntax.line_comment_ends_at_cr);
        assert_eq!(sr.syntax.hash_comment, HashComment::None);
        assert!(!sr.syntax.executable_comments);
        let carried = ScriptRules {
            syntax: ScriptSyntax {
                dash_comment_needs_space: my.syntax.dash_comment_needs_space,
                line_comment_ends_at_cr: my.syntax.line_comment_ends_at_cr,
                hash_comment: my.syntax.hash_comment,
                executable_comments: my.syntax.executable_comments,
                ..sr.syntax
            },
            ..*sr
        };
        assert_eq!(&carried, my);
    }
}
