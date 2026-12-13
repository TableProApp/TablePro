use super::*;

fn key(key: Key, mods: Mods, text: &str, unshifted: Option<char>) -> KeyEvent {
    KeyEvent {
        mods,
        text: (!text.is_empty()).then(|| text.to_owned()),
        unshifted,
        ..KeyEvent::new(key)
    }
}

fn encode(terminal: &mut Terminal, event: &KeyEvent) -> Vec<u8> {
    terminal.encode_key(event, KeyOptions::default())
}

const SURFACE: SurfaceSize = SurfaceSize {
    width_px: 200,
    height_px: 100,
    cell_width_px: 10,
    cell_height_px: 20,
    padding_top_px: 0,
    padding_bottom_px: 0,
    padding_left_px: 0,
    padding_right_px: 0,
};

fn press(button: MouseButton, x_px: f32, y_px: f32) -> MouseEvent {
    MouseEvent {
        action: MouseAction::Press,
        button: Some(button),
        mods: Mods::NONE,
        x_px,
        y_px,
    }
}

#[test]
fn plain_keys_encode_the_legacy_bytes() {
    let mut terminal = terminal(20, 5);

    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::Enter)), b"\r");
    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::Backspace)), b"\x7f");
    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::Escape)), b"\x1b");
    assert_eq!(encode(&mut terminal, &key(Key::A, Mods::NONE, "a", Some('a'))), b"a");
    assert_eq!(encode(&mut terminal, &key(Key::C, Mods::CTRL, "c", Some('c'))), b"\x03");
    assert_eq!(encode(&mut terminal, &key(Key::ShiftLeft, Mods::SHIFT, "", None)), b"");
}

#[test]
fn arrows_follow_cursor_key_mode() {
    let mut terminal = terminal(20, 5);
    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::ArrowUp)), b"\x1b[A");

    terminal.write(b"\x1b[?1h");

    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::ArrowUp)), b"\x1bOA");
    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::ArrowLeft)), b"\x1bOD");
}

#[test]
fn alt_with_a_letter_sends_escape_first() {
    let mut terminal = terminal(20, 5);
    let options = KeyOptions {
        option_as_alt: OptionAsAlt::Both,
        win32_input: false,
    };

    let bytes = terminal.encode_key(&key(Key::B, Mods::ALT, "b", Some('b')), options);

    assert_eq!(bytes, b"\x1bb");
}

#[cfg(target_os = "macos")]
#[test]
fn option_as_alt_decides_between_the_layout_text_and_escape() {
    let mut terminal = terminal(20, 5);
    let event = key(Key::C, Mods::ALT, "ç", Some('c'));

    assert_eq!(terminal.encode_key(&event, KeyOptions::default()), "ç".as_bytes());
    let both = KeyOptions {
        option_as_alt: OptionAsAlt::Both,
        win32_input: false,
    };
    assert_eq!(terminal.encode_key(&event, both), b"\x1bc");
    let right = KeyOptions {
        option_as_alt: OptionAsAlt::Right,
        win32_input: false,
    };
    assert_eq!(terminal.encode_key(&event, right), "ç".as_bytes());
}

#[test]
fn a_kitty_keyboard_push_changes_the_encoding() {
    let mut terminal = terminal(20, 5);
    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::Escape)), b"\x1b");

    terminal.write(b"\x1b[>1u");

    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::Escape)), b"\x1b[27u");
    assert_eq!(
        encode(&mut terminal, &key(Key::C, Mods::CTRL, "c", Some('c'))),
        b"\x1b[99;5u"
    );
    terminal.write(b"\x1b[<u");
    assert_eq!(encode(&mut terminal, &KeyEvent::new(Key::Escape)), b"\x1b");
}

#[test]
fn control_text_from_the_platform_is_left_to_the_encoder() {
    let mut terminal = terminal(20, 5);

    let bytes = encode(&mut terminal, &key(Key::C, Mods::CTRL, "\u{3}", Some('c')));

    assert_eq!(bytes, b"\x03");
}

#[test]
fn win32_input_mode_writes_key_records_when_the_app_asks() {
    let mut terminal = terminal(20, 5);
    let event = KeyEvent {
        win32: Some(Win32Key {
            virtual_key: 0x41,
            scan_code: 0x1E,
            extended: false,
            unicode_char: Some(u16::from(b'a')),
        }),
        ..key(Key::A, Mods::NONE, "a", Some('a'))
    };

    let bytes = terminal.encode_key(
        &event,
        KeyOptions {
            win32_input: true,
            ..KeyOptions::default()
        },
    );

    assert_eq!(bytes, b"\x1b[65;30;97;1;0;1_");
}

#[test]
fn mouse_events_encode_only_while_the_program_tracks() {
    let mut terminal = terminal(20, 5);
    assert!(
        terminal
            .encode_mouse(&press(MouseButton::Left, 25.0, 65.0), SURFACE)
            .is_empty()
    );
    assert!(!terminal.mouse_tracking());

    terminal.write(b"\x1b[?1000h\x1b[?1006h");

    assert!(terminal.mouse_tracking());
    assert_eq!(
        terminal.encode_mouse(&press(MouseButton::Left, 25.0, 65.0), SURFACE),
        b"\x1b[<0;3;4M"
    );
    let release = MouseEvent {
        action: MouseAction::Release,
        ..press(MouseButton::Left, 25.0, 65.0)
    };
    assert_eq!(terminal.encode_mouse(&release, SURFACE), b"\x1b[<0;3;4m");
    assert_eq!(
        terminal.encode_mouse(&press(MouseButton::Four, 5.0, 5.0), SURFACE),
        b"\x1b[<64;1;1M"
    );
}

#[test]
fn button_motion_reports_while_a_button_is_held() {
    let mut terminal = terminal(20, 5);
    terminal.write(b"\x1b[?1002h\x1b[?1006h");
    let motion = |x_px| MouseEvent {
        action: MouseAction::Motion,
        button: None,
        mods: Mods::NONE,
        x_px,
        y_px: 5.0,
    };

    assert!(terminal.encode_mouse(&motion(15.0), SURFACE).is_empty());
    assert_eq!(
        terminal.encode_mouse(&press(MouseButton::Left, 5.0, 5.0), SURFACE),
        b"\x1b[<0;1;1M"
    );
    let drag = MouseEvent {
        button: Some(MouseButton::Left),
        ..motion(35.0)
    };
    assert_eq!(terminal.encode_mouse(&drag, SURFACE), b"\x1b[<32;4;1M");
}

#[test]
fn focus_reports_need_mode_1004() {
    let mut terminal = terminal(20, 5);
    assert!(terminal.encode_focus(true).is_empty());

    terminal.write(b"\x1b[?1004h");

    assert_eq!(terminal.encode_focus(true), b"\x1b[I");
    assert_eq!(terminal.encode_focus(false), b"\x1b[O");
}

#[test]
fn bracketed_paste_wraps_the_text() {
    let mut terminal = terminal(20, 5);
    terminal.write(b"\x1b[?2004h");

    terminal.paste("one\ntwo", false).expect("paste");

    assert_eq!(written(&mut terminal), b"\x1b[200~one\ntwo\x1b[201~");
}

#[test]
fn an_unsafe_paste_waits_for_confirmation() {
    let mut terminal = terminal(20, 5);

    assert_eq!(terminal.paste("rm -rf ~\n", false), Err(PasteRefusal::Unsafe));
    assert!(written(&mut terminal).is_empty());

    terminal.paste("rm -rf ~\n", true).expect("confirmed paste");
    assert_eq!(written(&mut terminal), b"rm -rf ~\r");
}

#[test]
fn a_safe_paste_goes_straight_through() {
    let mut terminal = terminal(20, 5);

    terminal.paste("echo ok", false).expect("paste");

    assert_eq!(written(&mut terminal), b"echo ok");
}
