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

// A rect of the text model in cells: column x and viewport row y, width and height in cells.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TpTermCellRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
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
    // One OSC 8 link id per cell, row major, 0 for none. Null with link_count 0 when no cell holds a link, else
    // link_count is cell_count. A wide character's two cells share its id.
    pub links: *const u32,
    pub link_count: u32,
    // Ids run from 1 to link_id_count, one per URI; tablepro_terminal_view_link_uri names each.
    pub link_id_count: u32,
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

// Each call reads the frame the view last fetched, never the live terminal, so it holds only what the view drew. A null
// view, a panic or a missing out pointer answers null, false or 0.
fn with_view<T>(view: *mut TpTermView, fallback: T, read: impl FnOnce(&mut TermView) -> T) -> T {
    // SAFETY: each caller passes null or a live view no other thread uses, as its own contract says.
    let Some(view) = (unsafe { view.as_mut() }) else {
        return fallback;
    };
    catch_unwind(AssertUnwindSafe(|| read(&mut view.view))).unwrap_or(fallback)
}

fn bytes(text: Option<&[u8]>) -> (*const u8, u64) {
    text.map_or((null(), 0), |text| {
        (text.as_ptr(), u64::try_from(text.len()).unwrap_or(0))
    })
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time; `out_len`
/// and `out_utf16_len` are null or point at writable `u64`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_text(
    view: *mut TpTermView,
    out_len: *mut u64,
    out_utf16_len: *mut u64,
) -> *const u8 {
    // SAFETY: the caller passes null or writable u64s.
    let (Some(out_len), Some(out_utf16_len)) = (unsafe { out_len.as_mut() }, unsafe { out_utf16_len.as_mut() }) else {
        return null();
    };
    let (text, len, utf16) = with_view(view, (null(), 0, 0), |view| {
        let (text, utf16) = view.text();
        let (text, len) = bytes(Some(text));
        (text, len, utf16)
    });
    *out_len = len;
    *out_utf16_len = utf16;
    text
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_line_count(view: *mut TpTermView) -> u64 {
    with_view(view, 0, TermView::line_count)
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time; the out
/// pointers are null or point at writable `u64`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_line_range(
    view: *mut TpTermView,
    line: u64,
    out_start: *mut u64,
    out_end: *mut u64,
) -> bool {
    // SAFETY: the caller passes null or writable u64s.
    let (Some(out_start), Some(out_end)) = (unsafe { out_start.as_mut() }, unsafe { out_end.as_mut() }) else {
        return false;
    };
    let Some((start, end)) = with_view(view, None, |view| view.line_range(line)) else {
        return false;
    };
    (*out_start, *out_end) = (start, end);
    true
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time; `out_line`
/// is null or points at a writable `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_line_at(
    view: *mut TpTermView,
    offset: u64,
    out_line: *mut u64,
) -> bool {
    // SAFETY: the caller passes null or a writable u64.
    let Some(out_line) = (unsafe { out_line.as_mut() }) else {
        return false;
    };
    let Some(line) = with_view(view, None, |view| view.line_at(offset)) else {
        return false;
    };
    *out_line = line;
    true
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time; `out_len`
/// is null or points at a writable `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_slice(
    view: *mut TpTermView,
    start: u64,
    end: u64,
    out_len: *mut u64,
) -> *const u8 {
    // SAFETY: the caller passes null or a writable u64.
    let Some(out_len) = (unsafe { out_len.as_mut() }) else {
        return null();
    };
    let (text, len) = with_view(view, (null(), 0), |view| bytes(view.slice(start, end)));
    *out_len = len;
    text
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time;
/// `out_offset` is null or points at a writable `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_cell_offset(
    view: *mut TpTermView,
    x: u32,
    y: u32,
    out_offset: *mut u64,
) -> bool {
    // SAFETY: the caller passes null or a writable u64.
    let Some(out_offset) = (unsafe { out_offset.as_mut() }) else {
        return false;
    };
    let Some(offset) = with_view(view, None, |view| view.cell_offset(x, y)) else {
        return false;
    };
    *out_offset = offset;
    true
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time; `out_rect`
/// is null or points at a writable `TpTermCellRect`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_offset_cell(
    view: *mut TpTermView,
    offset: u64,
    out_rect: *mut TpTermCellRect,
) -> bool {
    // SAFETY: the caller passes null or a writable rect.
    let Some(out_rect) = (unsafe { out_rect.as_mut() }) else {
        return false;
    };
    let Some(rect) = with_view(view, None, |view| view.offset_cell(offset)) else {
        return false;
    };
    *out_rect = rect;
    true
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time; `out_rects`
/// is null with `capacity` 0, or holds `capacity` writable rects.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_range_rects(
    view: *mut TpTermView,
    start: u64,
    end: u64,
    out_rects: *mut TpTermCellRect,
    capacity: u64,
) -> u64 {
    let capacity = match out_rects.is_null() {
        true => 0,
        false => usize::try_from(capacity).unwrap_or(0),
    };
    with_view(view, 0, |view| {
        let rects = view.range_rects(start, end);
        if capacity > 0 {
            // SAFETY: the caller passes `capacity` writable rects at a non-null out_rects.
            let out = unsafe { std::slice::from_raw_parts_mut(out_rects, capacity) };
            for (slot, rect) in out.iter_mut().zip(&rects) {
                *slot = *rect;
            }
        }
        u64::try_from(rects.len()).unwrap_or(0)
    })
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time;
/// `out_offset` is null or points at a writable `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_caret(view: *mut TpTermView, out_offset: *mut u64) -> bool {
    // SAFETY: the caller passes null or a writable u64.
    let Some(out_offset) = (unsafe { out_offset.as_mut() }) else {
        return false;
    };
    let Some(caret) = with_view(view, None, TermView::caret) else {
        return false;
    };
    *out_offset = caret;
    true
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time; the out
/// pointers are null or point at writable `u64`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_selection(
    view: *mut TpTermView,
    out_start: *mut u64,
    out_end: *mut u64,
) -> bool {
    // SAFETY: the caller passes null or writable u64s.
    let (Some(out_start), Some(out_end)) = (unsafe { out_start.as_mut() }, unsafe { out_end.as_mut() }) else {
        return false;
    };
    let Some((start, end)) = with_view(view, None, TermView::selection) else {
        return false;
    };
    (*out_start, *out_end) = (start, end);
    true
}

/// # Safety
///
/// `view` is null or a live view used by one thread at a time; `out_len`
/// is null or points at a writable `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_terminal_view_link_uri(
    view: *mut TpTermView,
    id: u32,
    out_len: *mut u64,
) -> *const u8 {
    // SAFETY: the caller passes null or a writable u64.
    let Some(out_len) = (unsafe { out_len.as_mut() }) else {
        return null();
    };
    let (uri, len) = with_view(view, (null(), 0), |view| bytes(view.link_uri(id)));
    *out_len = len;
    uri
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
        let text: unsafe extern "C" fn(*mut TpTermView, *mut u64, *mut u64) -> *const u8 = tablepro_terminal_view_text;
        let line_count: unsafe extern "C" fn(*mut TpTermView) -> u64 = tablepro_terminal_view_line_count;
        let line_range: unsafe extern "C" fn(*mut TpTermView, u64, *mut u64, *mut u64) -> bool =
            tablepro_terminal_view_line_range;
        let line_at: unsafe extern "C" fn(*mut TpTermView, u64, *mut u64) -> bool = tablepro_terminal_view_line_at;
        let slice: unsafe extern "C" fn(*mut TpTermView, u64, u64, *mut u64) -> *const u8 =
            tablepro_terminal_view_slice;
        let cell_offset: unsafe extern "C" fn(*mut TpTermView, u32, u32, *mut u64) -> bool =
            tablepro_terminal_view_cell_offset;
        let offset_cell: unsafe extern "C" fn(*mut TpTermView, u64, *mut TpTermCellRect) -> bool =
            tablepro_terminal_view_offset_cell;
        let range_rects: unsafe extern "C" fn(*mut TpTermView, u64, u64, *mut TpTermCellRect, u64) -> u64 =
            tablepro_terminal_view_range_rects;
        let caret: unsafe extern "C" fn(*mut TpTermView, *mut u64) -> bool = tablepro_terminal_view_caret;
        let selection: unsafe extern "C" fn(*mut TpTermView, *mut u64, *mut u64) -> bool =
            tablepro_terminal_view_selection;
        let link_uri: unsafe extern "C" fn(*mut TpTermView, u32, *mut u64) -> *const u8 =
            tablepro_terminal_view_link_uri;
        let _ = (text, line_count, line_range, line_at, slice, cell_offset, offset_cell);
        let _ = (range_rects, caret, selection, link_uri);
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
        assert_eq!(offset_of!(TpTermFrame, links), 112);
        assert_eq!(offset_of!(TpTermFrame, link_count), 120);
        assert_eq!(offset_of!(TpTermFrame, link_id_count), 124);
        assert_eq!(size_of::<TpTermFrame>(), 128);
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

        assert_eq!(offset_of!(TpTermCellRect, x), 0);
        assert_eq!(offset_of!(TpTermCellRect, y), 4);
        assert_eq!(offset_of!(TpTermCellRect, width), 8);
        assert_eq!(offset_of!(TpTermCellRect, height), 12);
        assert_eq!(size_of::<TpTermCellRect>(), 16);
        assert_eq!(align_of::<TpTermCellRect>(), 4);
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

    #[test]
    fn every_text_and_link_function_answers_null_false_or_0_for_a_null_view() {
        let null_view = std::ptr::null_mut();
        let (mut first, mut second) = (7_u64, 7_u64);
        let mut rect = TpTermCellRect {
            x: 7,
            ..TpTermCellRect::default()
        };
        let mut rects = [TpTermCellRect::default(); 2];
        // SAFETY: null is a view each function accepts, and every out pointer is writable or null.
        unsafe {
            assert!(tablepro_terminal_view_text(null_view, &raw mut first, &raw mut second).is_null());
            assert_eq!((first, second), (0, 0));
            assert!(tablepro_terminal_view_text(null_view, std::ptr::null_mut(), &raw mut second).is_null());
            assert_eq!(tablepro_terminal_view_line_count(null_view), 0);
            assert!(!tablepro_terminal_view_line_range(
                null_view,
                0,
                &raw mut first,
                &raw mut second
            ));
            assert!(!tablepro_terminal_view_line_at(null_view, 0, &raw mut first));
            first = 7;
            assert!(tablepro_terminal_view_slice(null_view, 0, 1, &raw mut first).is_null());
            assert_eq!(first, 0);
            assert!(!tablepro_terminal_view_cell_offset(null_view, 0, 0, &raw mut first));
            assert!(!tablepro_terminal_view_offset_cell(null_view, 0, &raw mut rect));
            assert_eq!(rect.x, 7);
            assert_eq!(
                tablepro_terminal_view_range_rects(null_view, 0, 1, rects.as_mut_ptr(), 2),
                0
            );
            assert_eq!(
                tablepro_terminal_view_range_rects(null_view, 0, 1, std::ptr::null_mut(), 9),
                0
            );
            assert!(!tablepro_terminal_view_caret(null_view, &raw mut first));
            assert!(!tablepro_terminal_view_selection(
                null_view,
                &raw mut first,
                &raw mut second
            ));
            first = 7;
            assert!(tablepro_terminal_view_link_uri(null_view, 1, &raw mut first).is_null());
            assert_eq!(first, 0);
            assert!(tablepro_terminal_view_link_uri(null_view, 1, std::ptr::null_mut()).is_null());
        }
    }
}
