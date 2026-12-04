use super::*;

// The chunks GtkSourceView's own parser makes of `text`.
fn chunks(text: &str) -> Vec<GtkChunk> {
    let snippet = sourceview5::Snippet::new_parsed(text).expect("GtkSourceView parses it");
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

fn converted(text: &str) -> String {
    keyword_text(&chunks(text))
}

#[gtk4::test]
fn stops_with_defaults_and_the_final_stop_keep_their_places() {
    assert_eq!(
        converted("SELECT COUNT(*) FROM ${1:table_name};$0"),
        "SELECT COUNT(*) FROM ${1:table_name};${0}"
    );
    assert_eq!(
        converted("SELECT ${1:*}\nFROM ${2:t}\nWHERE ${3:condition};$0"),
        "SELECT ${1:*}\nFROM ${2:t}\nWHERE ${3:condition};${0}"
    );
    assert_eq!(converted("VACUUM ${1:t};"), "VACUUM ${1:t};");
}

#[gtk4::test]
fn a_bare_number_mirrors_its_stop_and_one_with_no_stop_writes_nothing() {
    assert_eq!(
        converted("SELECT ${1:id} FROM t WHERE $1 > 0"),
        "SELECT ${1:id} FROM t WHERE ${1} > 0"
    );
    assert_eq!(converted("a$2b ${1:x}"), "ab ${1:x}");
}

#[gtk4::test]
fn an_empty_stop_stays_a_stop() {
    assert_eq!(converted("SELECT ${1} FROM ${2:}"), "SELECT ${1} FROM ${2}");
}

#[gtk4::test]
fn stops_are_numbered_again_in_their_order_without_gaps() {
    assert_eq!(converted("${2:b} ${7:c} ${1:a} $7"), "${2:b} ${3:c} ${1:a} ${3}");
}

#[gtk4::test]
fn a_filter_is_dropped_and_its_stops_text_kept() {
    assert_eq!(converted("${1:name} ${$1|upper}"), "${1:name} ${1}");
    assert_eq!(converted("${1:a} ${2:$1_x|upper}"), "${1:a} ${2:${1}_x}");
}

#[gtk4::test]
fn a_pipe_in_a_plain_default_is_text_as_gtksourceview_writes_it() {
    assert_eq!(converted("${1:x|upper}"), "${1:x|upper}");
    assert_eq!(converted("${1|a,b|}"), "${1:|a,b|}");
}

#[gtk4::test]
fn a_variable_stays_as_its_name() {
    assert_eq!(converted("-- $CURRENT_YEAR\nSELECT 1"), "-- $CURRENT_YEAR\nSELECT 1");
    assert_eq!(converted("${1:$filename|stripsuffix}"), "${1:\\$filename}");
}

#[gtk4::test]
fn backslashes_and_backticks_write_what_gtksourceview_wrote() {
    assert_eq!(converted(r"SELECT '\d'"), "SELECT 'd'");
    assert_eq!(converted("SELECT `id` FROM t"), "SELECT id FROM t");
    assert_eq!(converted(r"${1:a\\b}"), r"${1:a\\b}");
    // GtkSourceView counts the escaped brace too, so the stop ends there and the rest is text.
    assert_eq!(converted(r"${1:c\}d}"), "${1:c}d}");
}

#[gtk4::test]
fn a_dollar_brace_gtksourceview_wrote_as_text_is_escaped() {
    assert_eq!(converted("SELECT ${${y}}"), r"SELECT \${y}");
    assert_eq!(converted("SELECT ${1:${y}}"), r"SELECT ${1:\${y\}}");
}

#[gtk4::test]
fn a_dollar_gtksourceview_dropped_stays_dropped() {
    // `$$` is two empty final stops to GtkSourceView; Tab ends at the last.
    assert_eq!(converted("$$ SELECT 1"), "${0} SELECT 1");
    assert_eq!(converted("SELECT '${1:open'"), "SELECT '{1:open'");
}

#[gtk4::test]
fn a_default_on_the_final_stop_is_dropped_as_gtksourceview_drops_it() {
    assert_eq!(converted("SELECT ${0:x}"), "SELECT ${0}");
}

#[gtk4::test]
fn a_second_default_for_a_stop_is_text_since_tab_never_reaches_it() {
    assert_eq!(converted("${1:a} ${1:b}"), "${1:a} b");
}

#[gtk4::test]
fn the_caret_marker_and_a_closing_pair_stay_text_with_the_caret_at_the_end() {
    assert_eq!(converted("SELECT 1;;"), "SELECT 1;;${0}");
    assert_eq!(converted("SELECT NOW()"), "SELECT NOW()${0}");
    assert_eq!(converted("SELECT NOW()$0"), "SELECT NOW()${0}");
    assert_eq!(converted("SELECT 1"), "SELECT 1");
}

#[gtk4::test]
fn a_backslash_before_a_stop_stays_text_and_the_stop_stays_a_stop() {
    assert_eq!(converted(r"\\${1:x}"), r"${1:\\x}");
    assert_eq!(converted(r"${1:a} \\$1"), r"${1:a} \a");
    assert_eq!(converted(r"SELECT \\$0"), r"SELECT \;;");
    assert_eq!(converted(r"a;; \\$0"), r"a;; ${0:\\}");
}

#[gtk4::test]
fn a_stop_held_twice_writes_the_last_ones_text_where_it_repeats() {
    assert_eq!(converted("${1:a} ${1:b} $1"), "${1:a} b b");
}
