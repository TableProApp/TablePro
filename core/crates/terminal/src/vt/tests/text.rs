use super::*;

#[test]
fn written_text_reads_back_through_text() {
    let mut terminal = terminal(40, 5);

    terminal.write(b"hello \x1b[1mworld\x1b[0m\r\nsecond line");

    assert_eq!(viewport_lines(&mut terminal), ["hello world", "second line"]);
    assert_eq!(terminal.text(TextRange::Scrollback), "hello world\nsecond line");
}

#[test]
fn scrollback_text_holds_rows_that_left_the_screen() {
    let mut terminal = terminal(20, 3);

    for line in 0..10 {
        terminal.write(format!("line {line}\r\n").as_bytes());
    }

    let all = terminal.text(TextRange::Scrollback);
    assert!(all.starts_with("line 0\nline 1\n"), "{all:?}");
    assert!(all.ends_with("line 9"), "{all:?}");
    assert_eq!(viewport_lines(&mut terminal), ["line 8", "line 9"]);
}

#[test]
fn resize_reflows_a_wrapped_line() {
    let mut terminal = terminal(10, 5);
    terminal.write(b"abcdefghijklmno");
    assert_eq!(viewport_lines(&mut terminal), ["abcdefghij", "klmno"]);

    terminal.resize(20, 5, 10, 20).expect("resize");
    assert_eq!(viewport_lines(&mut terminal), ["abcdefghijklmno"]);
    assert_eq!(terminal.size(), (20, 5));

    terminal.resize(5, 5, 10, 20).expect("resize");
    assert_eq!(viewport_lines(&mut terminal), ["abcde", "fghij", "klmno"]);
}

#[test]
fn resize_refuses_an_empty_grid() {
    let mut terminal = terminal(10, 5);

    let error = terminal.resize(0, 5, 10, 20).expect_err("zero columns");

    assert_eq!(error, VtError::InvalidSize { cols: 0, rows: 5 });
    assert_eq!(terminal.size(), (10, 5));
}

#[test]
fn scroll_viewport_moves_the_frame_and_the_scrollbar() {
    let mut terminal = terminal(20, 5);
    for line in 0..20 {
        terminal.write(format!("l{line}\r\n").as_bytes());
    }
    let mut view = RenderView::new(&terminal).expect("view");
    let bottom = terminal.scrollbar();
    assert_eq!(bottom.len, 5);
    assert_eq!(bottom.offset + bottom.len, bottom.total);

    terminal.scroll_viewport(ScrollTarget::Top).expect("top");
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.row_string(0).trim_end(), "l0");
    assert_eq!(frame.scrollbar.offset, 0);
    assert_eq!(frame.scrollbar.total, bottom.total);

    terminal.scroll_viewport(ScrollTarget::Delta(2)).expect("delta");
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.row_string(0).trim_end(), "l2");
    assert_eq!(frame.scrollbar.offset, 2);

    terminal.scroll_viewport(ScrollTarget::Row(7)).expect("row");
    assert_eq!(view.fetch(&mut terminal).expect("frame").row_string(0).trim_end(), "l7");

    terminal.scroll_viewport(ScrollTarget::Bottom).expect("bottom");
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.scrollbar, bottom);
    assert_eq!(frame.row_string(3).trim_end(), "l19");
}

#[test]
fn modes_follow_what_the_program_sets() {
    let mut terminal = terminal(20, 5);
    for mode in [
        Mode::CursorKeys,
        Mode::BracketedPaste,
        Mode::MouseNormal,
        Mode::FocusEvents,
        Mode::AltScreen,
    ] {
        assert!(!terminal.mode(mode), "{mode:?}");
    }
    assert!(terminal.mode(Mode::CursorVisible));

    terminal.write(b"\x1b[?1h\x1b[?2004h\x1b[?1000h\x1b[?1004h\x1b[?1049h\x1b[?25l");

    for mode in [
        Mode::CursorKeys,
        Mode::BracketedPaste,
        Mode::MouseNormal,
        Mode::FocusEvents,
        Mode::AltScreen,
    ] {
        assert!(terminal.mode(mode), "{mode:?}");
    }
    assert!(!terminal.mode(Mode::CursorVisible));
    assert!(terminal.mouse_tracking());
}

#[test]
fn reset_clears_the_screen_and_the_modes() {
    let mut terminal = terminal(20, 5);
    terminal.write(b"text\x1b[?2004h");

    terminal.reset();

    assert_eq!(terminal.text(TextRange::Scrollback), "");
    assert!(!terminal.mode(Mode::BracketedPaste));
}
