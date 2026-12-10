// The macOS app's SQLSnippetTests, SQLSnippetMarkerTests and the saved-query cases of
// SQLCompletionInsertionTests, case for case, with byte ranges for its UTF-16 ones.

use super::*;

fn parsed(template: &str) -> KeywordSnippet {
    parse(template).unwrap_or_else(|| panic!("{template:?} has fields"))
}

// As pairs, since clippy reads a one-element array of ranges as a mistyped range.
fn spans(ranges: &[Range<usize>]) -> Vec<(usize, usize)> {
    ranges.iter().map(|range| (range.start, range.end)).collect()
}

fn numbers(snippet: &KeywordSnippet) -> Vec<u32> {
    snippet.fields.iter().map(|field| field.number).collect()
}

fn first_texts(snippet: &KeywordSnippet) -> Vec<&str> {
    snippet
        .fields
        .iter()
        .map(|field| &snippet.text[field.ranges[0].clone()])
        .collect()
}

#[test]
fn three_numbered_fields_expand_to_their_defaults_in_tab_order() {
    let snippet = parsed("UPDATE ${1:users} SET ${2:name} = ${3:value}");

    assert_eq!(snippet.text, "UPDATE users SET name = value");
    assert_eq!(numbers(&snippet), [1, 2, 3]);
    assert_eq!(first_texts(&snippet), ["users", "name", "value"]);
    assert_eq!(snippet.final_range, None);
}

#[test]
fn fields_are_visited_by_number_not_by_position() {
    let snippet = parsed("${2:b} ${1:a} ${10:c}");

    assert_eq!(numbers(&snippet), [1, 2, 10]);
    assert_eq!(spans(&snippet.fields[0].ranges), [(2, 3)]);
}

#[test]
fn the_same_number_twice_is_one_field_with_two_ranges_the_first_default_fills_both() {
    let snippet = parsed("SELECT ${1:id} FROM t WHERE ${1} > 0");

    assert_eq!(snippet.text, "SELECT id FROM t WHERE id > 0");
    assert_eq!(snippet.fields.len(), 1);
    assert_eq!(spans(&snippet.fields[0].ranges), [(7, 9), (23, 25)]);
}

#[test]
fn a_mirror_written_before_its_default_still_takes_the_default() {
    let snippet = parsed("${1} = ${1:x}");

    assert_eq!(snippet.text, "x = x");
    assert_eq!(snippet.fields[0].ranges.len(), 2);
}

#[test]
fn an_empty_field_and_the_final_stop() {
    let snippet = parsed("SELECT ${1} FROM t${0}");

    assert_eq!(snippet.text, "SELECT  FROM t");
    assert_eq!(spans(&snippet.fields[0].ranges), [(7, 7)]);
    assert_eq!(snippet.final_range, Some(14..14));
}

#[test]
fn a_choice_field_shows_its_first_option_and_keeps_the_list() {
    let snippet = parsed("ORDER BY id ${1|ASC,DESC|}");

    assert_eq!(snippet.text, "ORDER BY id ASC");
    assert_eq!(snippet.fields[0].choices, ["ASC", "DESC"]);
    assert_eq!(spans(&snippet.fields[0].ranges), [(12, 15)]);
}

#[test]
fn a_nested_field_sits_inside_its_parent() {
    let snippet = parsed("SELECT ${1:${2:*} FROM t}");

    assert_eq!(snippet.text, "SELECT * FROM t");
    assert_eq!(spans(&snippet.fields[0].ranges), [(7, 15)]);
    assert_eq!(spans(&snippet.fields[1].ranges), [(7, 8)]);
}

#[test]
fn postgresql_parameters_dollar_quotes_and_other_dollar_text_stay_literal() {
    for template in [
        "SELECT * FROM t WHERE id = $1",
        "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1 $$ LANGUAGE sql",
        "SELECT $tag$text$tag$",
        "SELECT '${name}'",
        "SELECT '${1:open'",
        "SELECT '${1|a,b}'",
        "SELECT ${}",
        "SELECT \\d",
    ] {
        assert_eq!(parse(template), None, "{template:?}");
    }
}

#[test]
fn a_bare_dollar_one_next_to_a_field_stays_literal() {
    let snippet = parsed("SELECT * FROM ${1:t} WHERE id = $1");

    assert_eq!(snippet.text, "SELECT * FROM t WHERE id = $1");
    assert_eq!(spans(&snippet.fields[0].ranges), [(14, 15)]);
}

#[test]
fn the_marker_is_the_final_stop_and_only_the_first_one_counts() {
    let snippet = parsed("WHERE a = ;; AND b = ;;");

    assert_eq!(snippet.text, "WHERE a =  AND b = ;;");
    assert!(snippet.fields.is_empty());
    assert_eq!(snippet.final_range, Some(10..10));
}

#[test]
fn the_marker_stays_literal_when_a_zero_field_sets_the_final_stop() {
    let snippet = parsed("SELECT ;; ${1:x}${0}");

    assert_eq!(snippet.text, "SELECT ;; x");
    assert_eq!(snippet.final_range, Some(11..11));
}

#[test]
fn the_marker_inside_a_default_is_text() {
    let snippet = parsed("${1:a;;b}");

    assert_eq!(snippet.text, "a;;b");
    assert_eq!(snippet.final_range, None);
}

#[test]
fn escapes_inside_a_default_and_a_choice_and_an_escaped_field_at_the_top_level() {
    let snippet = parsed(r"\${1} ${1:a\}b\$c\\d} ${2|x\,y,z\|w|}");

    assert_eq!(snippet.text, r"${1} a}b$c\d x,y");
    assert_eq!(snippet.fields[1].choices, ["x,y", "z|w"]);
}

#[test]
fn a_field_nested_in_a_mirrored_default_is_mirrored_too() {
    let snippet = parsed("${1:${2:x}} ${1}");

    assert_eq!(snippet.text, "x x");
    assert_eq!(spans(&snippet.fields[1].ranges), [(0, 1), (2, 3)]);
}

#[test]
fn mirrors_that_expand_past_the_limit_leave_the_template_as_written() {
    let mut template: Vec<String> = (1..30)
        .map(|n| format!("${{{n}:${{{}}}${{{}}}}}", n + 1, n + 1))
        .collect();
    template.push("${30:x}".to_owned());

    assert_eq!(parse(&template.join(" ")), None);
}

#[test]
fn a_field_inside_an_occurrence_of_its_own_number_has_no_range_of_its_own() {
    let snippet = parsed("${1:a ${1} b}");

    assert_eq!(snippet.text, "a  b");
    assert_eq!(spans(&snippet.fields[0].ranges), [(0, 4)]);
}

#[test]
fn offsets_count_bytes_after_multibyte_text() {
    let prefix = "-- ghi chú 🙂\nSELECT ";
    let snippet = parsed(&format!("{prefix}${{1:x}}"));

    assert_eq!(spans(&snippet.fields[0].ranges), [(prefix.len(), prefix.len() + 1)]);
}

#[test]
fn nesting_past_the_limit_leaves_the_template_as_written() {
    let template = format!("{}{}", "${1:".repeat(200), "}".repeat(200));

    assert_eq!(parse(&template), None);
}

#[test]
fn many_unclosed_fields_fail_once_instead_of_backtracking() {
    let template = format!("SELECT ${{1:a{}", " ${2:b} $3".repeat(20_000));

    assert_eq!(parse(&template), None);
}

#[test]
fn one_unclosed_field_leaves_the_whole_template_as_written() {
    assert_eq!(parse("SELECT ${1:a} FROM ${2:t"), None);
}

#[test]
fn a_query_without_a_marker_and_an_empty_query_expand_to_none() {
    assert_eq!(expand_marker("SELECT * FROM users"), None);
    assert_eq!(expand_marker(""), None);
}

#[test]
fn a_marker_at_the_start_is_taken_out_and_puts_the_caret_at_zero() {
    assert_eq!(expand_marker(";;SELECT 1"), Some(("SELECT 1".to_owned(), 0)));
}

#[test]
fn a_marker_in_the_middle_puts_the_caret_where_it_was() {
    assert_eq!(
        expand_marker("SELECT ;; FROM users"),
        Some(("SELECT  FROM users".to_owned(), 7))
    );
}

#[test]
fn a_marker_at_the_end_puts_the_caret_after_the_text() {
    assert_eq!(expand_marker("SELECT 1;;"), Some(("SELECT 1".to_owned(), 8)));
}

#[test]
fn only_the_first_marker_is_taken_out_and_later_ones_stay_literal() {
    assert_eq!(
        expand_marker("WHERE a = ;; AND b = ;;"),
        Some(("WHERE a =  AND b = ;;".to_owned(), 10))
    );
}

#[test]
fn the_marker_offset_counts_bytes_after_multibyte_text() {
    let prefix = "-- ghi chú 🙂\nSELECT * FROM t WHERE x = ";

    assert_eq!(
        expand_marker(&format!("{prefix};;")),
        Some((prefix.to_owned(), prefix.len()))
    );
}

#[test]
fn the_issue_1795_template_puts_the_caret_after_the_alias_dot() {
    let expected = "SELECT COUNT(*)\nFROM  alias\nWHERE alias.";

    assert_eq!(
        expand_marker("SELECT COUNT(*)\nFROM  alias\nWHERE alias.;;"),
        Some((expected.to_owned(), expected.len()))
    );
}

#[test]
fn a_query_with_a_marker_writes_its_text_without_it_and_the_caret_at_the_marker() {
    let (text, caret) = plain_insertion("SELECT COUNT(*)\nFROM  alias\nWHERE alias.;;");

    assert_eq!(text, "SELECT COUNT(*)\nFROM  alias\nWHERE alias.");
    assert_eq!(caret, text.len());
}

#[test]
fn a_marker_mid_query_puts_the_caret_inside_the_text() {
    assert_eq!(
        plain_insertion("SELECT COUNT(*) FROM t WHERE ;; LIMIT 1"),
        ("SELECT COUNT(*) FROM t WHERE  LIMIT 1".to_owned(), 29)
    );
}

#[test]
fn a_query_without_a_marker_keeps_the_caret_at_the_end() {
    assert_eq!(
        plain_insertion("SELECT * FROM users"),
        ("SELECT * FROM users".to_owned(), 19)
    );
}

#[test]
fn a_query_without_a_marker_ending_in_parentheses_puts_the_caret_between_them() {
    assert_eq!(plain_insertion("SELECT NOW()"), ("SELECT NOW()".to_owned(), 11));
}
