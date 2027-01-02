use sqlparser::ast::DataType;
use sqlparser::keywords::Keyword;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, TokenWithSpan, Tokenizer, Whitespace};

use super::errors::TypeSyntaxError;
use super::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};
use super::{SqlGrammar, oracle_type};

/// A type the engine's own parser accepted, plus what the app needs to
/// know about its shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedType {
    pub text: String,
    pub shape: TypeShape,
}

/// What the parsed type is, reduced to the cases the app treats
/// differently. Everything else is `Named`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeShape {
    /// A plain named type, possibly with a length or precision.
    Named {
        unsigned: bool,
    },
    /// MySQL `tinyint(1)`, which is how it spells boolean. The width is
    /// a display width and not a storage size.
    TinyIntDisplayWidth {
        width: Option<u64>,
        unsigned: bool,
    },
    Enum {
        members: Vec<String>,
    },
    Set {
        members: Vec<String>,
    },
    Array,
    Custom,
}

/// The longest a type may be. A catalogue type is short; anything longer
/// is someone pasting a statement into the field.
pub const MAX_TYPE_LEN: usize = 512;

pub fn parse_type(grammar: SqlGrammar, text: &str, max_len: usize) -> Result<ValidatedType, TypeSyntaxError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(TypeSyntaxError::Empty);
    }
    if text.chars().count() > max_len {
        return Err(TypeSyntaxError::TooLong { max: max_len });
    }
    // A language that is not SQL has no column types to write.
    let Some(dialect) = grammar.parser_dialect() else {
        return Err(TypeSyntaxError::Invalid);
    };
    match raw_refusal(grammar, text) {
        Some(RawRefusal::Comment) => return Err(TypeSyntaxError::Comment),
        Some(RawRefusal::DoesNotEndCleanly) => return Err(TypeSyntaxError::DoesNotEndCleanly),
        None => {}
    }
    if grammar == SqlGrammar::Oracle {
        return oracle_type::parse(text).ok_or(TypeSyntaxError::Invalid);
    }

    let mut tokens = Tokenizer::new(dialect, text)
        .tokenize_with_location()
        .map_err(|_| TypeSyntaxError::Invalid)?;
    if grammar == SqlGrammar::ClickHouse {
        replace_datetime_time_zones(&mut tokens);
    }
    let mut parser = Parser::new(dialect)
        .with_recursion_limit(RECURSION_LIMIT)
        .with_tokens_with_locations(tokens);
    let parsed = parser.parse_data_type().map_err(|_| TypeSyntaxError::Invalid)?;
    // Without this, `INT; DROP TABLE x` parses as INT and the rest is
    // spliced into whatever DDL the caller builds.
    if parser.peek_token_ref().token != Token::EOF {
        return Err(TypeSyntaxError::Invalid);
    }
    Ok(ValidatedType {
        text: text.to_owned(),
        shape: shape_of(&parsed),
    })
}

pub(crate) const RECURSION_LIMIT: usize = 64;

// ClickHouse writes `DateTime('UTC')`, and the parser reads only a number
// there. A digit takes the zone's place, so the parser still reads the rest.
fn replace_datetime_time_zones(tokens: &mut [TokenWithSpan]) {
    let significant: Vec<usize> = (0..tokens.len())
        .filter(|&index| !matches!(tokens[index].token, Token::Whitespace(_)))
        .collect();
    for window in significant.windows(4) {
        let &[name, open, zone, close] = window else { continue };
        if matches!(&tokens[name].token, Token::Word(word) if word.keyword == Keyword::DATETIME)
            && tokens[open].token == Token::LParen
            && matches!(tokens[zone].token, Token::SingleQuotedString(_))
            && tokens[close].token == Token::RParen
        {
            tokens[zone].token = Token::Number("0".to_owned(), false);
        }
    }
}

/// Why a raw type or expression is refused before its own parser reads it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawRefusal {
    /// A comment, MySQL's `#` included, swallows every clause after it.
    Comment,
    /// The text runs on past where it should: a `;`, a directive, an
    /// unterminated string, or an unbalanced parenthesis.
    DoesNotEndCleanly,
}

/// A comment, MySQL's `#` included, swallows every clause after it.
/// Text the tokenizer refuses is left to the parser's message unless it
/// opens a comment, such as an unterminated `/*`.
pub(crate) fn raw_refusal(grammar: SqlGrammar, text: &str) -> Option<RawRefusal> {
    if grammar == SqlGrammar::StarRocks {
        return starrocks_raw_refusal(text);
    }
    // Oracle opens a `--` comment with no blank after it, which the sqlparser dialect misses, so read its comments
    // from the script tokens.
    if grammar == SqlGrammar::Oracle {
        let comment = ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar))
            .tokens(0..text.len())
            .any(|token| {
                let open = token.kind == ScriptTokenKind::Unterminated;
                matches!(token.kind, ScriptTokenKind::LineComment | ScriptTokenKind::BlockComment)
                    || (open && text.get(token.range).is_some_and(|text| text.starts_with("/*")))
            });
        return comment.then_some(RawRefusal::Comment);
    }
    let dialect = grammar.parser_dialect()?;
    let comment = match Tokenizer::new(dialect, text).tokenize_with_location() {
        Ok(tokens) => tokens.iter().any(is_sqlparser_comment),
        Err(_) => text.contains("--") || text.contains("/*"),
    };
    comment.then_some(RawRefusal::Comment)
}

fn is_sqlparser_comment(token: &TokenWithSpan) -> bool {
    matches!(
        token.token,
        Token::Whitespace(Whitespace::SingleLineComment { .. } | Whitespace::MultiLineComment(_))
    )
}

// A raw filter or type is one clean expression. sqlparser and the StarRocks lexer split some text differently, so
// read it both ways. A comment (the `#` its lexer does not open, the `--` with no blank the sqlparser dialect misses,
// or a block comment) is refused as a comment. A client directive such as `delimiter`, a `;`, a token that breaks off
// unterminated, or a parenthesis opened or closed out of order means the text does not end where it should.
fn starrocks_raw_refusal(text: &str) -> Option<RawRefusal> {
    let grammar = SqlGrammar::StarRocks;
    let sqlparser_comment = grammar.parser_dialect().is_some_and(|dialect| {
        Tokenizer::new(dialect, text)
            .tokenize_with_location()
            .is_ok_and(|tokens| tokens.iter().any(is_sqlparser_comment))
    });
    if sqlparser_comment {
        return Some(RawRefusal::Comment);
    }
    let classify = |plan: &ScriptPlan| -> Option<RawRefusal> {
        let mut depth: i64 = 0;
        for token in plan.tokens(0..text.len()) {
            match token.kind {
                ScriptTokenKind::LineComment | ScriptTokenKind::BlockComment => return Some(RawRefusal::Comment),
                ScriptTokenKind::Directive | ScriptTokenKind::Semicolon | ScriptTokenKind::Unterminated => {
                    return Some(RawRefusal::DoesNotEndCleanly);
                }
                ScriptTokenKind::OpenParen => depth += 1,
                ScriptTokenKind::CloseParen => {
                    depth -= 1;
                    if depth < 0 {
                        return Some(RawRefusal::DoesNotEndCleanly);
                    }
                }
                _ => {}
            }
        }
        (depth != 0).then_some(RawRefusal::DoesNotEndCleanly)
    };
    let readings: Vec<Option<RawRefusal>> = match ScriptPlan::server_readings(text, grammar) {
        Some(plans) => plans.map(|plan| classify(&plan)).collect(),
        None => vec![classify(&ScriptPlan::build(
            text,
            grammar,
            LexicalSettings::default_for(grammar),
        ))],
    };
    // A comment in any reading is the clearest reason; otherwise any reading that does not end cleanly.
    if readings.contains(&Some(RawRefusal::Comment)) {
        Some(RawRefusal::Comment)
    } else if readings.contains(&Some(RawRefusal::DoesNotEndCleanly)) {
        Some(RawRefusal::DoesNotEndCleanly)
    } else {
        None
    }
}

pub(crate) fn shape_of(parsed: &DataType) -> TypeShape {
    match parsed {
        DataType::TinyInt(width) => TypeShape::TinyIntDisplayWidth {
            width: *width,
            unsigned: false,
        },
        DataType::TinyIntUnsigned(width) => TypeShape::TinyIntDisplayWidth {
            width: *width,
            unsigned: true,
        },
        DataType::IntUnsigned(_)
        | DataType::BigIntUnsigned(_)
        | DataType::SmallIntUnsigned(_)
        | DataType::MediumIntUnsigned(_)
        | DataType::Int2Unsigned(_)
        | DataType::Int4Unsigned(_)
        | DataType::Int8Unsigned(_)
        | DataType::IntegerUnsigned(_)
        | DataType::DecimalUnsigned(_)
        | DataType::DecUnsigned(_)
        | DataType::FloatUnsigned(_)
        | DataType::DoubleUnsigned(_)
        | DataType::DoublePrecisionUnsigned
        | DataType::RealUnsigned
        | DataType::Unsigned
        | DataType::UnsignedInteger
        | DataType::UInt8
        | DataType::UInt16
        | DataType::UInt32
        | DataType::UInt64
        | DataType::UInt128
        | DataType::UInt256 => TypeShape::Named { unsigned: true },
        DataType::Enum(members, _) => TypeShape::Enum {
            members: members.iter().map(enum_member_name).collect(),
        },
        DataType::Set(members) => TypeShape::Set {
            members: members.clone(),
        },
        DataType::Array(_) => TypeShape::Array,
        DataType::Custom(_, _) => TypeShape::Custom,
        _ => TypeShape::Named { unsigned: false },
    }
}

fn enum_member_name(member: &sqlparser::ast::EnumMember) -> String {
    match member {
        sqlparser::ast::EnumMember::Name(name) => name.clone(),
        sqlparser::ast::EnumMember::NamedValue(name, _) => name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(grammar: SqlGrammar, text: &str) -> Result<ValidatedType, TypeSyntaxError> {
        parse_type(grammar, text, MAX_TYPE_LEN)
    }

    #[test]
    fn parse_type_accepts_engine_spellings() {
        let cases = [
            (SqlGrammar::PostgreSql, "varchar(255)"),
            (SqlGrammar::PostgreSql, "numeric(10, 2)"),
            (SqlGrammar::PostgreSql, "integer[]"),
            (SqlGrammar::PostgreSql, "timestamp with time zone"),
            (SqlGrammar::MySql, "enum('a','b')"),
            (SqlGrammar::MySql, "int(10) unsigned"),
            (SqlGrammar::Sqlite, "DECIMAL(10,2)"),
            (SqlGrammar::MsSql, "nvarchar(max)"),
            (SqlGrammar::ClickHouse, "Nullable(Int64)"),
            (SqlGrammar::ClickHouse, "DateTime64(3, 'UTC')"),
            (SqlGrammar::ClickHouse, "DateTime('UTC')"),
            (SqlGrammar::ClickHouse, "DateTime ( 'UTC' )"),
            (SqlGrammar::ClickHouse, "Nullable(DateTime('UTC'))"),
            (SqlGrammar::ClickHouse, "Array(DateTime('Europe/Berlin'))"),
        ];

        for (grammar, text) in cases {
            let parsed = parse(grammar, text).unwrap_or_else(|error| panic!("{grammar:?} {text}: {error}"));
            assert_eq!(parsed.text, text);
        }
    }

    #[test]
    fn parse_type_reports_unsigned_and_arrays() {
        assert_eq!(
            parse(SqlGrammar::MySql, "int(10) unsigned").expect("unsigned").shape,
            TypeShape::Named { unsigned: true }
        );
        assert_eq!(
            parse(SqlGrammar::PostgreSql, "integer[]").expect("array").shape,
            TypeShape::Array
        );
        assert_eq!(
            parse(SqlGrammar::MySql, "tinyint(1)").expect("tinyint").shape,
            TypeShape::TinyIntDisplayWidth {
                width: Some(1),
                unsigned: false
            }
        );
    }

    #[test]
    fn parse_type_keeps_enum_and_set_members() {
        let parsed = parse(SqlGrammar::MySql, "enum('a','b')").expect("enum");
        assert_eq!(
            parsed.shape,
            TypeShape::Enum {
                members: vec!["a".to_owned(), "b".to_owned()]
            }
        );

        let parsed = parse(SqlGrammar::MySql, "set('x','y')").expect("set");
        assert_eq!(
            parsed.shape,
            TypeShape::Set {
                members: vec!["x".to_owned(), "y".to_owned()]
            }
        );
    }

    #[test]
    fn mysql_enum_members_with_quote_and_backslash() {
        let parsed = parse(SqlGrammar::MySql, r"enum('it''s','a\b')").expect("enum");

        let TypeShape::Enum { members } = parsed.shape else {
            panic!("expected an enum");
        };
        assert_eq!(members.len(), 2);
        assert!(members[0].contains("it"), "{members:?}");
    }

    #[test]
    fn oracle_types_oracle_declares() {
        for text in [
            "VARCHAR2(10 CHAR)",
            "varchar2(10 byte)",
            "NVARCHAR2(5)",
            "CHAR",
            "NATIONAL CHARACTER VARYING(5)",
            "CHARACTER VARYING(10)",
            "NUMBER",
            "NUMBER(*)",
            "NUMBER(*,2)",
            "NUMBER(5,-2)",
            "FLOAT(126)",
            "DOUBLE PRECISION",
            "RAW(16)",
            "LONG",
            "LONG RAW",
            "TIMESTAMP",
            "TIMESTAMP(6) WITH TIME ZONE",
            "TIMESTAMP(6) WITH LOCAL TIME ZONE",
            "INTERVAL DAY(2) TO SECOND(6)",
            "INTERVAL DAY TO SECOND",
            "INTERVAL YEAR(2) TO MONTH",
            "UROWID(100)",
            "JSON(OBJECT, ARRAY)",
            "JSON(ARRAY(NUMBER, 5))",
            "VECTOR(3, FLOAT32)",
            "VECTOR(*, *, SPARSE)",
        ] {
            let parsed = parse(SqlGrammar::Oracle, text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(parsed.shape, TypeShape::Named { unsigned: false }, "{text}");
            assert_eq!(parsed.text, text);
        }
        for text in [
            "\"SHOP\".\"POINT\"",
            "shop.point",
            "\"DATE\"",
            "REF point",
            "REF \"SHOP\".\"POINT\"",
            "SDO_GEOMETRY",
            "MDSYS.SDO_GEOMETRY",
            "XMLTYPE",
        ] {
            let parsed = parse(SqlGrammar::Oracle, text).unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(parsed.shape, TypeShape::Custom, "{text}");
        }
    }

    #[test]
    fn an_oracle_type_holds_no_other_clause() {
        for text in [
            "NUMBER; DROP TABLE x",
            "NUMBER\n/\nDROP TABLE x",
            "NUMBER)",
            "NUMBER(5",
            "NUMBER(5))",
            "NUMBER(5) (6)",
            "NUMBER('5')",
            "NUMBER(5); ",
            "NUMBER DEFAULT 1",
            "NUMBER NOT NULL",
            "NUMBER, b NUMBER",
            "NUMBER\u{ff09} TABLESPACE x",
            "VARCHAR2(10) COLLATE BINARY_CI",
            "INTERVAL DAY",
            "TIMESTAMP WITH ZONE",
            "TIMESTAMP WITHOUT TIME ZONE",
            "DATE.x.y",
            "shop.",
            ".point",
            "REF",
            "SELECT",
            "'NUMBER'",
            "5",
            "t.a%TYPE",
        ] {
            assert_eq!(parse(SqlGrammar::Oracle, text), Err(TypeSyntaxError::Invalid), "{text}");
        }
        for text in ["NUMBER -- x", "NUMBER /* x */", "NUMBER /* x", "NUMBER\u{ff0d}- x"] {
            assert_eq!(parse(SqlGrammar::Oracle, text), Err(TypeSyntaxError::Comment), "{text}");
        }
    }

    #[test]
    fn parse_type_rejects_trailing_tokens() {
        for text in ["INT; DROP TABLE x", "int)"] {
            let error = parse(SqlGrammar::PostgreSql, text).expect_err(text);
            assert_eq!(error, TypeSyntaxError::Invalid, "{text}");
        }
    }

    #[test]
    fn a_clickhouse_datetime_time_zone_holds_no_other_clause() {
        for text in [
            "DateTime('UTC'); DROP TABLE x",
            "DateTime('UTC') DEFAULT now()",
            "DateTime('UTC'",
            "DateTime('UTC', 'x')",
            "DateTime('UTC')(3)",
            "DateTime('UTC')('UTC')",
            "DateTime(x)",
        ] {
            assert_eq!(
                parse(SqlGrammar::ClickHouse, text),
                Err(TypeSyntaxError::Invalid),
                "{text}"
            );
        }
    }

    #[test]
    fn only_clickhouse_takes_a_datetime_time_zone() {
        assert_eq!(
            parse(SqlGrammar::MySql, "DATETIME('UTC')"),
            Err(TypeSyntaxError::Invalid)
        );
    }

    #[test]
    fn parse_type_rejects_comments() {
        for text in ["int -- x", "int /* x */"] {
            let error = parse(SqlGrammar::PostgreSql, text).expect_err(text);
            assert_eq!(error, TypeSyntaxError::Comment, "{text}");
        }
    }

    #[test]
    fn parse_type_rejects_a_mysql_hash_comment() {
        assert_eq!(parse(SqlGrammar::MySql, "int # x"), Err(TypeSyntaxError::Comment));
    }

    #[test]
    fn parse_rejects_empty_and_over_length() {
        assert_eq!(parse(SqlGrammar::PostgreSql, "   "), Err(TypeSyntaxError::Empty));
        assert_eq!(
            parse_type(SqlGrammar::PostgreSql, "varchar(255)", 4),
            Err(TypeSyntaxError::TooLong { max: 4 })
        );
    }
}
