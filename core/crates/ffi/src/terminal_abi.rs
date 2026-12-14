// csbindgen reads this file to write the C# side, so it holds only the exported functions and their types. Its
// constants are literals, the only kind csbindgen copies. A build without the terminal exports the same functions; no
// view can be opened there, so they answer null.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{from_ref, null};

use crate::terminal::TermView;

// Bits of TpTermFrame's cursor_flags.
pub const TP_TERM_CURSOR_VISIBLE: u32 = 0x1;
pub const TP_TERM_CURSOR_BLINKING: u32 = 0x2;
// Clear when the viewport is scrolled away from the cursor; x and y are then 0.
pub const TP_TERM_CURSOR_IN_VIEWPORT: u32 = 0x4;
pub const TP_TERM_CURSOR_PASSWORD_INPUT: u32 = 0x8;
// The program filled the row's last cell, and the next character wraps to the next row first.
pub const TP_TERM_CURSOR_PENDING_WRAP: u32 = 0x10;

// Bits of TpTermRow's flags.
pub const TP_TERM_ROW_DIRTY: u32 = 0x1;
// selection_start to selection_end, exclusive, is selected.
pub const TP_TERM_ROW_SELECTED: u32 = 0x2;
// The row soft-wraps into the next.
pub const TP_TERM_ROW_WRAPPED: u32 = 0x4;

// Bits of TpTermCell's flags. Bits 8 to 10 hold the underline: 0 none, 1 single, 2 double, 3 curly, 4 dotted,
// 5 dashed.
pub const TP_TERM_CELL_BOLD: u16 = 0x0001;
pub const TP_TERM_CELL_ITALIC: u16 = 0x0002;
pub const TP_TERM_CELL_FAINT: u16 = 0x0004;
pub const TP_TERM_CELL_BLINK: u16 = 0x0008;
pub const TP_TERM_CELL_INVERSE: u16 = 0x0010;
pub const TP_TERM_CELL_INVISIBLE: u16 = 0x0020;
pub const TP_TERM_CELL_STRIKETHROUGH: u16 = 0x0040;
pub const TP_TERM_CELL_OVERLINE: u16 = 0x0080;
pub const TP_TERM_CELL_UNDERLINE_SHIFT: u16 = 8;
pub const TP_TERM_CELL_UNDERLINE_MASK: u16 = 0x0700;
pub const TP_TERM_CELL_HYPERLINK: u16 = 0x0800;
pub const TP_TERM_CELL_SEARCH_MATCH: u16 = 0x1000;
pub const TP_TERM_CELL_SEARCH_CURRENT: u16 = 0x2000;

// One row of the viewport. An equal (frame screen, id) is the same row across fetches, whatever its y.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TpTermRow {
    pub id: [u64; 2],
    pub y: u32,
    pub flags: u32,
    pub selection_start: u32,
    pub selection_end: u32,
}

// One cell. Its UTF-8 is text[text_offset .. the next cell's text_offset, or text_len for the last]; blank and spacer
// cells hold none. Colors are 0xRRGGBBAA, already resolved; an underline_color with alpha 0 is the foreground.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TpTermCell {
    pub text_offset: u32,
    pub fg: u32,
    pub bg: u32,
    pub underline_color: u32,
    pub flags: u16,
    // 0 for the spacer after a wide character, else 1 or 2.
    pub width: u8,
    pub reserved: u8,
}

// The viewport, valid until the view's next fetch or its free. Cells are row major, rows * cols of them. A cursor_color
// with alpha 0 is the foreground; cursor_style is 0 block, 1 bar, 2 underline, 3 hollow block. screen is 0 for the
// primary screen and 1 for the alternate one, which keeps no scrollback.
#[repr(C)]
pub struct TpTermFrame {
    pub generation: u64,
    pub scrollbar_total: u64,
    pub scrollbar_offset: u64,
    pub scrollbar_len: u64,
    pub foreground: u32,
    pub background: u32,
    pub screen: u32,
    pub cols: u32,
    pub rows: u32,
    pub cursor_x: u32,
    pub cursor_y: u32,
    pub cursor_color: u32,
    pub cursor_style: u32,
    pub cursor_flags: u32,
    // 1 when every row must be drawn again, not only the dirty ones.
    pub full_redraw: u32,
    pub row_count: u32,
    pub cell_count: u32,
    pub text_len: u32,
    pub row_data: *const TpTermRow,
    pub cells: *const TpTermCell,
    pub text: *const u8,
}

// The one view of a session, opened by TerminalSession::open_view. One thread reads it at a time.
pub struct TpTermView {
    view: TermView,
}

impl TpTermView {
    #[cfg_attr(
        not(all(feature = "terminal", any(target_os = "macos", target_os = "linux", windows))),
        expect(dead_code, reason = "a build without the terminal opens no view")
    )]
    pub(crate) fn new(view: TermView) -> Self {
        Self { view }
    }
}

/// # Safety
///
/// `view` is null or a view `TerminalSession::open_view` returned and no
/// one freed, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_fetch(view: *mut TpTermView) -> *const TpTermFrame {
    // SAFETY: the caller passes null or a live view no other thread uses.
    let Some(view) = (unsafe { view.as_mut() }) else {
        return null();
    };
    let fetched = catch_unwind(AssertUnwindSafe(|| view.view.fetch().map_or(null(), from_ref)));
    fetched.unwrap_or(null())
}

/// # Safety
///
/// `view` is null or a view `TerminalSession::open_view` returned and no
/// one freed, used by one thread at a time. `out_len` is null or points
/// at a writable `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_announcement(view: *mut TpTermView, out_len: *mut u64) -> *const u8 {
    // SAFETY: the caller passes null or a writable u64.
    let Some(out_len) = (unsafe { out_len.as_mut() }) else {
        return null();
    };
    *out_len = 0;
    // SAFETY: the caller passes null or a live view no other thread uses.
    let Some(view) = (unsafe { view.as_mut() }) else {
        return null();
    };
    let announced = catch_unwind(AssertUnwindSafe(|| {
        view.view.announcement().map_or((null(), 0), |text| {
            (text.as_ptr(), u64::try_from(text.len()).unwrap_or(0))
        })
    }));
    let (text, len) = announced.unwrap_or((null(), 0));
    *out_len = len;
    text
}

/// # Safety
///
/// `view` is null or a view `TerminalSession::open_view` returned, freed
/// once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_free(view: *mut TpTermView) {
    if view.is_null() {
        return;
    }
    // SAFETY: the view came from Box::into_raw in open_view and is freed once.
    let view = unsafe { Box::from_raw(view) };
    if catch_unwind(AssertUnwindSafe(|| drop(view))).is_err() {
        tracing::warn!("freeing a terminal view panicked");
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use std::mem::{align_of, offset_of, size_of};

    use super::*;

    // Pins the signatures terminal_abi.h declares. A changed argument or return type stops this compiling, which is the
    // cue to update apple/Packages/TableProFFI/CHeaders/terminal_abi.h in step.
    #[test]
    fn the_view_functions_keep_the_signatures_the_hand_written_header_declares() {
        let fetch: unsafe extern "C" fn(*mut TpTermView) -> *const TpTermFrame = tablepro_terminal_view_fetch;
        let announcement: unsafe extern "C" fn(*mut TpTermView, *mut u64) -> *const u8 =
            tablepro_terminal_view_announcement;
        let free: unsafe extern "C" fn(*mut TpTermView) = tablepro_terminal_view_free;
        let _ = (fetch, announcement, free);
    }

    // Pins the C layout terminal_abi.h declares by hand. Windows reads the same structs through csbindgen.
    #[test]
    fn the_frame_keeps_the_c_layout_the_hand_written_header_declares() {
        assert_eq!(offset_of!(TpTermFrame, generation), 0);
        assert_eq!(offset_of!(TpTermFrame, scrollbar_total), 8);
        assert_eq!(offset_of!(TpTermFrame, scrollbar_offset), 16);
        assert_eq!(offset_of!(TpTermFrame, scrollbar_len), 24);
        assert_eq!(offset_of!(TpTermFrame, foreground), 32);
        assert_eq!(offset_of!(TpTermFrame, background), 36);
        assert_eq!(offset_of!(TpTermFrame, screen), 40);
        assert_eq!(offset_of!(TpTermFrame, cols), 44);
        assert_eq!(offset_of!(TpTermFrame, rows), 48);
        assert_eq!(offset_of!(TpTermFrame, cursor_x), 52);
        assert_eq!(offset_of!(TpTermFrame, cursor_y), 56);
        assert_eq!(offset_of!(TpTermFrame, cursor_color), 60);
        assert_eq!(offset_of!(TpTermFrame, cursor_style), 64);
        assert_eq!(offset_of!(TpTermFrame, cursor_flags), 68);
        assert_eq!(offset_of!(TpTermFrame, full_redraw), 72);
        assert_eq!(offset_of!(TpTermFrame, row_count), 76);
        assert_eq!(offset_of!(TpTermFrame, cell_count), 80);
        assert_eq!(offset_of!(TpTermFrame, text_len), 84);
        assert_eq!(offset_of!(TpTermFrame, row_data), 88);
        assert_eq!(offset_of!(TpTermFrame, cells), 96);
        assert_eq!(offset_of!(TpTermFrame, text), 104);
        assert_eq!(size_of::<TpTermFrame>(), 112);
        assert_eq!(align_of::<TpTermFrame>(), 8);
    }

    #[test]
    fn rows_and_cells_keep_the_c_layout_the_hand_written_header_declares() {
        assert_eq!(offset_of!(TpTermRow, id), 0);
        assert_eq!(offset_of!(TpTermRow, y), 16);
        assert_eq!(offset_of!(TpTermRow, flags), 20);
        assert_eq!(offset_of!(TpTermRow, selection_start), 24);
        assert_eq!(offset_of!(TpTermRow, selection_end), 28);
        assert_eq!(size_of::<TpTermRow>(), 32);
        assert_eq!(align_of::<TpTermRow>(), 8);

        assert_eq!(offset_of!(TpTermCell, text_offset), 0);
        assert_eq!(offset_of!(TpTermCell, fg), 4);
        assert_eq!(offset_of!(TpTermCell, bg), 8);
        assert_eq!(offset_of!(TpTermCell, underline_color), 12);
        assert_eq!(offset_of!(TpTermCell, flags), 16);
        assert_eq!(offset_of!(TpTermCell, width), 18);
        assert_eq!(offset_of!(TpTermCell, reserved), 19);
        assert_eq!(size_of::<TpTermCell>(), 20);
        assert_eq!(align_of::<TpTermCell>(), 4);
    }

    #[test]
    fn every_function_takes_null() {
        let mut len = 7_u64;
        // SAFETY: null is a view each function accepts.
        unsafe {
            assert!(tablepro_terminal_view_fetch(std::ptr::null_mut()).is_null());
            assert!(tablepro_terminal_view_announcement(std::ptr::null_mut(), &raw mut len).is_null());
            assert!(tablepro_terminal_view_announcement(std::ptr::null_mut(), std::ptr::null_mut()).is_null());
            tablepro_terminal_view_free(std::ptr::null_mut());
        }
        assert_eq!(len, 0);
    }
}
