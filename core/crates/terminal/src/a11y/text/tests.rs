use super::*;
use crate::vt::{CellPoint, RenderView, Terminal};

struct Screen {
    terminal: Terminal,
    view: RenderView,
}

impl Screen {
    fn new(cols: u16, rows: u16) -> Self {
        let terminal = Terminal::new(cols, rows, 1000).unwrap();
        let view = RenderView::new(&terminal).unwrap();
        Self { terminal, view }
    }

    fn write(&mut self, text: &str) -> TextModel {
        self.terminal.write(text.as_bytes());
        self.model()
    }

    fn model(&mut self) -> TextModel {
        TextModel::from_frame(self.view.fetch(&mut self.terminal).unwrap())
    }
}

fn at(scalars: usize, utf16: usize) -> TextOffset {
    TextOffset { scalars, utf16 }
}

fn cell(x: u16, y: u32) -> CellPoint {
    CellPoint { x, y }
}

fn rect(x: u16, y: u32, width: u16) -> CellRect {
    CellRect { x, y, width, height: 1 }
}

// The text a listener holding the old one has once it applies the edit, counting in `unit`.
fn applied(old: &TextModel, new: &TextModel, unit: TextUnit) -> String {
    let edit = TextModel::diff(old, new).unwrap();
    let (start, removed, inserted) = (edit.start.get(unit), edit.removed.get(unit), edit.inserted.get(unit));
    [
        old.slice(0, start, unit).unwrap(),
        new.slice(start, start + inserted, unit).unwrap(),
        old.slice(start + removed, old.len().get(unit), unit).unwrap(),
    ]
    .concat()
}

#[test]
fn an_empty_screen_is_one_empty_line_with_the_caret_at_its_start() {
    let mut screen = Screen::new(20, 5);

    let model = screen.model();

    assert_eq!(model.text(), "");
    assert_eq!(model.line_count(), 1);
    assert_eq!(model.len(), at(0, 0));
    assert_eq!(model.caret(), Some(at(0, 0)));
    assert_eq!(model.cell_offset(cell(5, 3)), Some(at(0, 0)));
    assert_eq!(model.cell_at(0, TextUnit::Utf16), Some(rect(0, 0, 1)));
    assert_eq!(model.cell_offset(cell(20, 0)), None);
    assert_eq!(model.cell_offset(cell(0, 5)), None);
}

#[test]
fn a_wide_cell_is_one_character_over_two_cells_and_an_emoji_two_utf16_units() {
    let mut screen = Screen::new(20, 3);

    let model = screen.write("中😀a");

    assert_eq!(model.text(), "中😀a");
    assert_eq!(model.len(), at(3, 4));
    for (x, offset) in [
        (0, at(0, 0)),
        (1, at(0, 0)),
        (2, at(1, 1)),
        (3, at(1, 1)),
        (4, at(2, 3)),
    ] {
        assert_eq!(model.cell_offset(cell(x, 0)), Some(offset), "column {x}");
    }
    assert_eq!(model.cell_offset(cell(5, 0)), Some(at(3, 4)));
    assert_eq!(model.caret(), Some(at(3, 4)));
    assert_eq!(model.cell_at(0, TextUnit::Scalar), Some(rect(0, 0, 2)));
    assert_eq!(model.cell_at(1, TextUnit::Scalar), Some(rect(2, 0, 2)));
    assert_eq!(model.cell_at(2, TextUnit::Utf16), Some(rect(2, 0, 2)));
    assert_eq!(model.cell_at(3, TextUnit::Utf16), Some(rect(4, 0, 1)));
    assert_eq!(model.cell_at(4, TextUnit::Utf16), Some(rect(5, 0, 1)));
    assert_eq!(model.offset(2, TextUnit::Utf16), Some(at(1, 1)));
    assert_eq!(model.offset(2, TextUnit::Scalar), Some(at(2, 3)));
    assert_eq!(model.offset(5, TextUnit::Utf16), None);
}

#[test]
fn combining_marks_join_their_base_in_one_cell() {
    let mut screen = Screen::new(30, 3);
    let line = "Tie\u{302}\u{301}ng Vie\u{323}\u{302}t";

    let model = screen.write(line);

    assert_eq!(model.text(), line);
    assert_eq!(model.len(), at(14, 14));
    assert_eq!(model.caret(), Some(at(14, 14)));
    assert_eq!(model.cell_offset(cell(2, 0)), Some(at(2, 2)));
    assert_eq!(model.cell_offset(cell(3, 0)), Some(at(5, 5)));
    for offset in 2..5 {
        assert_eq!(model.cell_at(offset, TextUnit::Scalar), Some(rect(2, 0, 1)), "{offset}");
    }
    assert_eq!(model.cell_at(5, TextUnit::Utf16), Some(rect(3, 0, 1)));
    assert_eq!(model.slice(2, 5, TextUnit::Utf16), Some("e\u{302}\u{301}"));
}

#[test]
fn each_line_starts_where_its_row_does_in_both_units() {
    let mut screen = Screen::new(20, 4);

    let model = screen.write("a😀\r\n中b\r\nc");

    assert_eq!(model.text(), "a😀\n中b\nc");
    assert_eq!(model.line_count(), 3);
    assert_eq!(model.line_start(1), Some(at(3, 4)));
    assert_eq!(model.line_end(1), Some(at(5, 6)));
    assert_eq!(model.line_start(2), Some(at(6, 7)));
    assert_eq!(model.line_start(3), None);
    assert_eq!(model.line_at(2, TextUnit::Scalar), Some(0));
    assert_eq!(model.line_at(3, TextUnit::Scalar), Some(1));
    assert_eq!(model.line_at(4, TextUnit::Utf16), Some(1));
    assert_eq!(model.line_at(7, TextUnit::Scalar), Some(2));
    assert_eq!(model.line_at(8, TextUnit::Utf16), Some(2));
    assert_eq!(model.line_at(9, TextUnit::Utf16), None);
    assert_eq!(model.slice(3, 5, TextUnit::Scalar), Some("中b"));
    assert_eq!(model.cell_offset(cell(1, 1)), Some(at(3, 4)));
    assert_eq!(model.cell_at(4, TextUnit::Scalar), Some(rect(2, 1, 1)));
}

#[test]
fn trailing_blanks_go_except_the_ones_before_the_caret() {
    let mut screen = Screen::new(20, 4);

    let prompt = screen.write("  x   \r\n$ ");

    assert_eq!(prompt.text(), "  x\n$ ");
    assert_eq!(prompt.caret(), Some(at(6, 6)));
    assert_eq!(prompt.cell_offset(cell(10, 0)), Some(at(3, 3)));
}

#[test]
fn rows_below_both_the_text_and_the_caret_are_left_out() {
    let mut screen = Screen::new(20, 6);

    let two = screen.write("one\r\ntwo");
    let five = screen.write("\x1b[5;3H");

    assert_eq!(two.line_count(), 2);
    assert_eq!(five.text(), "one\ntwo\n\n\n  ");
    assert_eq!(five.line_count(), 5);
    assert_eq!(five.caret(), Some(at(12, 12)));
    assert_eq!(five.cell_offset(cell(0, 5)), Some(five.len()));
}

#[test]
fn a_typed_key_is_one_insert_of_one() {
    let mut screen = Screen::new(20, 4);
    let before = screen.write("$ ");

    let after = screen.write("l");
    let emoji = screen.write("😀");

    assert_eq!(
        TextModel::diff(&before, &after),
        Some(TextEdit {
            start: at(2, 2),
            removed: at(0, 0),
            inserted: at(1, 1),
        })
    );
    assert_eq!(
        TextModel::diff(&after, &emoji),
        Some(TextEdit {
            start: at(3, 3),
            removed: at(0, 0),
            inserted: at(1, 2),
        })
    );
    assert_eq!(TextModel::diff(&after, &after), None);
}

#[test]
fn a_scroll_is_one_edit_that_turns_the_old_text_into_the_new() {
    let mut screen = Screen::new(10, 3);
    let before = screen.write("l0\r\nl1\r\nl😀");

    let after = screen.write("\r\nl3");

    assert_eq!(after.text(), "l1\nl😀\nl3");
    assert_eq!(
        TextModel::diff(&before, &after),
        Some(TextEdit {
            start: at(1, 1),
            removed: at(7, 8),
            inserted: at(7, 8),
        })
    );
    for unit in [TextUnit::Scalar, TextUnit::Utf16] {
        assert_eq!(applied(&before, &after, unit), after.text(), "{unit:?}");
    }
}

#[test]
fn a_range_has_one_rect_per_row_it_touches() {
    let mut screen = Screen::new(20, 3);

    let model = screen.write("ab中\r\ncd");

    assert_eq!(model.rects(1, 5, TextUnit::Scalar), [rect(1, 0, 3), rect(0, 1, 1)]);
    assert_eq!(model.rects(4, 4, TextUnit::Scalar), [rect(0, 1, 1)]);
    assert_eq!(model.rects(3, 4, TextUnit::Scalar), [rect(4, 0, 1)]);
    assert_eq!(model.rects(0, 99, TextUnit::Scalar), []);
}

#[test]
fn the_selection_is_one_range_from_its_first_cell_to_past_its_last() {
    let mut screen = Screen::new(20, 3);
    screen.terminal.write(b"ab\r\ncd");
    screen.terminal.select(cell(1, 0), cell(0, 1), false).unwrap();

    let model = screen.model();

    assert_eq!(model.selection(), Some((at(1, 1), at(4, 4))));
    assert_eq!(screen.write("").selection(), Some((at(1, 1), at(4, 4))));
    screen.terminal.clear_selection();
    assert_eq!(screen.model().selection(), None);
}

#[test]
fn an_offset_between_a_surrogate_pair_s_halves_counts_as_the_character_s_start_everywhere() {
    let mut screen = Screen::new(20, 4);
    let model = screen.write("a😀b");
    let unit = TextUnit::Utf16;

    assert_eq!(model.slice(0, 2, unit), Some("a"));
    assert_eq!(model.rects(0, 2, unit), model.rects(0, 1, unit));
    assert_eq!(model.rects(0, 2, unit), [rect(0, 0, 1)]);
    assert_eq!(model.slice(2, 3, unit), Some("😀"));
    assert_eq!(model.rects(2, 3, unit), [rect(1, 0, 2)]);
    assert_eq!(model.rects(1, 2, unit), model.rects(1, 1, unit));
    assert_eq!(model.offset(2, unit), Some(at(1, 1)));
    assert_eq!(model.cell_at(2, unit), model.cell_at(1, unit));
    assert_eq!(model.line_at(2, unit), model.line_at(1, unit));
}

#[test]
fn a_selection_of_a_wide_character_s_first_cell_holds_the_character_as_the_terminal_s_does() {
    let mut screen = Screen::new(20, 3);
    screen.terminal.write("中b".as_bytes());
    screen.terminal.select(cell(0, 0), cell(0, 0), false).unwrap();

    let model = screen.model();
    let (start, end) = model.selection().unwrap();

    assert_eq!((start, end), (at(0, 0), at(1, 1)));
    assert_eq!(
        model.slice(start.scalars, end.scalars, TextUnit::Scalar),
        screen.terminal.selection_text().as_deref()
    );
}

#[test]
fn a_default_model_is_the_model_of_no_text() {
    let model = TextModel::default();

    assert!(model.is_empty());
    assert_eq!(model.text(), "");
    assert_eq!(model.line_count(), 1);
    assert_eq!(model.line_end(0), Some(at(0, 0)));
    assert_eq!(model.caret(), None);
    assert_eq!(model.cell_offset(cell(0, 0)), None);
    assert_eq!(model.line_start(0), Some(at(0, 0)));
    assert_eq!(model.offset(0, TextUnit::Utf16), Some(at(0, 0)));
    assert_eq!(model.slice(0, 0, TextUnit::Scalar), Some(""));
}

// SGR 8 hides text on screen; the frame keeps it, and a screen reader must not speak it.
#[test]
fn concealed_text_reads_as_blanks_and_is_trimmed_like_them() {
    let mut screen = Screen::new(20, 4);

    let model = screen.write("a\x1b[8msecret\x1b[0mb\r\nc\x1b[8mhidden\x1b[0m\r\n$ ");

    assert_eq!(model.text(), "a      b\nc\n$ ");
    assert_eq!(
        (model.line_start(1), model.line_end(1)),
        (Some(at(9, 9)), Some(at(10, 10)))
    );
}

#[test]
fn with_a_wrap_pending_the_caret_is_past_the_last_cell_the_program_filled() {
    let mut screen = Screen::new(4, 3);

    let model = screen.write("abcd");

    assert_eq!(model.text(), "abcd");
    assert_eq!(model.caret(), Some(at(4, 4)));
}

// With autowrap off the next character overwrites the last cell, so the caret stays on it.
#[test]
fn with_autowrap_off_the_caret_stays_on_the_last_cell_the_next_character_overwrites() {
    let mut screen = Screen::new(4, 3);

    let model = screen.write("\x1b[?7labcd");

    assert_eq!(model.text(), "abcd");
    assert_eq!(model.caret(), Some(at(3, 3)));
}

#[test]
fn a_space_typed_into_a_row_s_last_cell_is_one_insert() {
    let mut screen = Screen::new(4, 3);
    let before = screen.write("abc");

    let after = screen.write(" ");

    assert_eq!(after.text(), "abc ");
    assert_eq!(after.caret(), Some(at(4, 4)));
    assert_eq!(
        TextModel::diff(&before, &after),
        Some(TextEdit {
            start: at(3, 3),
            removed: at(0, 0),
            inserted: at(1, 1),
        })
    );

    // The next character wraps to the next row, and the space before it stays on the row it soft-wraps from.
    let next = screen.write("d");

    assert_eq!(next.text(), "abc \nd");
    assert_eq!(
        TextModel::diff(&after, &next),
        Some(TextEdit {
            start: at(4, 4),
            removed: at(0, 0),
            inserted: at(2, 2),
        })
    );
}
