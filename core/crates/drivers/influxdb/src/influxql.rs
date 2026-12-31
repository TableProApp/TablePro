//! Building the InfluxQL the driver sends. The app never sees these: the
//! sidebar and the grid call `Connection`, which builds the statement
//! here with every name quoted.

/// An InfluxQL identifier, double-quoted. A measurement, tag or field
/// name can hold anything, so it is always quoted and its `"` escaped.
pub(crate) fn quote_identifier(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    out.push('"');
    for ch in name.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// A single-quoted string literal, its `'` and `\` escaped.
pub(crate) fn quote_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for ch in text.chars() {
        if ch == '\'' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('\'');
    out
}

/// A read of one measurement, kept to `limit` rows by reading one more,
/// so the caller can tell a cut result from a whole one. InfluxDB has no
/// stable key to page by, so paging is `OFFSET`, which the grid drives.
pub(crate) fn select_page(measurement: &str, limit: u64, offset: u64) -> String {
    let probe = limit.saturating_add(1);
    format!(
        "SELECT * FROM {} LIMIT {probe} OFFSET {offset}",
        quote_identifier(measurement)
    )
}

/// The tag keys and field keys of a measurement, each a column of its
/// table. `time` is always a column and is added by the caller.
pub(crate) fn show_tag_keys(measurement: &str) -> String {
    format!("SHOW TAG KEYS FROM {}", quote_identifier(measurement))
}

pub(crate) fn show_field_keys(measurement: &str) -> String {
    format!("SHOW FIELD KEYS FROM {}", quote_identifier(measurement))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identifier_is_quoted_and_its_quote_escaped() {
        assert_eq!(quote_identifier("cpu"), r#""cpu""#);
        assert_eq!(quote_identifier(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_identifier(r"a\b"), r#""a\\b""#);
    }

    #[test]
    fn a_literal_is_single_quoted_and_escaped() {
        assert_eq!(quote_literal("ok"), "'ok'");
        assert_eq!(quote_literal("it's"), r"'it\'s'");
    }

    #[test]
    fn a_page_reads_one_more_than_the_limit() {
        assert_eq!(
            select_page("cpu", 50, 100),
            r#"SELECT * FROM "cpu" LIMIT 51 OFFSET 100"#
        );
    }
}
