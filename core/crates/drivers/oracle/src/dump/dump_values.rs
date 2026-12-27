use tablepro_core::column::{ColumnInfo, ColumnKind, ColumnType, ResultColumn};
use tablepro_core::dialect::{LiteralError, SqlDialect};
use tablepro_core::dump::{DumpValue, DumpVariable};
use tablepro_core::hex::encode_lower;
use tablepro_core::value::Value;

use crate::dialect::{EMPTY_MARK, is_reference, one_line, string_literal};

// What SQL takes in one literal, and what one expression of them can add up to.
const MAX_LITERAL_BYTES: usize = 4_000;
const MAX_RAW_LITERAL_BYTES: usize = MAX_LITERAL_BYTES / 2;
// The most a PL/SQL variable holds, which is all a LONG takes from one.
const MAX_VARIABLE_BYTES: usize = 32_767;
// Each piece is on a line of its own, and its quotes can double it.
const PIECE_BYTES: usize = 2_000;
// Outside ASCII a character of national text is written in five or ten.
const NATIONAL_PIECE_UNITS: usize = 800;

// Neither the session's NLS settings nor SQL*Plus may change how a value reads, so no line of a value is broken, and a
// value too large for a literal is built in a variable. DBMS_LOB takes a megabyte so in 0.1 s, `||` in 15 s.
pub(super) fn written_value(
    dialect: &dyn SqlDialect,
    value: &Value,
    column: &ResultColumn,
    declared: Option<&ColumnInfo>,
    variable: &str,
) -> Result<DumpValue, LiteralError> {
    let column_type = declared.map_or(&column.column_type, |declared| &declared.column_type);
    match value {
        Value::Text(_) if matches!(column_type.kind, ColumnKind::Timestamp { .. }) || is_reference(column_type) => {
            dialect.literal(value, column_type).map(plain)
        }
        Value::Text(text) => text_value(text, column_type, variable),
        Value::Bytes(bytes) if column_type.name == "BLOB" && encode_lower(bytes) == EMPTY_MARK => {
            Ok(plain("EMPTY_BLOB()".to_owned()))
        }
        Value::Bytes(bytes) if bytes.len() > MAX_RAW_LITERAL_BYTES => bytes_variable(bytes, column_type, variable),
        Value::Other(_) if matches!(column_type.kind, ColumnKind::Interval(_)) => {
            dialect.literal(value, column_type).map(plain)
        }
        _ => dialect.literal(value, &column.column_type).map(plain),
    }
}

fn plain(sql: String) -> DumpValue {
    DumpValue { sql, variable: None }
}

fn text_value(text: &str, column_type: &ColumnType, variable: &str) -> Result<DumpValue, LiteralError> {
    let name = column_type.name.as_str();
    let is_large = matches!(name, "CLOB" | "NCLOB");
    if is_large && text == EMPTY_MARK {
        return Ok(plain("EMPTY_CLOB()".to_owned()));
    }
    let national = name.starts_with('N') && matches!(column_type.kind, ColumnKind::Text { .. });
    let document = |sql: &str| match column_type.kind {
        ColumnKind::Xml => format!("XMLTYPE({sql})"),
        ColumnKind::Json { .. } => format!("JSON({sql} EXTENDED)"),
        _ => sql.to_owned(),
    };
    let size = match national {
        true => text.encode_utf16().count() * 2,
        false => text.len(),
    };
    if size <= MAX_LITERAL_BYTES {
        return Ok(plain(document(&pieces(text, national).join("\n||"))));
    }
    let bounded = matches!(column_type.kind, ColumnKind::Text { .. }) && !is_large;
    if bounded && size > MAX_VARIABLE_BYTES {
        return Err(LiteralError::Unrepresentable { found: "Text" });
    }
    let (declaration, mut assignment) = match (bounded, national) {
        (true, _) => (format!("{variable} VARCHAR2({MAX_VARIABLE_BYTES})"), String::new()),
        (false, true) => (format!("{variable} NCLOB"), created(variable)),
        (false, false) => (format!("{variable} CLOB"), created(variable)),
    };
    for piece in pieces(text, national) {
        assignment.push_str(&match bounded {
            true => format!("{variable} := {variable} ||\n{piece};\n"),
            false => format!("sys.DBMS_LOB.APPEND({variable},\n{piece});\n"),
        });
    }
    Ok(DumpValue {
        sql: document(variable),
        variable: Some(DumpVariable {
            declaration,
            assignment,
        }),
    })
}

fn bytes_variable(bytes: &[u8], column_type: &ColumnType, variable: &str) -> Result<DumpValue, LiteralError> {
    let is_large = column_type.name == "BLOB";
    if !is_large && bytes.len() > MAX_VARIABLE_BYTES {
        return Err(LiteralError::Unrepresentable { found: "Bytes" });
    }
    let (declaration, mut assignment) = match is_large {
        true => (format!("{variable} BLOB"), created(variable)),
        false => (format!("{variable} RAW({MAX_VARIABLE_BYTES})"), String::new()),
    };
    for piece in bytes.chunks(MAX_RAW_LITERAL_BYTES) {
        let digits = encode_lower(piece);
        // Read as RAW without HEXTORAW, whose call costs ten times the append.
        assignment.push_str(&match is_large {
            true => format!("sys.DBMS_LOB.WRITEAPPEND({variable}, {},\n'{digits}');\n", piece.len()),
            false => format!("{variable} := sys.UTL_RAW.CONCAT({variable},\n'{digits}');\n"),
        });
    }
    Ok(DumpValue {
        sql: variable.to_owned(),
        variable: Some(DumpVariable {
            declaration,
            assignment,
        }),
    })
}

fn created(variable: &str) -> String {
    format!("sys.DBMS_LOB.CREATETEMPORARY({variable}, TRUE);\n")
}

// `text` as expressions of one line each.
pub(super) fn pieces(text: &str, national: bool) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut rest = text;
    loop {
        let cut = match national {
            true => national_cut(rest),
            false => rest.floor_char_boundary(PIECE_BYTES),
        };
        let (piece, after) = rest.split_at(cut);
        pieces.push(match national {
            true => national_piece(piece),
            false => one_line("", piece),
        });
        if after.is_empty() {
            return pieces;
        }
        rest = after;
    }
}

fn national_cut(text: &str) -> usize {
    let mut units = 0;
    text.char_indices()
        .find(|(_, character)| {
            units += character.len_utf16();
            units > NATIONAL_PIECE_UNITS
        })
        .map_or(text.len(), |(at, _)| at)
}

fn national_piece(piece: &str) -> String {
    let is_plain = |character: char| (' '..='~').contains(&character);
    if piece.chars().all(is_plain) {
        return format!("N{}", string_literal(piece));
    }
    let mut escaped = String::with_capacity(piece.len());
    let mut units = [0; 2];
    for character in piece.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            _ if is_plain(character) => escaped.push(character),
            _ => {
                for unit in character.encode_utf16(&mut units) {
                    escaped.push_str(&format!("\\{unit:04X}"));
                }
            }
        }
    }
    format!("UNISTR({})", string_literal(&escaped))
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::ColumnDefault;
    use tablepro_core::value::OtherValue;

    use super::*;
    use crate::catalog::column_type;
    use crate::dialect::{MARKERS, OracleDialect};

    fn written(declaration: &str, value: &Value) -> Result<DumpValue, LiteralError> {
        let declared = ColumnInfo {
            name: "C".to_owned(),
            column_type: column_type(declaration),
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        };
        let read = ResultColumn::new("C", column_type("VARCHAR2(4000 BYTE)"));
        written_value(&OracleDialect::new(23), value, &read, Some(&declared), "v1")
    }

    fn literal(declaration: &str, text: &str) -> String {
        let value = written(declaration, &Value::Text(text.to_owned())).unwrap();
        assert_eq!(value.variable, None);
        value.sql
    }

    fn variable(declaration: &str, value: &Value) -> (String, DumpVariable) {
        let value = written(declaration, value).unwrap();
        (value.sql, value.variable.unwrap())
    }

    #[test]
    fn a_line_break_never_breaks_a_line_of_the_file() {
        assert_eq!(
            literal("VARCHAR2(40 BYTE)", "it's\r\n/\n"),
            "TRANSLATE('it''s~|/|', '|~', CHR(10)||CHR(13))"
        );
        assert_eq!(literal("VARCHAR2(40 BYTE)", "a|b\n"), "TRANSLATE('a|b~', '~', CHR(10))");
    }

    #[test]
    fn text_that_leaves_no_marker_free_is_written_in_halves() {
        let text = format!("{MARKERS}\n");

        let sql = literal("VARCHAR2(40 BYTE)", &text);

        assert!(sql.contains("||TRANSLATE("), "{sql}");
        assert!(!sql.contains('\n'));
    }

    #[test]
    fn national_text_does_not_go_through_the_database_character_set() {
        assert_eq!(literal("NVARCHAR2(40)", "plain"), "N'plain'");
        assert_eq!(
            literal("NVARCHAR2(40)", "Tố\\'\n😀"),
            "UNISTR('T\\1ED1\\\\''\\000A\\D83D\\DE00')"
        );
    }

    #[test]
    fn a_reference_is_left_out_and_counted() {
        let digits = Value::Text("0000220208".to_owned());

        assert!(written("REF \"SHOP\".\"POINT\"", &digits).is_err());
        assert!(written("REF \"SHOP\".\"POINT\"", &Value::Null).is_ok());
    }

    #[test]
    fn an_empty_document_is_not_null() {
        let mark = tablepro_core::hex::decode(EMPTY_MARK).unwrap();

        assert_eq!(literal("CLOB", EMPTY_MARK), "EMPTY_CLOB()");
        assert_eq!(literal("NCLOB", EMPTY_MARK), "EMPTY_CLOB()");
        assert_eq!(
            written("BLOB", &Value::Bytes(mark)),
            Ok(plain("EMPTY_BLOB()".to_owned()))
        );
    }

    #[test]
    fn a_value_past_a_literal_is_built_in_a_variable() {
        let (sql, built) = variable("CLOB", &Value::Text("x".repeat(4_001)));

        assert_eq!((sql.as_str(), built.declaration.as_str()), ("v1", "v1 CLOB"));
        assert_eq!(built.assignment.matches("sys.DBMS_LOB.APPEND(v1,").count(), 3);

        let (sql, _) = variable("XMLTYPE", &Value::Text("x".repeat(4_001)));
        assert_eq!(sql, "XMLTYPE(v1)");

        let (_, built) = variable("NCLOB", &Value::Text("x".repeat(2_001)));
        assert_eq!(built.declaration, "v1 NCLOB");

        let (_, built) = variable("BLOB", &Value::Bytes(vec![0xab; 2_001]));
        assert!(built.assignment.ends_with("sys.DBMS_LOB.WRITEAPPEND(v1, 1,\n'ab');\n"));
    }

    #[test]
    fn a_long_takes_what_a_variable_holds_and_no_more() {
        let (_, built) = variable("LONG", &Value::Text("x".repeat(5_000)));
        assert_eq!(built.declaration, "v1 VARCHAR2(32767)");
        let (_, built) = variable("LONG RAW", &Value::Bytes(vec![1; 5_000]));
        assert_eq!(built.declaration, "v1 RAW(32767)");

        assert!(written("LONG", &Value::Text("x".repeat(32_768))).is_err());
        assert!(written("LONG RAW", &Value::Bytes(vec![1; 32_768])).is_err());
    }

    #[test]
    fn a_zoned_moment_is_read_by_its_own_format() {
        assert_eq!(
            literal("TIMESTAMP(6) WITH TIME ZONE", "2024-01-02 03:04:05.500000+05:30"),
            "TO_TIMESTAMP_TZ('2024-01-02 03:04:05.500000+05:30', 'SYYYY-MM-DD HH24:MI:SS.FFTZH:TZM')"
        );
    }

    #[test]
    fn an_interval_that_is_none_of_ours_keeps_its_digits_and_its_kind() {
        let interval = |text: &str| {
            Value::Other(Box::new(OtherValue {
                type_name: "INTERVAL".to_owned(),
                text: text.to_owned(),
            }))
        };

        assert_eq!(
            written("INTERVAL DAY(2) TO SECOND(9)", &interval("-3 04:05:06.789000001")),
            Ok(plain("TO_DSINTERVAL('-3 04:05:06.789000001')".to_owned()))
        );
        assert_eq!(
            written("INTERVAL YEAR(9) TO MONTH", &interval("200000000-00")),
            Ok(plain("TO_YMINTERVAL('200000000-00')".to_owned()))
        );
    }

    #[test]
    fn a_document_is_written_as_its_text() {
        assert_eq!(literal("JSON", "{\"a\": 1}"), "JSON('{\"a\": 1}' EXTENDED)");
        assert_eq!(literal("XMLTYPE", "<a/>"), "XMLTYPE('<a/>')");
    }

    #[test]
    fn no_piece_is_longer_than_a_line_sql_plus_reads() {
        for (text, national) in [("'".repeat(9_000), false), ("Ố".repeat(5_000), true)] {
            let written = pieces(&text, national);

            assert!(written.len() > 1);
            assert!(written.iter().all(|piece| piece.len() < 4_999));
        }
    }
}
