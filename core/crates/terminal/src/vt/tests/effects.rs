use super::*;

#[test]
fn title_and_bell_arrive_in_order() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b]0;build logs\x07\x07");

    assert_eq!(
        terminal.take_effects(),
        [Effect::Title("build logs".into()), Effect::Bell]
    );
    assert_eq!(terminal.title(), "build logs");
    assert!(terminal.take_effects().is_empty());
}

#[test]
fn osc_7_hands_over_the_raw_uri() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b]7;file://host/tmp/a%20b\x1b\\");

    assert_eq!(
        terminal.take_effects(),
        [Effect::WorkingDirectory("file://host/tmp/a%20b".into())]
    );
    assert_eq!(terminal.working_directory(), "file://host/tmp/a%20b");
}

#[test]
fn a_device_attributes_query_gets_a_reply_to_write_back() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b[c");

    assert_eq!(written(&mut terminal), b"\x1b[?62;22c");
}

#[test]
fn in_band_size_reports_carry_the_geometry() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b[?2048h");
    assert_eq!(written(&mut terminal), b"\x1b[48;5;20;100;200t");

    terminal.resize(30, 6, 8, 16).expect("resize");
    assert_eq!(written(&mut terminal), b"\x1b[48;6;30;96;240t");
}

#[test]
fn the_color_scheme_query_answers_from_the_theme() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"\x1b[?996n");
    assert_eq!(written(&mut terminal), b"\x1b[?997;1n");

    let light = Theme {
        background: Rgb::new(0xFA, 0xFA, 0xFA),
        foreground: Rgb::new(0x20, 0x20, 0x20),
        ..THEME
    };
    terminal.set_theme(&light).expect("theme");
    terminal.write(b"\x1b[?996n");
    assert_eq!(written(&mut terminal), b"\x1b[?997;2n");
}

#[test]
fn a_full_reset_from_the_program_is_reported() {
    let mut terminal = terminal(20, 5);

    terminal.write(b"abc\x1bc");

    assert_eq!(terminal.take_effects(), [Effect::Reset]);
}

#[test]
fn a_render_hold_freezes_the_frame_until_it_ends() {
    let mut terminal = terminal(20, 5);
    let mut view = RenderView::new(&terminal).expect("view");
    let before = view.fetch(&mut terminal).expect("frame").generation;

    terminal.write(b"\x1b[?2026hhidden");
    assert_eq!(terminal.take_effects(), [Effect::RenderHold(true)]);
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.generation, before);
    assert_eq!(frame.row_string(0).trim_end(), "");

    terminal.write(b"\x1b[?2026l");
    assert_eq!(terminal.take_effects(), [Effect::RenderHold(false)]);
    let frame = view.fetch(&mut terminal).expect("frame");
    assert!(frame.generation > before);
    assert_eq!(frame.row_string(0).trim_end(), "hidden");
}

#[test]
fn the_owner_can_release_a_hold_whose_program_is_gone() {
    let mut terminal = terminal(20, 5);
    let mut view = RenderView::new(&terminal).expect("view");
    assert!(!terminal.release_render_hold());

    terminal.write(b"\x1b[?2026hheld");
    assert_eq!(terminal.take_effects(), [Effect::RenderHold(true)]);
    assert!(terminal.release_render_hold());

    assert_eq!(terminal.take_effects(), [Effect::RenderHold(false)]);
    let frame = view.fetch(&mut terminal).expect("frame");
    assert_eq!(frame.row_string(0).trim_end(), "held");
}
