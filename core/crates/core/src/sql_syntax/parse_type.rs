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
    if contains_comment(grammar, text) {
        return Err(TypeSyntaxError::Comment);
    }
    if grammar == SqlGrammar::Oracle {
        return oracle_type::parse(text).ok_or(TypeSyntaxError::Invalid);
    }

    let mut tokens = Tokenizer::new(dialect, text)
        .tokenize_with_location()
        .map_err(|_| TypeSyntaxError::Invalid)?;
    if grammar == SqlGrammar::ClickHouse {
        drop_datetime_time_zones(&mut tokens);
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

/// ClickHouse writes `DateTime('UTC')`, but the parser reads only a number
/// in `DateTime`'s brackets. The time zone doesn't change the type's shape,
/// so it's left out of what the parser sees; the text we keep is unchanged.
fn drop_datetime_time_zones(tokens: &mut Vec<TokenWithSpan>) {
    let mut i = 0;
    while i < tokens.len() {
        if matches!(&tokens[i].token, Token::Word(word) if word.keyword == Keyword::DATETIME)
            && let Some(close) = time_zone_group_end(tokens, i + 1)
        {
            tokens.drain(i + 1..=close);
        }
        i += 1;
    }
}

/// The index of the `)` when `( 'zone' )` starts at `from`, whitespace
/// allowed between the three tokens.
fn time_zone_group_end(tokens: &[TokenWithSpan], from: usize) -> Option<usize> {
    let mut significant = tokens
        .iter()
        .enumerate()
        .skip(from)
        .filter(|(_, token)| !matches!(token.token, Token::Whitespace(_)));
    let (_, open) = significant.next()?;
    let (_, zone) = significant.next()?;
    let (close, end) = significant.next()?;
    let shape = matches!(open.token, Token::LParen)
        && matches!(zone.token, Token::SingleQuotedString(_))
        && matches!(end.token, Token::RParen);
    shape.then_some(close)
}

/// A comment, MySQL's `#` included, swallows every clause after it.
/// Text the tokenizer refuses is left to the parser's message unless it
/// opens a comment, such as an unterminated `/*`.
pub(crate) fn contains_comment(grammar: SqlGrammar, text: &str) -> bool {
    if grammar == SqlGrammar::Oracle {
        return ScriptPlan::build(text, grammar, LexicalSettings::default_for(grammar))
            .tokens(0..text.len())
            .any(|token| {
                let open = token.kind == ScriptTokenKind::Unterminated;
                matches!(token.kind, ScriptTokenKind::LineComment | ScriptTokenKind::BlockComment)
                    || (open && text.get(token.range).is_some_and(|text| text.starts_with("/*")))
            });
    }
    let Some(dialect) = grammar.parser_dialect() else {
        return false;
    };
    match Tokenizer::new(dialect, text).tokenize_with_location() {
        Ok(tokens) => tokens.iter().any(|token| {
            matches!(
                token.token,
                Token::Whitespace(Whitespace::SingleLineComment { .. } | Whitespace::MultiLineComment(_))
            )
        }),
        Err(_) => text.contains("--") || text.contains("/*"),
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
            (SqlGrammar::ClickHouse, "DateTime"),
            (SqlGrammar::ClickHouse, "DateTime('UTC')"),
            (SqlGrammar::ClickHouse, "DateTime('Asia/Ho_Chi_Minh')"),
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
            "DateTime(x)",
        ] {
            assert_eq!(
                parse(SqlGrammar::ClickHouse, text),
                Err(TypeSyntaxError::Invalid),
                "{text}"
            );
        }
        assert_eq!(
            parse(SqlGrammar::ClickHouse, "Array(DateTime('UTC'))")
                .expect("array")
                .shape,
            TypeShape::Array
        );
    }

    #[test]
    fn only_clickhouse_drops_a_datetime_time_zone() {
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
