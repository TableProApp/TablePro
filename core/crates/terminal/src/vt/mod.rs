mod clear;
mod color;
mod effects;
mod error;
mod frame;
mod key_code;
mod keys;
mod mouse;
mod paste;
mod prompts;
mod search;
mod selection;

#[cfg(test)]
mod tests;

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use ghostty_vt_sys::{
    GHOSTTY_MODE_BRACKETED_PASTE, GHOSTTY_MODE_CURSOR_KEYS, GHOSTTY_MODE_CURSOR_VISIBLE,
    GHOSTTY_MODE_ENABLE_LEFT_AND_RIGHT_MARGIN, GHOSTTY_MODE_FOCUS_EVENT, GHOSTTY_MODE_IN_BAND_SIZE_REPORTS,
    GHOSTTY_MODE_KEYPAD_KEYS, GHOSTTY_MODE_MOUSE_EVENT_ANY, GHOSTTY_MODE_MOUSE_EVENT_BUTTON,
    GHOSTTY_MODE_MOUSE_EVENT_NORMAL, GHOSTTY_MODE_MOUSE_EVENT_X10, GHOSTTY_MODE_MOUSE_FORMAT_SGR, GHOSTTY_MODE_ORIGIN,
    GHOSTTY_MODE_SYNCHRONIZED_OUTPUT, GHOSTTY_MODE_WIN32_INPUT, GHOSTTY_MODE_WRAPAROUND,
    GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL, GHOSTTY_SUCCESS, GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN,
    GHOSTTY_TERMINAL_DATA_COLS, GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP, GHOSTTY_TERMINAL_DATA_MODE,
    GHOSTTY_TERMINAL_DATA_PWD, GHOSTTY_TERMINAL_DATA_ROWS, GHOSTTY_TERMINAL_DATA_SCROLLBAR,
    GHOSTTY_TERMINAL_DATA_TITLE, GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, GHOSTTY_TERMINAL_OPT_COLOR_CURSOR,
    GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, GHOSTTY_TERMINAL_OPT_MODE,
    GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES, GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
    GHOSTTY_TERMINAL_SCREEN_ALTERNATE, GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM, GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA,
    GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA_PROMPT, GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW,
    GHOSTTY_TERMINAL_SCROLL_VIEWPORT_TOP, GhosttyFormatter, GhosttyKeyEncoder, GhosttyKeyEvent, GhosttyMode,
    GhosttyMouseEncoder, GhosttyMouseEvent, GhosttySearch, GhosttyTerminal, GhosttyTerminalData,
    GhosttyTerminalModeConfig, GhosttyTerminalScreen, GhosttyTerminalScrollViewport,
    GhosttyTerminalScrollViewportValue, GhosttyTerminalScrollbar, ghostty_formatter_free,
    ghostty_formatter_terminal_new, ghostty_key_encoder_free, ghostty_key_encoder_new, ghostty_key_event_free,
    ghostty_key_event_new, ghostty_mouse_encoder_free, ghostty_mouse_encoder_new, ghostty_mouse_encoder_set,
    ghostty_mouse_event_free, ghostty_mouse_event_new, ghostty_search_free, ghostty_terminal_free,
    ghostty_terminal_get, ghostty_terminal_new, ghostty_terminal_reset, ghostty_terminal_resize,
    ghostty_terminal_scroll_viewport, ghostty_terminal_set, ghostty_terminal_vt_write,
};

pub use clear::Clear;
pub use color::{Rgb, Theme};
use effects::ShellMarks;
pub use effects::{CLIPBOARD_LIMIT, ClipboardTargets, Effect, NOTIFICATION_BURST, NOTIFICATION_WINDOW};
pub use error::{Failure, PasteRefusal, VtError};
pub(crate) use frame::HOLD_LIMIT;
pub use frame::{Cursor, CursorStyle, Frame, FrameCell, FrameRow, RenderView, Underline};
pub use key_code::Key;
pub use keys::{KeyAction, KeyEvent, KeyOptions, Mods, OptionAsAlt, Win32Key};
pub use mouse::{MouseAction, MouseButton, MouseEvent, SurfaceSize};
pub use search::{SearchDirection, SearchMatch, SearchState};
pub use selection::{CellPoint, TextRange};

use effects::Shared;
use error::{check, check_create};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollTarget {
    Top,
    Bottom,
    Delta(i32),
    Row(u64),
    Prompt(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scrollbar {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    CursorKeys,
    KeypadKeys,
    BracketedPaste,
    MouseX10,
    MouseNormal,
    MouseButton,
    MouseAny,
    MouseSgr,
    FocusEvents,
    AltScreen,
    SynchronizedOutput,
    CursorVisible,
    InBandSizeReports,
    Win32Input,
    Origin,
    LeftRightMargins,
    Wraparound,
}

impl Mode {
    const fn raw(self) -> Option<GhosttyMode> {
        Some(match self {
            Self::CursorKeys => GHOSTTY_MODE_CURSOR_KEYS,
            Self::KeypadKeys => GHOSTTY_MODE_KEYPAD_KEYS,
            Self::BracketedPaste => GHOSTTY_MODE_BRACKETED_PASTE,
            Self::MouseX10 => GHOSTTY_MODE_MOUSE_EVENT_X10,
            Self::MouseNormal => GHOSTTY_MODE_MOUSE_EVENT_NORMAL,
            Self::MouseButton => GHOSTTY_MODE_MOUSE_EVENT_BUTTON,
            Self::MouseAny => GHOSTTY_MODE_MOUSE_EVENT_ANY,
            Self::MouseSgr => GHOSTTY_MODE_MOUSE_FORMAT_SGR,
            Self::FocusEvents => GHOSTTY_MODE_FOCUS_EVENT,
            Self::SynchronizedOutput => GHOSTTY_MODE_SYNCHRONIZED_OUTPUT,
            Self::CursorVisible => GHOSTTY_MODE_CURSOR_VISIBLE,
            Self::InBandSizeReports => GHOSTTY_MODE_IN_BAND_SIZE_REPORTS,
            Self::Win32Input => GHOSTTY_MODE_WIN32_INPUT,
            Self::Origin => GHOSTTY_MODE_ORIGIN,
            Self::LeftRightMargins => GHOSTTY_MODE_ENABLE_LEFT_AND_RIGHT_MARGIN,
            Self::Wraparound => GHOSTTY_MODE_WRAPAROUND,
            // Modes 47, 1047 and 1049 all switch screens, so the active screen answers instead.
            Self::AltScreen => return None,
        })
    }
}

pub struct Terminal {
    raw: GhosttyTerminal,
    // Box::into_raw: the library holds this pointer as userdata, so no Box may assert uniqueness over it.
    shared: *mut Shared,
    key_encoder: GhosttyKeyEncoder,
    key_event: GhosttyKeyEvent,
    key_text: Vec<u8>,
    mouse_encoder: GhosttyMouseEncoder,
    mouse_event: GhosttyMouseEvent,
    buttons: u16,
    formatter: GhosttyFormatter,
    search: GhosttySearch,
    drag: Option<selection::DragStart>,
    view: Arc<AtomicBool>,
}

// SAFETY: the library starts no threads and ties no handle to a thread; Terminal is not Sync, so calls never overlap.
unsafe impl Send for Terminal {}

impl Terminal {
    pub fn new(cols: u16, rows: u16, scrollback_lines: usize) -> Result<Self, VtError> {
        if cols == 0 || rows == 0 {
            return Err(VtError::InvalidSize { cols, rows });
        }
        let mut raw: GhosttyTerminal = null_mut();
        // SAFETY: a null allocator picks the default one, and the out pointer is valid.
        check_create("terminal", unsafe {
            ghostty_terminal_new(null(), &mut raw, cols, rows)
        })?;
        let mut terminal = Self {
            raw,
            shared: Box::into_raw(Box::new(Shared::new(cols, rows))),
            key_encoder: null_mut(),
            key_event: null_mut(),
            key_text: Vec::new(),
            mouse_encoder: null_mut(),
            mouse_event: null_mut(),
            buttons: 0,
            formatter: null_mut(),
            search: null_mut(),
            drag: None,
            view: Arc::new(AtomicBool::new(false)),
        };
        terminal.init(scrollback_lines)?;
        Ok(terminal)
    }

    fn init(&mut self, scrollback_lines: usize) -> Result<(), VtError> {
        // SAFETY: every out pointer is a field of self, and Drop frees whatever was created when a later step fails.
        unsafe {
            check_create("key encoder", ghostty_key_encoder_new(null(), &mut self.key_encoder))?;
            check_create("key event", ghostty_key_event_new(null(), &mut self.key_event))?;
            check_create(
                "mouse encoder",
                ghostty_mouse_encoder_new(null(), &mut self.mouse_encoder),
            )?;
            check_create("mouse event", ghostty_mouse_event_new(null(), &mut self.mouse_event))?;
            check_create(
                "formatter",
                ghostty_formatter_terminal_new(null(), &mut self.formatter, self.raw),
            )?;
            let track = true;
            check(
                "ghostty_mouse_encoder_set",
                ghostty_mouse_encoder_set(
                    self.mouse_encoder,
                    GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL,
                    (&raw const track).cast(),
                ),
            )?;
        }
        // The library's default byte cap is one page of history; the line count is the limit that matters here.
        let unlimited = usize::MAX;
        self.set_option(GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES, (&raw const unlimited).cast())?;
        self.set_option(
            GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
            (&raw const scrollback_lines).cast(),
        )?;
        effects::register(self.raw, self.shared)?;
        self.set_theme(&Theme::default())
    }

    fn set_option(
        &mut self,
        option: ghostty_vt_sys::GhosttyTerminalOption,
        value: *const c_void,
    ) -> Result<(), VtError> {
        // SAFETY: the terminal is live, and each caller passes the value type its option names.
        check("ghostty_terminal_set", unsafe {
            ghostty_terminal_set(self.raw, option, value)
        })
    }

    // Never held across a library call: callbacks reach the same Shared through the userdata pointer.
    fn shared(&mut self) -> &mut Shared {
        // SAFETY: shared came from Box::into_raw and lives until Drop; &mut self rules out a running library call.
        unsafe { &mut *self.shared }
    }

    pub fn write(&mut self, bytes: &[u8]) {
        // SAFETY: the terminal is live and the slice is valid for its length; callbacks only touch Shared.
        unsafe { ghostty_terminal_vt_write(self.raw, bytes.as_ptr(), bytes.len()) }
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.shared().effects)
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_width_px: u32, cell_height_px: u32) -> Result<(), VtError> {
        if cols == 0 || rows == 0 {
            return Err(VtError::InvalidSize { cols, rows });
        }
        let size = &mut self.shared().size;
        size.columns = cols;
        size.rows = rows;
        size.cell_width = cell_width_px;
        size.cell_height = cell_height_px;
        // SAFETY: the terminal is live; the size callback reads the geometry stored above.
        check("ghostty_terminal_resize", unsafe {
            ghostty_terminal_resize(self.raw, cols, rows, cell_width_px, cell_height_px)
        })
    }

    pub fn size(&self) -> (u16, u16) {
        // SAFETY: COLS and ROWS write a u16.
        unsafe {
            (
                self.get_or(GHOSTTY_TERMINAL_DATA_COLS, 0u16),
                self.get_or(GHOSTTY_TERMINAL_DATA_ROWS, 0u16),
            )
        }
    }

    pub fn scroll_viewport(&mut self, target: ScrollTarget) -> Result<(), VtError> {
        let (tag, value) = match target {
            ScrollTarget::Top => (
                GHOSTTY_TERMINAL_SCROLL_VIEWPORT_TOP,
                GhosttyTerminalScrollViewportValue { row: 0 },
            ),
            ScrollTarget::Bottom => (
                GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM,
                GhosttyTerminalScrollViewportValue { row: 0 },
            ),
            ScrollTarget::Delta(rows) => (
                GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA,
                GhosttyTerminalScrollViewportValue {
                    delta: isize::try_from(rows).unwrap_or(isize::MAX),
                },
            ),
            ScrollTarget::Row(row) => (
                GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW,
                GhosttyTerminalScrollViewportValue {
                    row: usize::try_from(row).unwrap_or(usize::MAX),
                },
            ),
            ScrollTarget::Prompt(prompts) => (
                GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA_PROMPT,
                GhosttyTerminalScrollViewportValue {
                    delta_prompt: isize::try_from(prompts).unwrap_or(isize::MAX),
                },
            ),
        };
        // SAFETY: the terminal is live and the tag names the union field set above.
        check("ghostty_terminal_scroll_viewport", unsafe {
            ghostty_terminal_scroll_viewport(self.raw, GhosttyTerminalScrollViewport { tag, value })
        })
    }

    pub fn scrollbar(&self) -> Scrollbar {
        let empty = GhosttyTerminalScrollbar {
            total: 0,
            offset: 0,
            len: 0,
        };
        // SAFETY: SCROLLBAR writes a GhosttyTerminalScrollbar.
        let raw = unsafe { self.get_or(GHOSTTY_TERMINAL_DATA_SCROLLBAR, empty) };
        Scrollbar {
            total: raw.total,
            offset: raw.offset,
            len: raw.len,
        }
    }

    pub fn set_theme(&mut self, theme: &Theme) -> Result<(), VtError> {
        let mut palette = color::default_palette();
        for (slot, color) in palette.iter_mut().zip(theme.palette) {
            *slot = color.raw();
        }
        let foreground = theme.foreground.raw();
        let background = theme.background.raw();
        let cursor = theme.cursor.map(Rgb::raw);
        self.set_option(GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, (&raw const foreground).cast())?;
        self.set_option(GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, (&raw const background).cast())?;
        let cursor_ptr = cursor.as_ref().map_or(null(), |color| std::ptr::from_ref(color).cast());
        self.set_option(GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, cursor_ptr)?;
        self.set_option(GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, palette.as_ptr().cast())?;
        self.shared().dark = Some(theme.background.is_dark());
        Ok(())
    }

    pub fn reset(&mut self) {
        self.buttons = 0;
        // SAFETY: the terminal is live; the reset callback only touches Shared.
        unsafe { ghostty_terminal_reset(self.raw) }
        // Only a program's own reset reaches the callback that forgets these.
        self.shared().marks = ShellMarks::default();
    }

    pub fn mode(&self, mode: Mode) -> bool {
        let Some(raw) = mode.raw() else {
            // SAFETY: ACTIVE_SCREEN writes a GhosttyTerminalScreen.
            let screen = unsafe { self.get_or::<GhosttyTerminalScreen>(GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, 0) };
            return screen == GHOSTTY_TERMINAL_SCREEN_ALTERNATE;
        };
        let config = GhosttyTerminalModeConfig {
            mode: raw,
            value: false,
        };
        // SAFETY: MODE reads the mode field and writes the value field of a GhosttyTerminalModeConfig.
        unsafe { self.get_or(GHOSTTY_TERMINAL_DATA_MODE, config) }.value
    }

    // The cursor on the row's last cell, with the next character to go to the next row.
    pub(crate) fn pending_wrap(&self) -> bool {
        self.pending_wrap_or(false)
    }

    // libghostty sets the bit at the last cell with autowrap off too (`CSI ? 7 l`), where the next character
    // overwrites that cell instead of wrapping, so only with autowrap on is a wrap pending. `unknown` answers when the
    // bit cannot be read.
    pub(super) fn pending_wrap_or(&self, unknown: bool) -> bool {
        // SAFETY: CURSOR_PENDING_WRAP writes a bool.
        let bit = unsafe { self.get_or(GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP, unknown) };
        bit && self.mode(Mode::Wraparound)
    }

    pub fn title(&self) -> String {
        self.get_string(GHOSTTY_TERMINAL_DATA_TITLE)
    }

    pub fn working_directory(&self) -> String {
        self.get_string(GHOSTTY_TERMINAL_DATA_PWD)
    }

    fn get_string(&self, data: GhosttyTerminalData) -> String {
        // SAFETY: both callers pass a key that writes a GhosttyString.
        let value = unsafe { self.get_or(data, ghostty_vt_sys::GhosttyString { ptr: null(), len: 0 }) };
        if value.ptr.is_null() || value.len == 0 {
            return String::new();
        }
        // SAFETY: the string is borrowed until the next mutating call, and the copy ends before one can run.
        let bytes = unsafe { std::slice::from_raw_parts(value.ptr, value.len) };
        String::from_utf8_lossy(bytes).into_owned()
    }

    // Reads one key into a value of its documented type; `initial` seeds input fields and is the fallback.
    unsafe fn get_or<T: Copy>(&self, data: GhosttyTerminalData, initial: T) -> T {
        let mut value = initial;
        // SAFETY: the caller pairs the key with the output type the header documents for it.
        let result = unsafe { ghostty_terminal_get(self.raw, data, (&raw mut value).cast()) };
        if result == GHOSTTY_SUCCESS { value } else { initial }
    }

    pub(super) fn hold_started(&mut self) -> Option<Instant> {
        self.shared().held_since
    }

    // A program that has ended cannot finish its synchronized update, so its owner lets the screen show at once.
    pub fn release_render_hold(&mut self) -> bool {
        if self.hold_started().is_none() {
            return false;
        }
        self.end_render_hold();
        true
    }

    // Setting mode 2026 directly fires no callback, so the hold's end is queued here.
    pub(super) fn end_render_hold(&mut self) {
        let config = GhosttyTerminalModeConfig {
            mode: GHOSTTY_MODE_SYNCHRONIZED_OUTPUT,
            value: false,
        };
        if self
            .set_option(GHOSTTY_TERMINAL_OPT_MODE, (&raw const config).cast())
            .is_ok()
        {
            let shared = self.shared();
            shared.held_since = None;
            shared.effects.push(Effect::RenderHold(false));
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // SAFETY: every handle is live or null (each free accepts null); the formatter and search go before the
        // terminal they borrow, and Shared goes last, after the library can no longer call back.
        unsafe {
            ghostty_formatter_free(self.formatter);
            ghostty_search_free(self.search);
            ghostty_key_event_free(self.key_event);
            ghostty_key_encoder_free(self.key_encoder);
            ghostty_mouse_event_free(self.mouse_event);
            ghostty_mouse_encoder_free(self.mouse_encoder);
            ghostty_terminal_free(self.raw);
            drop(Box::from_raw(self.shared));
        }
    }
}
