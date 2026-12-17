use super::*;

const FG: u32 = 0xD0D0_D0FF;
const BG: u32 = 0x1010_10FF;

#[test]
fn cells_resolve_sgr_colors_and_the_theme_defaults() {
    let mut terminal = terminal(20, 3);
    let mut view = RenderView::new(&terminal).expect("view");

    terminal.write(b"a\x1b[31mb\x1b[38;2;10;20;30mc\x1b[0m\x1b[7md\x1b[0m\x1b[44me\x1b[0m\x1b[2mf");
    let frame = view.fetch(&mut terminal).expect("frame");

    assert_eq!((frame.foreground, frame.background), (FG, BG));
    assert_eq!((cell(frame, 0, 0).fg, cell(frame, 0, 0).bg), (FG, BG));
    assert_eq!(cell(frame, 1, 0).fg, 0xC010_10FF);
    assert_eq!(cell(frame, 2, 0).fg, 0x0A14_1EFF);
    let inverse = cell(frame, 3, 0);
    assert_eq!((inverse.fg, inverse.bg), (BG, FG));
    assert_ne!(inverse.flags & FrameCell::INVERSE, 0);
    assert_eq!(cell(frame, 4, 0).bg, 0x1010_C0FF);
    let faint = cell(frame, 5, 0);
    assert_eq!(faint.fg, 0x7070_70FF);
    assert_ne!(faint.flags & FrameCell::FAINT, 0);
    assert_eq!(frame.cursor.color, 0xFF80_00FF);
}

#[test]
fn style_flags_and_underline_kinds_reach_the_cell() {
    let mut terminal = terminal(20, 3);
    let mut view = RenderView::new(&terminal).expect("view");

    terminal.write(
        b"\x1b[1;3ma\x1b[0m\x1b[4:3;58;2;1;2;3mb\x1b[0m\x1b[9;53mc\x1b[0m\x1b]8;;https://x.test\x1b\\d\x1b]8;;\x1b\\",
    );
    let frame = view.fetch(&mut terminal).expect("frame");

    assert_eq!(
        cell(frame, 0, 0).flags & (FrameCell::BOLD | FrameCell::ITALIC),
        FrameCell::BOLD | FrameCell::ITALIC
    );
    assert_eq!(cell(frame, 1, 0).underline(), Underline::Curly);
    assert_eq!(cell(frame, 1, 0).underline_color, 0x0102_03FF);
    assert_eq!(cell(frame, 0, 0).underline(), Underline::None);
    let struck = cell(frame, 2, 0).flags;
    assert_ne!(struck & FrameCell::STRIKETHROUGH, 0);
    assert_ne!(struck & FrameCell::OVERLINE, 0);
    assert_ne!(cell(frame, 3, 0).flags & FrameCell::HYPERLINK, 0);
    assert_eq!(cell(frame, 0, 0).flags & FrameCell::HYPERLINK, 0);
}

#[test]
fn wide_characters_take_two_cells_and_a_spacer() {
    let mut terminal = terminal(20, 3);
    let mut view = RenderView::new(&terminal).expect("view");

    terminal.write("中😀a".as_bytes());
    let frame = view.fetch(&mut terminal).expect("frame");

    let widths: Vec<u8> = frame.row_cells(0).iter().take(6).map(|cell| cell.width).collect();
    assert_eq!(widths, [2, 0, 2, 0, 1, 1]);
    assert_eq!(cell_text(frame, 0, 0), "中");
    assert_eq!(cell_text(frame, 1, 0), "");
    assert_eq!(cell_text(frame, 2, 0), "😀");
    assert_eq!(cell_text(frame, 4, 0), "a");
    assert_eq!(cell_text(frame, 5, 0), "");
    assert_eq!(frame.cursor.x, 5);
}

#[test]
fn a_vietnamese_line_keeps_its_combining_marks_in_one_cell() {
    let mut terminal = terminal(30, 3);
    let mut view = RenderView::new(&terminal).expect("view");
    let line = "Tie\u{302}\u{301}ng Vie\u{323}\u{302}t";

    terminal.write(line.as_bytes());
    let frame = view.fetch(&mut terminal).expect("frame");

    assert_eq!(cell_text(frame, 2, 0), "e\u{302}\u{301}");
    assert_eq!(cell(frame, 2, 0).width, 1);
    assert_eq!(cell_text(frame, 3, 0), "n");
    assert_eq!(cell_text(frame, 8, 0), "e\u{323}\u{302}");
    assert_eq!(frame.row_string(0).trim_end(), line);
    assert_eq!(viewport_lines(&mut terminal), [line]);
}

// With autowrap off (`CSI ? 7 l`) the next character overwrites the row's last cell, so no wrap is pending there.
#[test]
fn a_full_row_leaves_a_wrap_pending_only_with_autowrap_on() {
    let cursor = |terminal: &mut Terminal| {
        let mut view = RenderView::new(terminal).expect("view");
        view.fetch(terminal).expect("frame").cursor
    };
    let mut wrapping = terminal(4, 3);
    wrapping.write(b"abcd");
    let mut overwriting = terminal(4, 3);
    overwriting.write(b"\x1b[?7labcd");

    let (wraps, overwrites) = (cursor(&mut wrapping), cursor(&mut overwriting));

    assert_eq!((wraps.x, wraps.pending_wrap), (3, true));
    assert_eq!((overwrites.x, overwrites.pending_wrap), (3, false));
    overwriting.write(b"e");
    assert_eq!(viewport_lines(&mut overwriting), ["abce"]);
}

#[test]
fn the_cursor_follows_position_and_decscusr() {
    let mut terminal = terminal(20, 5);
    let mut view = RenderView::new(&terminal).expect("view");

    terminal.write(b"abc\r\nde");
    let cursor = view.fetch(&mut terminal).expect("frame").cursor;
    assert_eq!(
        (cursor.x, cursor.y, cursor.style, cursor.visible, cursor.in_viewport),
        (2, 1, CursorStyle::Block, true, true)
    );

    terminal.write(b"\x1b[5 q");
    let cursor = view.fetch(&mut terminal).expect("frame").cursor;
    assert_eq!((cursor.style, cursor.blinking), (CursorStyle::Bar, true));

    terminal.write(b"\x1b[4 q\x1b[?25l");
    let cursor = view.fetch(&mut terminal).expect("frame").cursor;
    assert_eq!(
        (cursor.style, cursor.blinking, cursor.visible),
        (CursorStyle::Underline, false, false)
    );
}

#[test]
fn generation_bumps_only_on_change_and_dirty_rows_clear_after_a_fetch() {
    let mut terminal = terminal(20, 5);
    terminal.write(b"one\r\ntwo\r\nthree");
    let mut view = RenderView::new(&terminal).expect("view");

    let frame = view.fetch(&mut terminal).expect("frame");
    let first = frame.generation;
    assert!(frame.full_redraw);
    assert!(frame.row_data().iter().all(FrameRow::dirty));
    let ids: Vec<[u64; 2]> = frame.row_data().iter().map(|row| row.id).collect();

    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.generation, first);
    assert!(!frame.full_redraw);
    assert!(!frame.row_data().iter().any(FrameRow::dirty));

    terminal.write(b"!");
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.generation, first + 1);
    assert!(!frame.full_redraw);
    let dirty: Vec<bool> = frame.row_data().iter().map(FrameRow::dirty).collect();
    assert_eq!(dirty, [false, false, true, false, false]);
    assert_eq!(frame.row_string(2).trim_end(), "three!");
    assert_eq!(frame.row_string(0).trim_end(), "one");
    assert_eq!(frame.row_data().iter().map(|row| row.id).collect::<Vec<_>>(), ids);
}

#[test]
fn clean_rows_keep_their_text_when_another_row_changes() {
    let mut terminal = terminal(10, 4);
    terminal.write("中a\r\nb😀\r\nc".as_bytes());
    let mut view = RenderView::new(&terminal).expect("view");
    view.fetch(&mut terminal).expect("frame");

    terminal.write("é".as_bytes());
    let frame = view.fetch(&mut terminal).expect("frame");

    assert!(!frame.full_redraw);
    assert_eq!(frame.row_string(0).trim_end(), "中a");
    assert_eq!(frame.row_string(1).trim_end(), "b😀");
    assert_eq!(frame.row_string(2).trim_end(), "cé");
    assert_eq!(cell_text(frame, 1, 1), "😀");
}

#[test]
fn a_fetch_after_heavy_output_reuses_its_buffers() {
    let mut terminal = terminal(80, 24);
    let mut view = RenderView::new(&terminal).expect("view");
    let mut line = 0;
    let mut output = |terminal: &mut Terminal, lines: usize| {
        for _ in 0..lines {
            terminal.write(format!("line {line:05} \x1b[31mred\x1b[0m e\u{301} 中\r\n").as_bytes());
            line += 1;
        }
    };
    // The two text buffers swap on every fetch, so their capacities are compared as a pair.
    let capacities = |view: &RenderView| {
        let mut caps = view.capacities();
        caps[2..4].sort_unstable();
        caps
    };
    output(&mut terminal, 10_000);
    view.fetch(&mut terminal).expect("frame");
    output(&mut terminal, 100);
    view.fetch(&mut terminal).expect("frame");
    let warm = capacities(&view);

    for round in 0..20 {
        output(&mut terminal, 100);
        let frame = view.fetch(&mut terminal).expect("frame");
        assert!(frame.row_string(22).starts_with("line "));
        assert_eq!(capacities(&view), warm, "round {round}");
    }
}

#[test]
fn a_terminal_has_one_render_view_at_a_time() {
    let mut terminal = terminal(20, 5);
    let mut other = super::terminal(20, 5);
    let view = RenderView::new(&terminal).expect("view");

    assert_eq!(RenderView::new(&terminal).err(), Some(VtError::ViewInUse));
    drop(view);
    let mut view = RenderView::new(&terminal).expect("view after drop");
    assert_eq!(view.update(&mut other).err(), Some(VtError::WrongTerminal));
    assert!(view.update(&mut terminal).is_ok());
}

#[test]
fn update_and_frame_split_around_the_lock() {
    let mut terminal = terminal(20, 5);
    let mut view = RenderView::new(&terminal).expect("view");

    terminal.write(b"before");
    view.update(&mut terminal).expect("update");
    terminal.write(b" after");
    let frame = view.frame().expect("frame");

    assert_eq!(frame.row_string(0).trim_end(), "before");
    assert_eq!(
        view.fetch(&mut terminal).expect("frame").row_string(0).trim_end(),
        "before after"
    );
}

#[test]
fn the_selection_shows_as_a_row_span() {
    let mut terminal = terminal(20, 3);
    terminal.write(b"hello world");
    let mut view = RenderView::new(&terminal).expect("view");
    view.fetch(&mut terminal).expect("frame");

    terminal
        .select(CellPoint { x: 2, y: 0 }, CellPoint { x: 6, y: 0 }, false)
        .expect("select");
    let frame = view.fetch(&mut terminal).expect("frame");

    assert_eq!(frame.row_data()[0].selection(), Some((2, 7)));
    assert!(frame.row_data()[0].dirty());
    assert_eq!(frame.row_data()[1].selection(), None);
}

#[test]
fn the_frame_names_the_screen_its_rows_belong_to() {
    let mut terminal = terminal(20, 4);
    terminal.write(b"shell\r\n");
    let mut view = RenderView::new(&terminal).expect("view");
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.screen, Frame::PRIMARY);
    let generation = frame.generation;

    terminal.write(b"\x1b[?1049hpager");
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.screen, Frame::ALTERNATE);
    assert!(frame.generation > generation);
    assert_eq!(frame.row_string(1).trim_end(), "pager");

    terminal.write(b"\x1b[?1049l");
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.screen, Frame::PRIMARY);
    assert_eq!(frame.row_string(0).trim_end(), "shell");
}

#[test]
fn row_and_cell_records_have_no_padding() {
    assert_eq!(size_of::<FrameRow>(), 32);
    assert_eq!(align_of::<FrameRow>(), 8);
    assert_eq!(std::mem::offset_of!(FrameRow, y), 16);
    assert_eq!(std::mem::offset_of!(FrameRow, selection_end), 28);
    assert_eq!(size_of::<FrameCell>(), 20);
    assert_eq!(align_of::<FrameCell>(), 4);
    assert_eq!(std::mem::offset_of!(FrameCell, flags), 16);
    assert_eq!(std::mem::offset_of!(FrameCell, width), 18);
}

#[test]
fn one_osc_8_link_has_one_id_on_each_of_its_cells_and_names_its_uri() {
    let mut terminal = terminal(20, 3);
    let mut view = RenderView::new(&terminal).expect("view");

    terminal.write(
        "a\x1b]8;;https://one.test\x1b\\bc\x1b]8;;\x1b\\d\x1b]8;id=x;mailto:tp@one.test\x1b\\中\x1b]8;;\x1b\\\r\n\
         \x1b]8;;https://one.test\x1b\\e\x1b]8;;\x1b\\"
            .as_bytes(),
    );
    let frame = view.fetch(&mut terminal).expect("frame");

    assert_eq!(frame.links().len(), frame.cells().len());
    let first = frame.link_at(1, 0);
    assert_ne!(first, 0);
    assert_eq!(frame.link_at(2, 0), first);
    assert_eq!(frame.link_at(0, 1), first);
    assert_eq!(frame.link_uri(first), Some("https://one.test"));
    let second = frame.link_at(4, 0);
    assert_ne!(second, 0);
    assert_ne!(second, first);
    assert_eq!(frame.link_at(5, 0), second, "the wide character's right half");
    assert_eq!(frame.link_uri(second), Some("mailto:tp@one.test"));
    assert_eq!(frame.link_count(), 2);
    for (x, y) in [(0, 0), (3, 0), (6, 0), (1, 1), (0, 2)] {
        assert_eq!(frame.link_at(x, y), 0, "({x}, {y})");
    }
    assert_eq!(frame.link_at(20, 0), 0);
    assert_eq!(frame.link_uri(0), None);
    assert_eq!(frame.link_uri(3), None);
}

#[test]
fn a_frame_with_no_link_carries_none_and_a_link_written_later_moves_the_generation() {
    let mut terminal = terminal(20, 3);
    let mut view = RenderView::new(&terminal).expect("view");

    terminal.write(b"plain");
    let before = view.fetch(&mut terminal).expect("frame").generation;
    assert!(view.last().expect("packed").links().is_empty());
    assert_eq!(view.last().expect("packed").link_count(), 0);

    terminal.write(b"\x1b]8;;https://two.test\x1b\\x\x1b]8;;\x1b\\");
    let frame = view.fetch(&mut terminal).expect("frame");

    assert!(frame.generation > before);
    assert_eq!(frame.link_uri(frame.link_at(5, 0)), Some("https://two.test"));
}

#[test]
fn a_render_view_has_no_last_frame_until_it_packs_one() {
    let mut terminal = terminal(20, 3);
    let mut view = RenderView::new(&terminal).expect("view");
    assert!(view.last().is_none());

    terminal.write(b"seen");
    let generation = view.fetch(&mut terminal).expect("frame").generation;

    let last = view.last().expect("packed");
    assert_eq!(last.generation, generation);
    assert_eq!(last.row_string(0).trim_end(), "seen");
}
