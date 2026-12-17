#![expect(
    clippy::expect_used,
    reason = "the helpers fail a test the way the test functions themselves do"
)]

use std::ptr::{null, null_mut};

use ghostty_vt_sys::*;

fn new_terminal(cols: u16, rows: u16) -> GhosttyTerminal {
    let mut terminal: GhosttyTerminal = null_mut();
    // SAFETY: a null allocator picks the default one, and the out pointer is valid.
    assert_eq!(
        unsafe { ghostty_terminal_new(null(), &mut terminal, cols, rows) },
        GHOSTTY_SUCCESS
    );
    assert!(!terminal.is_null());
    terminal
}

fn write(terminal: GhosttyTerminal, bytes: &[u8]) {
    // SAFETY: the terminal is live and the slice is valid for its length.
    unsafe { ghostty_terminal_vt_write(terminal, bytes.as_ptr(), bytes.len()) };
}

fn plain_text(terminal: GhosttyTerminal) -> String {
    // SAFETY: the formatter dies before its terminal, and the buffer goes back to the default allocator it came from.
    unsafe {
        let mut formatter: GhosttyFormatter = null_mut();
        assert_eq!(
            ghostty_formatter_terminal_new(null(), &mut formatter, terminal),
            GHOSTTY_SUCCESS
        );
        let mut ptr: *mut u8 = null_mut();
        let mut len = 0;
        assert_eq!(
            ghostty_formatter_format_alloc(formatter, null(), &mut ptr, &mut len),
            GHOSTTY_SUCCESS
        );
        let text = String::from_utf8(std::slice::from_raw_parts(ptr, len).to_vec()).expect("UTF-8");
        ghostty_free(null(), ptr, len);
        ghostty_formatter_free(formatter);
        text
    }
}

fn mode(terminal: GhosttyTerminal, mode: GhosttyMode) -> bool {
    let mut config = GhosttyTerminalModeConfig { mode, value: false };
    // SAFETY: DATA_MODE reads and writes a GhosttyTerminalModeConfig.
    let result = unsafe { ghostty_terminal_get(terminal, GHOSTTY_TERMINAL_DATA_MODE, (&raw mut config).cast()) };
    assert_eq!(result, GHOSTTY_SUCCESS);
    config.value
}

#[test]
fn text_written_to_a_terminal_reads_back_through_the_formatter() {
    let terminal = new_terminal(80, 24);

    write(terminal, b"hello \x1b[1mworld");

    assert_eq!(plain_text(terminal), "hello world");
    // SAFETY: nothing borrowed from the terminal is alive.
    unsafe { ghostty_terminal_free(terminal) };
}

#[test]
fn the_render_state_cursor_fills_a_sized_struct() {
    let terminal = new_terminal(80, 24);
    write(terminal, b"hello \x1b[1mworld");
    let mut cursor: GhosttyRenderStateCursor = sized_init();

    // SAFETY: the render state is freed before the terminal, and CURSOR writes a sized GhosttyRenderStateCursor.
    unsafe {
        let mut state: GhosttyRenderState = null_mut();
        assert_eq!(ghostty_render_state_new(null(), &mut state), GHOSTTY_SUCCESS);
        assert_eq!(ghostty_render_state_update(state, terminal), GHOSTTY_SUCCESS);
        let result = ghostty_render_state_get(state, GHOSTTY_RENDER_STATE_DATA_CURSOR, (&raw mut cursor).cast());
        assert_eq!(result, GHOSTTY_SUCCESS);
        ghostty_render_state_free(state);
        ghostty_terminal_free(terminal);
    }

    assert_eq!(cursor.size, size_of::<GhosttyRenderStateCursor>());
    assert!(cursor.viewport_has_value);
    assert_eq!((cursor.viewport_x, cursor.viewport_y), (11, 0));
}

#[test]
fn mode_helpers_name_the_modes_the_library_sets() {
    let terminal = new_terminal(80, 24);
    assert!(!mode(terminal, GHOSTTY_MODE_BRACKETED_PASTE));
    assert!(!mode(terminal, GHOSTTY_MODE_INSERT));

    write(terminal, b"\x1b[?2004h\x1b[4h");

    assert!(mode(terminal, GHOSTTY_MODE_BRACKETED_PASTE));
    assert!(mode(terminal, GHOSTTY_MODE_INSERT));
    assert_eq!(ghostty_mode_value(GHOSTTY_MODE_BRACKETED_PASTE), 2004);
    assert!(ghostty_mode_ansi(GHOSTTY_MODE_INSERT));
    // SAFETY: nothing borrowed from the terminal is alive.
    unsafe { ghostty_terminal_free(terminal) };
}

#[test]
fn the_key_encoder_encodes_enter() {
    let mut out = [0u8; 16];
    let mut written = 0;

    // SAFETY: the event and encoder are freed after their last use, and the buffer is valid for its length.
    unsafe {
        let mut encoder: GhosttyKeyEncoder = null_mut();
        let mut event: GhosttyKeyEvent = null_mut();
        assert_eq!(ghostty_key_encoder_new(null(), &mut encoder), GHOSTTY_SUCCESS);
        assert_eq!(ghostty_key_event_new(null(), &mut event), GHOSTTY_SUCCESS);
        assert_eq!(ghostty_key_event_set_key(event, GHOSTTY_KEY_ENTER), GHOSTTY_SUCCESS);
        assert_eq!(
            ghostty_key_event_set_action(event, GHOSTTY_KEY_ACTION_PRESS),
            GHOSTTY_SUCCESS
        );
        let result = ghostty_key_encoder_encode(encoder, event, out.as_mut_ptr(), out.len(), &mut written);
        assert_eq!(result, GHOSTTY_SUCCESS);
        ghostty_key_event_free(event);
        ghostty_key_encoder_free(encoder);
    }

    assert_eq!(&out[..written], b"\r");
}

#[test]
fn the_build_has_the_features_the_engine_uses_and_not_the_others() {
    let feature = |key: GhosttyBuildInfo| {
        let mut on = false;
        // SAFETY: a FEATURE key writes a bool.
        assert_eq!(
            unsafe { ghostty_build_info(key, (&raw mut on).cast()) },
            GHOSTTY_SUCCESS
        );
        on
    };

    for key in [
        GHOSTTY_BUILD_INFO_SIMD,
        GHOSTTY_BUILD_INFO_FEATURE_FORMATTER,
        GHOSTTY_BUILD_INFO_FEATURE_SELECTION,
        GHOSTTY_BUILD_INFO_FEATURE_SEARCH,
        GHOSTTY_BUILD_INFO_FEATURE_RENDER_STATE,
        GHOSTTY_BUILD_INFO_FEATURE_INPUT_ENCODE,
        GHOSTTY_BUILD_INFO_FEATURE_COLOR,
        GHOSTTY_BUILD_INFO_FEATURE_GRID_INTROSPECTION,
    ] {
        assert!(feature(key), "build info {key} is off");
    }
    for key in [
        GHOSTTY_BUILD_INFO_KITTY_GRAPHICS,
        GHOSTTY_BUILD_INFO_FEATURE_SNAPSHOT,
        GHOSTTY_BUILD_INFO_FEATURE_GLYPH_PROTOCOL,
    ] {
        assert!(!feature(key), "build info {key} is on");
    }
}
