use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{null, null_mut};

use ghostty_vt_sys::{
    GHOSTTY_FORMATTER_EXTRAS_DEFAULT, GHOSTTY_FORMATTER_FORMAT_PLAIN, GHOSTTY_FORMATTER_OPT_EMIT,
    GHOSTTY_FORMATTER_OPT_EXTRAS, GHOSTTY_FORMATTER_OPT_SELECTION, GHOSTTY_FORMATTER_OPT_TRIM,
    GHOSTTY_FORMATTER_OPT_UNWRAP, GHOSTTY_INVALID_VALUE, GHOSTTY_NO_VALUE, GHOSTTY_POINT_TAG_SCREEN,
    GHOSTTY_POINT_TAG_VIEWPORT, GHOSTTY_SUCCESS, GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, GHOSTTY_TERMINAL_DATA_SELECTION,
    GHOSTTY_TERMINAL_OPT_SELECTION, GHOSTTY_TERMINAL_SCREEN_ALTERNATE, GhosttyFormatterExtras, GhosttyFormatterFormat,
    GhosttyFormatterOption, GhosttyGridRef, GhosttyPoint, GhosttyPointCoordinate, GhosttyPointValue, GhosttyResult,
    GhosttySelection, GhosttyTerminalScreen, GhosttyTerminalSelectLineOptions, GhosttyTerminalSelectWordOptions,
    GhosttyTrackedGridRef, GhosttyWriter, ghostty_formatter_format, ghostty_formatter_set, ghostty_terminal_get,
    ghostty_terminal_grid_ref, ghostty_terminal_grid_ref_track, ghostty_terminal_select_all,
    ghostty_terminal_select_line, ghostty_terminal_select_word, ghostty_tracked_grid_ref_free,
    ghostty_tracked_grid_ref_point, sized_init,
};

use super::Terminal;
use super::error::{VtError, check, check_create};

// A cell in viewport coordinates: column x, row y from the top of what is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CellPoint {
    pub x: u16,
    pub y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextRange {
    // One line per screen row, as an accessibility client reads the screen.
    Viewport,
    // The whole buffer, scrollback and the active area, with wrapped lines joined.
    Scrollback,
    // The active selection with wrapped lines joined, the text a copy puts on the clipboard.
    Selection,
}

// A drag's first cell, on the screen that was active when the drag began. On the primary screen libghostty-vt moves
// it with its content as the viewport scrolls, output scrolls the screen and the scrollback is trimmed. The alternate
// screen has no scrollback and a program clears it each time it enters, so there the first cell is the viewport's.
pub(super) struct DragStart {
    cell: Option<GhosttyTrackedGridRef>,
    viewport: CellPoint,
    screen: GhosttyTerminalScreen,
}

impl Drop for DragStart {
    fn drop(&mut self) {
        if let Some(cell) = self.cell {
            // SAFETY: the ref came from ghostty_terminal_grid_ref_track and is freed once; the library allows a free
            // after its terminal is gone.
            unsafe { ghostty_tracked_grid_ref_free(cell) }
        }
    }
}

pub(super) const EMPTY_REF: GhosttyGridRef = GhosttyGridRef {
    node: null_mut(),
    x: 0,
    y: 0,
};
pub(super) const EMPTY_SELECTION: GhosttySelection = GhosttySelection {
    start: EMPTY_REF,
    end: EMPTY_REF,
    rectangle: false,
};

impl Terminal {
    // A viewport point past the grid would resolve to a row below the viewport while it is scrolled into history.
    fn check_visible(&self, at: CellPoint) -> Result<(), VtError> {
        let (cols, rows) = self.size();
        match at.x < cols && at.y < u32::from(rows) {
            true => Ok(()),
            false => Err(VtError::InvalidPoint { x: at.x, y: at.y }),
        }
    }

    pub(super) fn grid_ref(&self, at: CellPoint) -> Result<GhosttyGridRef, VtError> {
        let mut grid_ref = EMPTY_REF;
        // SAFETY: the terminal is live and the out pointer is valid; the ref is used before any mutating call.
        let result = unsafe { ghostty_terminal_grid_ref(self.raw, Self::grid_point(at), &mut grid_ref) };
        match result {
            GHOSTTY_SUCCESS => Ok(grid_ref),
            _ => Err(VtError::InvalidPoint { x: at.x, y: at.y }),
        }
    }

    fn install(&mut self, selection: &GhosttySelection) -> Result<(), VtError> {
        self.set_option(GHOSTTY_TERMINAL_OPT_SELECTION, std::ptr::from_ref(selection).cast())
    }

    pub(super) fn install_derived(
        &mut self,
        call: &'static str,
        result: GhosttyResult,
        selection: &GhosttySelection,
    ) -> Result<bool, VtError> {
        match result {
            GHOSTTY_NO_VALUE => Ok(false),
            result => {
                check(call, result)?;
                self.install(selection)?;
                Ok(true)
            }
        }
    }

    fn grid_point(at: CellPoint) -> GhosttyPoint {
        GhosttyPoint {
            tag: GHOSTTY_POINT_TAG_VIEWPORT,
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate { x: at.x, y: at.y },
            },
        }
    }

    pub(super) fn screen_ref(&self, at: GhosttyPointCoordinate) -> Option<GhosttyGridRef> {
        let point = GhosttyPoint {
            tag: GHOSTTY_POINT_TAG_SCREEN,
            value: GhosttyPointValue { coordinate: at },
        };
        let mut grid_ref = EMPTY_REF;
        // SAFETY: the terminal is live and the out pointer is valid; the ref is used before any mutating call.
        let result = unsafe { ghostty_terminal_grid_ref(self.raw, point, &mut grid_ref) };
        (result == GHOSTTY_SUCCESS).then_some(grid_ref)
    }

    pub(super) fn active_screen(&self) -> GhosttyTerminalScreen {
        // SAFETY: ACTIVE_SCREEN writes a GhosttyTerminalScreen.
        unsafe { self.get_or::<GhosttyTerminalScreen>(GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, 0) }
    }

    // A drag starts on a cell: the selection goes, and later extends run from that cell wherever its content moves.
    pub fn begin_selection(&mut self, at: CellPoint) -> Result<(), VtError> {
        self.drag = None;
        self.check_visible(at)?;
        let screen = self.active_screen();
        let cell = match screen {
            GHOSTTY_TERMINAL_SCREEN_ALTERNATE => {
                self.grid_ref(at)?;
                None
            }
            _ => {
                let mut cell: GhosttyTrackedGridRef = null_mut();
                // SAFETY: the terminal is live and the out pointer is valid; DragStart frees what this creates.
                match unsafe { ghostty_terminal_grid_ref_track(self.raw, Self::grid_point(at), &mut cell) } {
                    GHOSTTY_INVALID_VALUE => return Err(VtError::InvalidPoint { x: at.x, y: at.y }),
                    result => check_create("tracked grid ref", result)?,
                }
                Some(cell)
            }
        };
        let start = DragStart {
            cell,
            viewport: at,
            screen,
        };
        self.unselect();
        self.drag = Some(start);
        Ok(())
    }

    // The drag's first cell as a ref, or None once nothing names it: it left the scrollback, or the screen it began on
    // is not the one shown.
    fn drag_start(&self, drag: &DragStart) -> Option<GhosttyGridRef> {
        if drag.screen != self.active_screen() {
            return None;
        }
        let Some(cell) = drag.cell else {
            return self.grid_ref(drag.viewport).ok();
        };
        let mut first = GhosttyPointCoordinate { x: 0, y: 0 };
        // SAFETY: the tracked ref is live and the out pointer is valid. A screen point counts from the top of the
        // scrollback, so one above or below the viewport still names a cell.
        let result = unsafe { ghostty_tracked_grid_ref_point(cell, GHOSTTY_POINT_TAG_SCREEN, &mut first) };
        (result == GHOSTTY_SUCCESS).then(|| self.screen_ref(first)).flatten()
    }

    // Selects from the drag's first cell to a viewport cell. False with no drag under way; a first cell nothing names
    // any more ends the drag and clears the selection.
    pub fn extend_selection(&mut self, to: CellPoint, rectangle: bool) -> Result<bool, VtError> {
        let Some(drag) = &self.drag else {
            return Ok(false);
        };
        let Some(start) = self.drag_start(drag) else {
            self.drag = None;
            self.unselect();
            return Ok(false);
        };
        self.check_visible(to)?;
        let selection = GhosttySelection {
            start,
            end: self.grid_ref(to)?,
            rectangle,
        };
        self.install(&selection)?;
        Ok(true)
    }

    // The selection stays as the drag left it, unless its first cell has gone since the last extend: output can trim
    // it while the pointer rests, and the selection would then run from other text. False when that cleared it.
    pub fn end_selection(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return true;
        };
        if self.drag_start(&drag).is_some() {
            return true;
        }
        self.unselect();
        false
    }

    pub fn select(&mut self, start: CellPoint, end: CellPoint, rectangle: bool) -> Result<(), VtError> {
        self.drag = None;
        self.check_visible(start)?;
        self.check_visible(end)?;
        let selection = GhosttySelection {
            start: self.grid_ref(start)?,
            end: self.grid_ref(end)?,
            rectangle,
        };
        self.install(&selection)
    }

    pub fn select_word(&mut self, at: CellPoint) -> Result<bool, VtError> {
        self.drag = None;
        let mut options: GhosttyTerminalSelectWordOptions = sized_init();
        options.ref_ = self.grid_ref(at)?;
        let mut selection = EMPTY_SELECTION;
        // SAFETY: the options hold a fresh ref and default boundaries; the out pointer is valid.
        let result = unsafe { ghostty_terminal_select_word(self.raw, &raw const options, &mut selection) };
        self.install_derived("ghostty_terminal_select_word", result, &selection)
    }

    pub fn select_line(&mut self, at: CellPoint) -> Result<bool, VtError> {
        self.drag = None;
        let mut options: GhosttyTerminalSelectLineOptions = sized_init();
        options.ref_ = self.grid_ref(at)?;
        let mut selection = EMPTY_SELECTION;
        // SAFETY: the options hold a fresh ref and default whitespace; the out pointer is valid.
        let result = unsafe { ghostty_terminal_select_line(self.raw, &raw const options, &mut selection) };
        self.install_derived("ghostty_terminal_select_line", result, &selection)
    }

    pub fn select_all(&mut self) -> Result<bool, VtError> {
        self.drag = None;
        let mut selection = EMPTY_SELECTION;
        // SAFETY: the terminal is live and the out pointer is valid.
        let result = unsafe { ghostty_terminal_select_all(self.raw, &mut selection) };
        self.install_derived("ghostty_terminal_select_all", result, &selection)
    }

    pub fn clear_selection(&mut self) {
        self.drag = None;
        self.unselect();
    }

    pub(super) fn unselect(&mut self) {
        if let Err(error) = self.set_option(GHOSTTY_TERMINAL_OPT_SELECTION, null()) {
            tracing::warn!(code = error.code(), "clearing the selection failed");
        }
    }

    pub fn has_selection(&self) -> bool {
        self.active_selection().is_some()
    }

    fn active_selection(&self) -> Option<GhosttySelection> {
        let mut selection = EMPTY_SELECTION;
        // SAFETY: SELECTION writes a GhosttySelection snapshot, used before any mutating call.
        let result =
            unsafe { ghostty_terminal_get(self.raw, GHOSTTY_TERMINAL_DATA_SELECTION, (&raw mut selection).cast()) };
        (result == GHOSTTY_SUCCESS).then_some(selection)
    }

    pub fn selection_text(&mut self) -> Option<String> {
        let selection = self.active_selection()?;
        Some(self.format(Some(&selection), true))
    }

    pub fn text(&mut self, range: TextRange) -> String {
        match range {
            TextRange::Viewport => {
                let (cols, rows) = self.size();
                let corners = (
                    self.grid_ref(CellPoint { x: 0, y: 0 }),
                    self.grid_ref(CellPoint {
                        x: cols.saturating_sub(1),
                        y: u32::from(rows.saturating_sub(1)),
                    }),
                );
                match corners {
                    (Ok(start), Ok(end)) => self.format(
                        Some(&GhosttySelection {
                            start,
                            end,
                            rectangle: false,
                        }),
                        false,
                    ),
                    _ => String::new(),
                }
            }
            TextRange::Scrollback => self.format(None, true),
            TextRange::Selection => self.selection_text().unwrap_or_default(),
        }
    }

    pub(super) fn format(&mut self, selection: Option<&GhosttySelection>, unwrap: bool) -> String {
        let Some(out) = self.format_bytes(
            GHOSTTY_FORMATTER_FORMAT_PLAIN,
            GHOSTTY_FORMATTER_EXTRAS_DEFAULT,
            selection,
            unwrap,
        ) else {
            return String::new();
        };
        String::from_utf8(out).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    }

    pub(super) fn format_bytes(
        &mut self,
        emit: GhosttyFormatterFormat,
        extras: GhosttyFormatterExtras,
        selection: Option<&GhosttySelection>,
        unwrap: bool,
    ) -> Option<Vec<u8>> {
        let trim = true;
        let selection_ptr = selection.map_or(null(), |selection| std::ptr::from_ref(selection).cast());
        let options: [(GhosttyFormatterOption, *const c_void); 5] = [
            (GHOSTTY_FORMATTER_OPT_EMIT, (&raw const emit).cast()),
            (GHOSTTY_FORMATTER_OPT_EXTRAS, (&raw const extras).cast()),
            (GHOSTTY_FORMATTER_OPT_UNWRAP, (&raw const unwrap).cast()),
            (GHOSTTY_FORMATTER_OPT_TRIM, (&raw const trim).cast()),
            (GHOSTTY_FORMATTER_OPT_SELECTION, selection_ptr),
        ];
        for (option, value) in options {
            // SAFETY: the formatter is live and each value has the type its option names; the formatter copies it.
            if unsafe { ghostty_formatter_set(self.formatter, option, value) } != GHOSTTY_SUCCESS {
                return None;
            }
        }
        let mut out: Vec<u8> = Vec::new();
        let writer = GhosttyWriter {
            write: Some(append),
            userdata: (&raw mut out).cast(),
        };
        // SAFETY: the formatter borrows a live terminal, and the writer's Vec outlives the call.
        let result = unsafe { ghostty_formatter_format(self.formatter, writer) };
        // SAFETY: a null selection puts the formatter back to the whole screen, so no stale refs stay inside it.
        unsafe { ghostty_formatter_set(self.formatter, GHOSTTY_FORMATTER_OPT_SELECTION, null()) };
        (result == GHOSTTY_SUCCESS).then_some(out)
    }
}

unsafe extern "C" fn append(userdata: *mut c_void, data: *const u8, len: usize) -> bool {
    if userdata.is_null() || (data.is_null() && len > 0) {
        return false;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: userdata is the Vec format_bytes() lent for the duration of the call.
        let out = unsafe { &mut *userdata.cast::<Vec<u8>>() };
        if len > 0 {
            // SAFETY: the library vouches for data and len for the duration of the call.
            out.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
        }
        true
    }))
    .unwrap_or(false)
}
