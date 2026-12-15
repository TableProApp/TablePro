use super::*;

#[test]
fn a_word_selection_copies_the_word() {
    let mut terminal = terminal(30, 3);
    terminal.write(b"hello world foo");

    assert!(terminal.select_word(CellPoint { x: 7, y: 0 }).expect("word"));

    assert_eq!(terminal.selection_text().as_deref(), Some("world"));
    assert_eq!(terminal.text(TextRange::Selection), "world");
}

#[test]
fn a_line_selection_copies_the_line() {
    let mut terminal = terminal(30, 3);
    terminal.write(b"first line\r\nsecond line");

    assert!(terminal.select_line(CellPoint { x: 3, y: 1 }).expect("line"));

    assert_eq!(terminal.selection_text().as_deref(), Some("second line"));
}

#[test]
fn a_range_across_a_soft_wrap_copies_as_one_line() {
    let mut terminal = terminal(10, 4);
    terminal.write(b"abcdefghijklmnop");

    terminal
        .select(CellPoint { x: 2, y: 0 }, CellPoint { x: 3, y: 1 }, false)
        .expect("select");

    assert_eq!(terminal.selection_text().as_deref(), Some("cdefghijklmn"));
}

#[test]
fn a_range_across_a_hard_break_keeps_the_break() {
    let mut terminal = terminal(10, 4);
    terminal.write(b"abc   \r\ndef");

    terminal
        .select(CellPoint { x: 0, y: 0 }, CellPoint { x: 2, y: 1 }, false)
        .expect("select");

    assert_eq!(terminal.selection_text().as_deref(), Some("abc\ndef"));
}

#[test]
fn select_all_and_clear() {
    let mut terminal = terminal(20, 3);
    terminal.write(b"one\r\ntwo");
    assert!(!terminal.has_selection());

    assert!(terminal.select_all().expect("all"));
    assert_eq!(terminal.selection_text().as_deref(), Some("one\ntwo"));

    terminal.clear_selection();
    assert!(!terminal.has_selection());
    assert_eq!(terminal.selection_text(), None);
}

#[test]
fn a_point_off_the_screen_is_refused() {
    let mut terminal = terminal(10, 3);

    let error = terminal
        .select(CellPoint { x: 0, y: 0 }, CellPoint { x: 0, y: 9 }, false)
        .expect_err("off screen");

    assert_eq!(error.code(), "terminal.invalid_point");
}

#[test]
fn search_counts_matches_and_marks_them_in_the_frame() {
    let mut terminal = terminal(20, 4);
    terminal.write(b"foo bar\r\nbaz foo\r\nFOO");
    let mut view = RenderView::new(&terminal).expect("view");

    let state = terminal.search("foo").expect("search");
    assert_eq!(
        state,
        SearchState {
            total: 3,
            selected: None
        }
    );
    let frame = view.fetch(&mut terminal).expect("frame");
    let marked = |frame: &Frame, x, y| cell(frame, x, y).flags & FrameCell::SEARCH_MATCH != 0;
    assert!((0..3).all(|x| marked(frame, x, 0)));
    assert!(!marked(frame, 3, 0));
    assert!((4..7).all(|x| marked(frame, x, 1)));
    assert!(frame.row_data()[0].dirty() && frame.row_data()[1].dirty());

    let found = terminal
        .search_step(SearchDirection::Older)
        .expect("step")
        .expect("a match");
    assert_eq!((found.index, found.total), (0, 3));
    assert_eq!(found.start, Some(CellPoint { x: 0, y: 2 }));
    assert_eq!(found.end, Some(CellPoint { x: 2, y: 2 }));
    let frame = view.fetch(&mut terminal).expect("frame");
    let current = |frame: &Frame, x, y| cell(frame, x, y).flags & FrameCell::SEARCH_CURRENT != 0;
    assert!((0..3).all(|x| current(frame, x, 2)));
    assert!(!current(frame, 0, 0));

    terminal.clear_search();
    let frame = view.fetch(&mut terminal).expect("frame");
    assert!(
        frame
            .cells()
            .iter()
            .all(|cell| cell.flags & FrameCell::SEARCH_MATCH == 0)
    );
}

#[test]
fn a_wrapped_match_whose_start_scrolled_away_stays_marked_where_it_shows() {
    let mut terminal = terminal(10, 3);
    terminal.write(b"1234567needle\r\nx\r\ny");
    let mut view = RenderView::new(&terminal).expect("view");

    assert_eq!(terminal.search("needle").expect("search").total, 1);

    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.row_string(0).trim_end(), "dle");
    let marked = |frame: &Frame, x, y| cell(frame, x, y).flags & FrameCell::SEARCH_MATCH != 0;
    assert!((0..3).all(|x| marked(frame, x, 0)));
    assert!(!marked(frame, 3, 0));
}

#[test]
fn stepping_to_a_match_in_scrollback_scrolls_it_into_view() {
    let mut terminal = terminal(20, 4);
    for line in 0..50 {
        let text = if line == 5 {
            "the needle".to_owned()
        } else {
            format!("hay {line}")
        };
        terminal.write(format!("{text}\r\n").as_bytes());
    }
    let mut view = RenderView::new(&terminal).expect("view");
    assert_eq!(terminal.search("needle").expect("search").total, 1);
    let bottom = view.fetch(&mut terminal).expect("frame").scrollbar;

    let found = terminal
        .search_step(SearchDirection::Older)
        .expect("step")
        .expect("a match");

    let frame = view.fetch(&mut terminal).expect("frame");
    assert!(frame.scrollbar.offset < bottom.offset);
    let start = found.start.expect("visible");
    let y = u16::try_from(start.y).expect("row");
    assert_eq!(frame.row_string(y).trim_end(), "the needle");
    assert_ne!(cell(frame, start.x, y).flags & FrameCell::SEARCH_CURRENT, 0);
    assert_eq!(
        terminal.search_state(),
        SearchState {
            total: 1,
            selected: Some(0)
        }
    );
}

#[test]
fn an_empty_needle_clears_the_search() {
    let mut terminal = terminal(20, 4);
    terminal.write(b"abc");
    terminal.search("abc").expect("search");

    assert_eq!(terminal.search("").expect("clear"), SearchState::default());
    assert_eq!(terminal.search_state().total, 0);
    assert_eq!(terminal.search_step(SearchDirection::Newer).expect("step"), None);
}

fn numbered(terminal: &mut Terminal, lines: std::ops::Range<u32>) {
    for line in lines {
        terminal.write(format!("\r\nline{line:02}").as_bytes());
    }
}

#[test]
fn a_drag_keeps_its_first_cell_on_its_content_while_the_viewport_scrolls() {
    let mut terminal = terminal(10, 3);
    terminal.write(b"line00");
    numbered(&mut terminal, 1..10);
    assert_eq!(viewport_lines(&mut terminal), ["line07", "line08", "line09"]);

    terminal.begin_selection(CellPoint { x: 3, y: 1 }).expect("begin");
    terminal.scroll_viewport(ScrollTarget::Delta(-4)).expect("scroll");
    assert_eq!(viewport_lines(&mut terminal), ["line03", "line04", "line05"]);
    assert!(
        terminal
            .extend_selection(CellPoint { x: 4, y: 0 }, false)
            .expect("extend")
    );

    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("03\nline04\nline05\nline06\nline07\nline")
    );
}

#[test]
fn a_drag_keeps_its_first_cell_while_output_scrolls_the_screen() {
    let mut terminal = terminal(10, 3);
    terminal.write(b"line00");
    numbered(&mut terminal, 1..3);

    terminal.begin_selection(CellPoint { x: 0, y: 0 }).expect("begin");
    numbered(&mut terminal, 3..5);
    assert_eq!(viewport_lines(&mut terminal), ["line02", "line03", "line04"]);
    assert!(
        terminal
            .extend_selection(CellPoint { x: 5, y: 0 }, false)
            .expect("extend")
    );

    assert_eq!(terminal.selection_text().as_deref(), Some("line00\nline01\nline02"));
}

#[test]
fn an_extend_with_no_drag_selects_nothing_and_an_ended_drag_keeps_its_selection() {
    let mut terminal = terminal(10, 3);
    terminal.write(b"one\r\ntwo");

    assert!(
        !terminal
            .extend_selection(CellPoint { x: 2, y: 1 }, false)
            .expect("extend")
    );
    assert!(!terminal.has_selection());

    terminal.begin_selection(CellPoint { x: 0, y: 0 }).expect("begin");
    assert!(
        terminal
            .extend_selection(CellPoint { x: 2, y: 1 }, false)
            .expect("extend")
    );
    terminal.end_selection();
    assert_eq!(terminal.selection_text().as_deref(), Some("one\ntwo"));
    assert!(
        !terminal
            .extend_selection(CellPoint { x: 0, y: 1 }, false)
            .expect("extend")
    );
    assert_eq!(terminal.selection_text().as_deref(), Some("one\ntwo"));
}

#[test]
fn a_new_drag_clears_the_selection_and_another_select_ends_the_drag() {
    let mut terminal = terminal(20, 3);
    terminal.write(b"hello world");
    assert!(terminal.select_all().expect("all"));

    terminal.begin_selection(CellPoint { x: 0, y: 0 }).expect("begin");
    assert!(!terminal.has_selection());

    assert!(terminal.select_word(CellPoint { x: 7, y: 0 }).expect("word"));
    assert!(
        !terminal
            .extend_selection(CellPoint { x: 2, y: 0 }, false)
            .expect("extend")
    );
    assert_eq!(terminal.selection_text().as_deref(), Some("world"));
}

#[test]
fn a_drag_begun_on_the_primary_screen_ends_when_a_program_takes_the_alternate_one() {
    let mut terminal = terminal(10, 3);
    terminal.write(b"one\r\ntwo");
    terminal.begin_selection(CellPoint { x: 0, y: 0 }).expect("begin");
    assert!(
        terminal
            .extend_selection(CellPoint { x: 1, y: 1 }, false)
            .expect("extend")
    );

    terminal.write(b"\x1b[?1049hfull");

    assert!(
        !terminal
            .extend_selection(CellPoint { x: 2, y: 0 }, false)
            .expect("extend")
    );
    assert!(!terminal.has_selection());
    assert!(
        !terminal
            .extend_selection(CellPoint { x: 2, y: 0 }, false)
            .expect("extend")
    );
}

#[test]
fn a_drag_whose_first_cell_left_the_scrollback_ends() {
    let mut terminal = Terminal::new(10, 3, 0).expect("terminal");
    terminal.write(b"line00");
    terminal.begin_selection(CellPoint { x: 0, y: 0 }).expect("begin");

    numbered(&mut terminal, 1..5000);

    assert!(
        !terminal
            .extend_selection(CellPoint { x: 0, y: 2 }, false)
            .expect("extend")
    );
    assert!(!terminal.has_selection());
}

#[test]
fn a_drag_cannot_begin_off_the_screen() {
    let mut terminal = terminal(10, 3);

    let error = terminal
        .begin_selection(CellPoint { x: 0, y: 9 })
        .expect_err("off screen");

    assert_eq!(error.code(), "terminal.invalid_point");
}

#[test]
fn ending_a_drag_whose_first_cell_was_trimmed_since_the_last_extend_clears_the_selection() {
    let mut terminal = Terminal::new(10, 3, 0).expect("terminal");
    terminal.write(b"original");
    terminal.begin_selection(CellPoint { x: 0, y: 0 }).expect("begin");
    assert!(
        terminal
            .extend_selection(CellPoint { x: 7, y: 0 }, false)
            .expect("extend")
    );

    numbered(&mut terminal, 1..5000);

    assert!(!terminal.end_selection());
    assert!(!terminal.has_selection());
    assert!(terminal.end_selection(), "no drag under way leaves the selection alone");
}

#[test]
fn a_drag_begun_on_the_primary_screen_keeps_its_content_through_a_round_trip_to_the_alternate_one() {
    let mut terminal = terminal(10, 3);
    terminal.write(b"one\r\ntwo");
    terminal.begin_selection(CellPoint { x: 0, y: 0 }).expect("begin");

    terminal.write(b"\x1b[?1049hfull\x1b[?1049l");

    assert!(
        terminal
            .extend_selection(CellPoint { x: 2, y: 1 }, false)
            .expect("extend")
    );
    assert!(terminal.end_selection());
    assert_eq!(terminal.selection_text().as_deref(), Some("one\ntwo"));
}

// A program clears the alternate screen each time it enters, so a drag there starts at the cell it began on.
#[test]
fn a_drag_on_the_alternate_screen_starts_at_its_viewport_cell() {
    let mut terminal = terminal(10, 3);
    terminal.write(b"\x1b[?1049hfirst");
    terminal.begin_selection(CellPoint { x: 0, y: 0 }).expect("begin");

    terminal.write(b"\x1b[?1049l\x1b[?1049h\x1b[Hagain");

    assert!(
        terminal
            .extend_selection(CellPoint { x: 4, y: 0 }, false)
            .expect("extend")
    );
    assert_eq!(terminal.selection_text().as_deref(), Some("again"));
    terminal.write(b"\x1b[?1049l");
    assert!(
        !terminal
            .extend_selection(CellPoint { x: 4, y: 0 }, false)
            .expect("extend")
    );
}

// A resize restarts the search's read of the scrollback, so the count is either right or says more is to come.
#[test]
fn a_search_restarted_by_a_resize_says_it_is_pending_until_the_count_is_back() {
    let mut terminal = terminal(80, 4);
    terminal.write(b"the needle");
    numbered(&mut terminal, 0..8500);
    assert_eq!(terminal.search("needle").expect("search").total, 1);
    assert!(!terminal.search_pending());

    terminal.resize(79, 4, 10, 20).expect("resize");
    let mut state = terminal.search_state();
    assert!(
        state.total == 1 || terminal.search_pending(),
        "{state:?} with nothing pending"
    );
    for _ in 0..1000 {
        if !terminal.search_pending() {
            break;
        }
        state = terminal.search_state();
    }

    assert!(!terminal.search_pending());
    assert_eq!(state.total, 1);
}

// libghostty resolves a viewport row below the grid while the viewport is scrolled into history.
#[test]
fn a_drag_and_a_selection_refuse_a_point_below_the_scrolled_viewport() {
    let mut terminal = terminal(10, 3);
    terminal.write(b"line00");
    numbered(&mut terminal, 1..10);
    terminal.scroll_viewport(ScrollTarget::Delta(-4)).expect("scroll");

    let below = CellPoint { x: 0, y: 3 };
    assert_eq!(
        terminal.begin_selection(below).expect_err("below").code(),
        "terminal.invalid_point"
    );
    let inside = CellPoint { x: 0, y: 0 };
    assert_eq!(
        terminal.select(inside, below, false).expect_err("below").code(),
        "terminal.invalid_point"
    );
    terminal.begin_selection(inside).expect("begin");
    assert_eq!(
        terminal.extend_selection(below, false).expect_err("below").code(),
        "terminal.invalid_point"
    );
}

// A step after a resize restarts the search too, and the state reads the library's own status, not a cached one.
#[test]
fn a_step_after_a_resize_leaves_the_search_pending_until_it_catches_up() {
    let mut terminal = terminal(80, 4);
    terminal.write(b"the needle");
    numbered(&mut terminal, 0..8500);
    assert_eq!(terminal.search("needle").expect("search").total, 1);

    terminal.resize(79, 4, 10, 20).expect("resize");
    terminal.search_step(SearchDirection::Older).expect("step");
    let mut state = terminal.search_snapshot();
    assert!(
        state.total == 1 || terminal.search_pending(),
        "{state:?} with nothing pending"
    );
    for _ in 0..1000 {
        if !terminal.search_pending() {
            break;
        }
        state = terminal.search_state();
    }

    assert!(!terminal.search_pending());
    assert_eq!(state.total, 1);
}
