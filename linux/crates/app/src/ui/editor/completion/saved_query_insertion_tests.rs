use sourceview5::prelude::*;
use tablepro_core::sql_syntax::{SqlGrammar, builtin_snippets};

use super::*;
use crate::services::snippet_move::conversion::{GtkChunk, keyword_text};

fn text(buffer: &gtk4::TextBuffer) -> String {
    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string()
}

fn selected(buffer: &gtk4::TextBuffer) -> Option<String> {
    buffer
        .selection_bounds()
        .map(|(start, end)| buffer.text(&start, &end, false).to_string())
}

fn caret(buffer: &gtk4::TextBuffer) -> i32 {
    buffer.cursor_position()
}

// A view holding `typed`, with the caret after it, and the word `insert_saved_query` replaces.
fn typed(typed: &str) -> sourceview5::View {
    let view = sourceview5::View::new();
    view.set_enable_snippets(true);
    let buffer = view.buffer();
    buffer.set_text(typed);
    buffer.place_cursor(&buffer.end_iter());
    view
}

fn accept(view: &sourceview5::View, word: &str, query: &str) {
    let buffer = view.buffer();
    let end = buffer.end_iter();
    let begin = buffer.iter_at_offset(end.offset() - i32::try_from(word.chars().count()).expect("a short word"));
    insert_saved_query(view, query, begin, end);
}

// What a snippet pushed at the start of an empty view writes, what it selects first, and the text of each
// stop in Tab order.
fn pushed(snippet: &sourceview5::Snippet) -> (String, Option<String>, Vec<String>) {
    let view = sourceview5::View::new();
    let buffer = view.buffer();
    view.push_snippet(snippet, Some(&mut buffer.start_iter()));
    let chunks: Vec<sourceview5::SnippetChunk> = (0..snippet.n_chunks()).map(|nth| snippet.nth_chunk(nth)).collect();
    let mut stops = Vec::new();
    for focus in 1.. {
        match chunks.iter().find(|chunk| chunk.focus_position() == focus) {
            Some(chunk) => stops.push(chunk.text().to_string()),
            None => break,
        }
    }
    (text(&buffer), selected(&buffer), stops)
}

fn gtk_chunks(snippet: &sourceview5::Snippet) -> Vec<GtkChunk> {
    (0..snippet.n_chunks())
        .map(|nth| {
            let chunk = snippet.nth_chunk(nth);
            GtkChunk {
                spec: chunk.spec().map(|spec| spec.to_string()).unwrap_or_default(),
                focus: chunk.focus_position(),
            }
        })
        .collect()
}

#[gtk4::test]
fn a_moved_snippet_writes_what_gtksourceview_wrote_with_the_same_stops() {
    for original in [
        "SELECT ${1:*}\nFROM ${2:table_name}\nWHERE ${3:condition};$0",
        "SELECT ${1:id} FROM t WHERE $1 > 0",
        "SELECT ${1:*}\nFROM ${2:table_name} AS ${3:a}\nJOIN ${4:other} AS ${5:b} ON $5.${6:id} = $3.${7:id};$0",
        "SELECT `id` FROM t WHERE x = '\\d';",
        "VACUUM ${1:t};",
        "SELECT ${${y}}",
        "$$ SELECT 1",
        "SELECT 1;;",
        "SELECT NOW()",
    ] {
        let gtk = sourceview5::Snippet::new_parsed(original).expect("GtkSourceView parses it");
        let moved = keyword_text(&gtk_chunks(&gtk));
        let written = match keyword_snippet::parse(&moved) {
            Some(parsed) => pushed(&gtk_snippet(&parsed, Lines::AsWritten)),
            None => (keyword_snippet::plain_insertion(&moved).0, None, Vec::new()),
        };

        assert_eq!(written, pushed(&gtk), "{original:?} moved as {moved:?}");
    }
}

#[gtk4::test]
fn a_keyword_with_fields_writes_its_defaults_and_selects_the_first() {
    let view = typed("SELECT 1;\ncnt");

    accept(
        &view,
        "cnt",
        "SELECT COUNT(*) FROM ${1:table_name} WHERE ${2:condition};",
    );

    let buffer = view.buffer();
    assert_eq!(
        text(&buffer),
        "SELECT 1;\nSELECT COUNT(*) FROM table_name WHERE condition;"
    );
    assert_eq!(selected(&buffer).as_deref(), Some("table_name"));
}

#[gtk4::test]
fn typing_over_a_field_changes_its_mirror() {
    let view = typed("cnt");
    accept(&view, "cnt", "SELECT ${1:id} FROM t WHERE ${1} > 0");
    let buffer = view.buffer();
    assert_eq!(selected(&buffer).as_deref(), Some("id"));

    buffer.delete_selection(true, true);
    buffer.insert_interactive_at_cursor("uid", true);

    assert_eq!(text(&buffer), "SELECT uid FROM t WHERE uid > 0");
}

#[gtk4::test]
fn a_choice_starts_at_its_first_choice() {
    let view = typed("ord");

    accept(&view, "ord", "ORDER BY id ${1|ASC,DESC|}");

    assert_eq!(text(&view.buffer()), "ORDER BY id ASC");
    assert_eq!(selected(&view.buffer()).as_deref(), Some("ASC"));
}

#[gtk4::test]
fn a_nested_field_is_part_of_the_outer_one() {
    let parsed = keyword_snippet::parse("SELECT ${1:${2:*} FROM t}").expect("fields");

    let (written, first, stops) = pushed(&gtk_snippet(&parsed, Lines::AsWritten));

    assert_eq!(written, "SELECT * FROM t");
    assert_eq!(first.as_deref(), Some("* FROM t"));
    assert_eq!(stops, ["* FROM t"]);
}

#[gtk4::test]
fn fields_are_visited_by_number_even_with_gaps() {
    let parsed = keyword_snippet::parse("${2:b} ${10:c} ${1:a}").expect("fields");

    let (_, first, stops) = pushed(&gtk_snippet(&parsed, Lines::AsWritten));

    assert_eq!(first.as_deref(), Some("a"));
    assert_eq!(stops, ["a", "b", "c"]);
}

#[gtk4::test]
fn a_keyword_without_fields_writes_its_text_with_the_caret_at_the_marker() {
    let view = typed("cnt");

    accept(&view, "cnt", "SELECT COUNT(*) FROM t WHERE ;; LIMIT 1");

    let buffer = view.buffer();
    assert_eq!(text(&buffer), "SELECT COUNT(*) FROM t WHERE  LIMIT 1");
    assert_eq!(caret(&buffer), 29);
    assert!(!buffer.has_selection());
}

#[gtk4::test]
fn plain_text_ending_in_a_pair_puts_the_caret_between_it() {
    let view = typed("now");

    accept(&view, "now", "SELECT NOW()");

    assert_eq!(text(&view.buffer()), "SELECT NOW()");
    assert_eq!(caret(&view.buffer()), 11);
}

#[gtk4::test]
fn a_dollar_parameter_is_written_as_it_is() {
    let view = typed("by id");

    accept(&view, "id", "SELECT * FROM t WHERE id = $1");

    assert_eq!(text(&view.buffer()), "by SELECT * FROM t WHERE id = $1");
    assert_eq!(caret(&view.buffer()), 32);
}

#[gtk4::test]
fn one_undo_takes_the_keyword_back_to_the_word() {
    let view = typed("cnt");

    accept(&view, "cnt", "SELECT 1");
    view.buffer().undo();

    assert_eq!(text(&view.buffer()), "cnt");
}

#[gtk4::test]
fn an_empty_stop_before_a_field_keeps_its_place() {
    for (template, foci) in [("${0}${1:x}", [0, 1]), ("${2}${1:x}", [2, 1])] {
        let snippet = gtk_snippet(&keyword_snippet::parse(template).expect("fields"), Lines::AsWritten);

        let found: Vec<i32> = (0..snippet.n_chunks())
            .map(|nth| snippet.nth_chunk(nth).focus_position())
            .collect();

        assert_eq!(found, foci, "{template}");
    }
}

#[gtk4::test]
fn every_built_in_writes_its_defaults_and_selects_its_first_stop() {
    for grammar in SqlGrammar::SQL {
        for builtin in builtin_snippets(grammar) {
            let parsed = keyword_snippet::parse(builtin.text).expect("the built-in has stops");
            let expected = tablepro_test_support::expand_snippet(builtin.text, |_| None).expect("the built-in expands");
            let first = parsed
                .fields
                .first()
                .map(|field| parsed.text[field.ranges[0].clone()].to_owned());

            let (written, selected, stops) = pushed(&gtk_snippet(&parsed, Lines::Indented));

            assert_eq!(written, expected, "{grammar:?} {}", builtin.trigger);
            assert_eq!(selected, first, "{grammar:?} {}", builtin.trigger);
            assert_eq!(stops.len(), parsed.fields.len(), "{grammar:?} {}", builtin.trigger);
        }
    }
}

#[gtk4::test]
fn a_built_in_takes_the_indent_of_its_line_and_a_keyword_is_written_as_saved() {
    let template = "SELECT ${1:a}\nFROM t;${0}";
    let built_in = typed("    sel");
    let buffer = built_in.buffer();
    let end = buffer.end_iter();
    let begin = buffer.iter_at_offset(4);

    insert_builtin_snippet(&built_in, template, begin, end);
    let keyword = typed("    sel");
    accept(&keyword, "sel", template);

    assert_eq!(text(&built_in.buffer()), "    SELECT a\n    FROM t;");
    assert_eq!(selected(&built_in.buffer()).as_deref(), Some("a"));
    assert_eq!(text(&keyword.buffer()), "    SELECT a\nFROM t;");
}
