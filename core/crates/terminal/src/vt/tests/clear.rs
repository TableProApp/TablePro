use super::*;

fn cursor(terminal: &mut Terminal, view: &mut RenderView) -> (u16, u16) {
    let frame = view.fetch(terminal).expect("frame");
    (frame.cursor.x, frame.cursor.y)
}

#[test]
fn a_clear_drops_the_scrollback_and_moves_the_cursor_row_to_the_top() {
    let mut terminal = terminal(20, 5);
    let mut view = RenderView::new(&terminal).expect("view");
    for line in 0..30 {
        terminal.write(format!("l{line}\r\n").as_bytes());
    }
    terminal.write(b"$ ls");
    assert!(terminal.scrollbar().total > 5);

    assert_eq!(terminal.clear(), Clear::Done);

    assert_eq!(viewport_lines(&mut terminal), ["$ ls"]);
    assert_eq!(terminal.text(TextRange::Scrollback), "$ ls");
    assert_eq!(terminal.scrollbar().total, 5);
    assert_eq!(cursor(&mut terminal, &mut view), (4, 0));
    assert_eq!(written(&mut terminal), b"");

    terminal.write(b" -l");
    assert_eq!(viewport_lines(&mut terminal), ["$ ls -l"]);
}

#[test]
fn a_clear_keeps_only_the_cursor_row_when_rows_below_it_hold_text() {
    let mut terminal = terminal(20, 6);
    let mut view = RenderView::new(&terminal).expect("view");
    terminal.write(b"a\r\nb\r\nc\r\nd\x1b[2A\x1b[3G");

    assert_eq!(terminal.clear(), Clear::Done);

    assert_eq!(viewport_lines(&mut terminal), ["b"]);
    assert_eq!(cursor(&mut terminal, &mut view), (2, 0));
}

#[test]
fn a_clear_on_the_top_row_only_drops_the_scrollback_and_the_rows_below() {
    let mut terminal = terminal(20, 4);
    terminal.write(b"top\r\nbelow\x1b[H\x1b[4G");

    assert_eq!(terminal.clear(), Clear::Done);

    assert_eq!(viewport_lines(&mut terminal), ["top"]);
}

#[test]
fn a_clear_returns_the_viewport_to_the_bottom_and_drops_the_selection() {
    let mut terminal = terminal(20, 4);
    for line in 0..20 {
        terminal.write(format!("l{line}\r\n").as_bytes());
    }
    terminal.write(b"$ ");
    terminal.scroll_viewport(ScrollTarget::Top).expect("top");
    terminal.select_all().expect("select");

    assert_eq!(terminal.clear(), Clear::Done);

    let scrollbar = terminal.scrollbar();
    assert_eq!((scrollbar.offset, scrollbar.len, scrollbar.total), (0, 4, 4));
    assert!(!terminal.has_selection());
    assert_eq!(viewport_lines(&mut terminal), ["$"]);
}

#[test]
fn a_clear_waits_while_the_program_s_output_stops_inside_a_sequence() {
    let mut terminal = terminal(20, 4);
    let mut view = RenderView::new(&terminal).expect("view");
    terminal.write(b"old\r\n$ \x1b[3");

    assert_eq!(terminal.clear(), Clear::MidSequence);
    assert_eq!(viewport_lines(&mut terminal), ["old", "$"]);

    let rest = b"1mred\x1b[0m";
    let taken = terminal.write_to_ground(rest);
    assert_eq!(taken, 2);
    assert_eq!(terminal.clear(), Clear::Done);
    terminal.write(&rest[taken..]);

    assert_eq!(viewport_lines(&mut terminal), ["$ red"]);
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(cell(frame, 2, 0).fg, 0xC010_10FF);
}

#[test]
fn writing_to_ground_stops_on_the_byte_that_ends_a_sequence() {
    let mut terminal = terminal(20, 4);

    assert_eq!(terminal.write_to_ground(b"plain"), 0);
    terminal.write(b"plain\x1b]0;a");
    assert_eq!(terminal.write_to_ground(b" long"), 5);
    assert_eq!(terminal.clear(), Clear::MidSequence);
    assert_eq!(terminal.write_to_ground(b" title\x07more"), 7);
    assert_eq!(terminal.clear(), Clear::Done);
    terminal.write(b"more");

    assert_eq!(viewport_lines(&mut terminal), ["plainmore"]);
    assert_eq!(terminal.title(), "a long title");
}

#[test]
fn a_clear_leaves_the_alternate_screen_to_its_program() {
    let mut terminal = terminal(20, 4);
    terminal.write(b"shell\r\n\x1b[?1049h\x1b[Hfull\r\nscreen");

    assert_eq!(terminal.clear(), Clear::AlternateScreen);

    assert_eq!(viewport_lines(&mut terminal), ["full", "screen"]);
}

#[test]
fn a_clear_asked_on_the_alternate_screen_mid_sequence_leaves_the_primary_screen_alone() {
    let mut terminal = terminal(20, 4);
    terminal.write(b"shell\r\n$ \x1b[?1049h\x1b[Hfull\x1b[?1049");

    assert_eq!(terminal.clear(), Clear::AlternateScreen);
    terminal.write(b"l");

    assert_eq!(viewport_lines(&mut terminal), ["shell", "$"]);
}

fn with_history(terminal: &mut Terminal) {
    for line in 0..30 {
        terminal.write(format!("l{line}\r\n").as_bytes());
    }
}

// The screen, the cursor and its pending wrap stay as they were; only the scrollback goes.
fn clears_only_the_scrollback(terminal: &mut Terminal) {
    let mut view = RenderView::new(terminal).expect("view");
    let (_, rows) = terminal.size();
    let screen = viewport_lines(terminal);
    let at = cursor(terminal, &mut view);
    assert!(terminal.scrollbar().total > u64::from(rows));

    assert_eq!(terminal.clear(), Clear::ScrollbackOnly);

    assert_eq!(viewport_lines(terminal), screen);
    assert_eq!(cursor(terminal, &mut view), at);
    assert_eq!(terminal.scrollbar().total, u64::from(rows));
    assert_eq!(written(terminal), b"");
}

#[test]
fn a_clear_in_origin_mode_drops_only_the_scrollback() {
    let mut terminal = terminal(20, 5);
    with_history(&mut terminal);
    terminal.write(b"\x1b[?6h\x1b[3;1H$ ls");

    clears_only_the_scrollback(&mut terminal);

    terminal.write(b" -l");
    assert_eq!(viewport_lines(&mut terminal)[2], "$ ls -l");
}

#[test]
fn a_clear_under_a_scrolling_region_that_starts_below_the_top_row_drops_only_the_scrollback() {
    let mut terminal = terminal(20, 5);
    with_history(&mut terminal);
    terminal.write(b"\x1b[2;5r\x1b[4;1H$ ls");

    clears_only_the_scrollback(&mut terminal);
}

#[test]
fn a_clear_with_the_cursor_below_the_scrolling_region_drops_only_the_scrollback() {
    let mut terminal = terminal(20, 5);
    with_history(&mut terminal);
    terminal.write(b"\x1b[1;3r\x1b[5;1H$ ls");

    clears_only_the_scrollback(&mut terminal);
}

#[test]
fn a_clear_under_left_and_right_margins_drops_only_the_scrollback() {
    let mut terminal = terminal(20, 5);
    with_history(&mut terminal);
    terminal.write(b"\x1b[?69h\x1b[2;15s\x1b[4;3H$ ls");

    clears_only_the_scrollback(&mut terminal);
}

#[test]
fn a_clear_with_a_wrap_pending_at_the_right_margin_keeps_the_row_and_the_wrap() {
    let mut terminal = terminal(20, 5);
    with_history(&mut terminal);
    terminal.write(b"abcdefghijklmnopqrst");

    clears_only_the_scrollback(&mut terminal);

    terminal.write(b"x");
    let lines = viewport_lines(&mut terminal);
    assert_eq!(lines[lines.len() - 2..], ["abcdefghijklmnopqrst", "x"]);
}

// With autowrap off the next character overwrites the last cell whether or not the clear moved the cursor.
#[test]
fn a_clear_with_autowrap_off_at_the_right_margin_clears_the_screen() {
    let mut terminal = terminal(20, 5);
    with_history(&mut terminal);
    terminal.write(b"\x1b[?7labcdefghijklmnopqrst");

    assert_eq!(terminal.clear(), Clear::Done);

    terminal.write(b"x");
    assert_eq!(viewport_lines(&mut terminal), ["abcdefghijklmnopqrsx"]);
}

// Only ED reaches the rows below a region that stops short, and it keeps text protected with SPA and EPA.
#[test]
fn a_clear_under_a_scrolling_region_that_stops_above_the_bottom_row_drops_only_the_scrollback() {
    let mut terminal = terminal(20, 5);
    with_history(&mut terminal);
    terminal.write(b"\x1b[1;4r\x1b[4;1H$ ls");

    clears_only_the_scrollback(&mut terminal);
}

#[test]
fn a_scrolling_region_set_to_the_whole_screen_still_clears_the_screen() {
    let mut terminal = terminal(20, 5);
    with_history(&mut terminal);
    terminal.write(b"\x1b[1;5r\x1b[4;1H$ ls");

    assert_eq!(terminal.clear(), Clear::Done);

    assert_eq!(viewport_lines(&mut terminal), ["$ ls"]);
    assert_eq!(terminal.scrollbar().total, 5);
}

// SPA and EPA (`ESC V`, `ESC W`) protect text from ED in libghostty-vt 1.1.0, and not from DL.
#[test]
fn a_clear_removes_text_the_program_protected_above_and_below_the_cursor_row() {
    let mut terminal = terminal(20, 5);
    terminal.write(b"\x1bVabove\x1bW\r\n$ ls\r\n\x1bVbelow\x1bW\r\nend\x1b[2;5H");

    assert_eq!(terminal.clear(), Clear::Done);

    assert_eq!(viewport_lines(&mut terminal), ["$ ls"]);
}
