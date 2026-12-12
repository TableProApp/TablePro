use tablepro_core::sql_syntax::keyword_snippet::{self, KeywordSnippet};

// UTF-16 units of a snippet's text, as an editor counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SnippetRange {
    pub start: u32,
    pub end: u32,
}

// Tab visits the fields in this order. A number written twice is one field with a range per copy, in the text's order;
// a choice field starts at its first choice.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnippetFieldInfo {
    pub number: u32,
    pub ranges: Vec<SnippetRange>,
    pub choices: Vec<String>,
}

// What a snippet writes and where its stops are. None for `final_range` puts the caret at the end of the text.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnippetText {
    pub text: String,
    pub fields: Vec<SnippetFieldInfo>,
    pub final_range: Option<SnippetRange>,
}

// A saved query's keyword or a built-in, read as every app reads it (core ADR 0129). Text with no field goes in as
// written, with the caret at its first `;;`, else inside a closing `()`, else at the end.
#[uniffi::export]
pub fn read_snippet(template: String) -> SnippetText {
    match keyword_snippet::parse(&template) {
        Some(parsed) => from_parsed(&parsed),
        None => {
            let (text, caret) = keyword_snippet::plain_insertion(&template);
            let at = units(&text, caret);
            SnippetText {
                final_range: Some(SnippetRange { start: at, end: at }),
                fields: Vec::new(),
                text,
            }
        }
    }
}

fn from_parsed(parsed: &KeywordSnippet) -> SnippetText {
    let range = |bytes: &std::ops::Range<usize>| SnippetRange {
        start: units(&parsed.text, bytes.start),
        end: units(&parsed.text, bytes.end),
    };
    SnippetText {
        text: parsed.text.clone(),
        fields: parsed
            .fields
            .iter()
            .map(|field| SnippetFieldInfo {
                number: field.number,
                ranges: field.ranges.iter().map(range).collect(),
                choices: field.choices.clone(),
            })
            .collect(),
        final_range: parsed.final_range.as_ref().map(range),
    }
}

fn units(text: &str, byte: usize) -> u32 {
    let head = text.get(..byte).unwrap_or(text);
    u32::try_from(head.encode_utf16().count()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(field: &SnippetFieldInfo) -> Vec<(u32, u32)> {
        field.ranges.iter().map(|range| (range.start, range.end)).collect()
    }

    #[test]
    fn fields_and_the_final_stop_count_utf16_units() {
        let read = read_snippet("SELECT '😀', ${1:a} FROM ${2:t}${0}".to_owned());

        assert_eq!(read.text, "SELECT '😀', a FROM t");
        assert_eq!(read.fields.len(), 2);
        assert_eq!(spans(&read.fields[0]), [(13, 14)]);
        assert_eq!(spans(&read.fields[1]), [(20, 21)]);
        assert_eq!(read.final_range, Some(SnippetRange { start: 21, end: 21 }));
    }

    #[test]
    fn a_mirror_is_a_second_range_of_its_field_and_a_choice_keeps_its_list() {
        let read = read_snippet("SELECT ${1:id} FROM t WHERE ${1} > 0 ORDER BY 1 ${2|ASC,DESC|}".to_owned());

        assert_eq!(read.text, "SELECT id FROM t WHERE id > 0 ORDER BY 1 ASC");
        assert_eq!(spans(&read.fields[0]), [(7, 9), (23, 25)]);
        assert_eq!(read.fields[1].choices, ["ASC", "DESC"]);
        assert_eq!(read.final_range, None);
    }

    #[test]
    fn text_with_no_field_places_the_caret_at_its_marker_or_inside_a_closing_pair() {
        let marked = read_snippet("SELECT * FROM ;; WHERE ü".to_owned());
        let call = read_snippet("SELECT NOW()".to_owned());
        let plain = read_snippet("SELECT 1".to_owned());

        assert_eq!(marked.text, "SELECT * FROM  WHERE ü");
        assert_eq!(marked.final_range, Some(SnippetRange { start: 14, end: 14 }));
        assert!(marked.fields.is_empty());
        assert_eq!(call.final_range, Some(SnippetRange { start: 11, end: 11 }));
        assert_eq!(plain.final_range, Some(SnippetRange { start: 8, end: 8 }));
    }

    #[test]
    fn a_postgresql_parameter_or_dollar_quote_stays_text() {
        let read = read_snippet("SELECT $1, $$x$$".to_owned());

        assert_eq!(read.text, "SELECT $1, $$x$$");
        assert!(read.fields.is_empty());
    }
}
