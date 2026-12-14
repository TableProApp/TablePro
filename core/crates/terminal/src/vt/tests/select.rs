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
