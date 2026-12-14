use std::ffi::c_void;

use ghostty_vt_sys::{
    GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE, GHOSTTY_CELL_CONTENT_BG_COLOR_RGB, GHOSTTY_CELL_CONTENT_CODEPOINT,
    GHOSTTY_CELL_DATA_CODEPOINT, GHOSTTY_CELL_DATA_CONTENT_TAG, GHOSTTY_CELL_DATA_HAS_HYPERLINK,
    GHOSTTY_CELL_DATA_HAS_STYLING, GHOSTTY_CELL_DATA_HAS_TEXT, GHOSTTY_CELL_DATA_WIDE, GHOSTTY_CELL_WIDE_NARROW,
    GHOSTTY_CELL_WIDE_WIDE, GHOSTTY_CURSOR_STYLE_BAR, GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW,
    GHOSTTY_CURSOR_STYLE_UNDERLINE, GHOSTTY_OUT_OF_SPACE, GHOSTTY_RENDER_STATE_DATA_COLORS,
    GHOSTTY_RENDER_STATE_DATA_COLS, GHOSTTY_RENDER_STATE_DATA_CURSOR, GHOSTTY_RENDER_STATE_DATA_DIRTY,
    GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, GHOSTTY_RENDER_STATE_DATA_ROWS, GHOSTTY_RENDER_STATE_DIRTY_FALSE,
    GHOSTTY_RENDER_STATE_DIRTY_FULL, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR,
    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8,
    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
    GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY, GHOSTTY_RENDER_STATE_ROW_DATA_ID,
    GHOSTTY_RENDER_STATE_ROW_DATA_RAW, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, GHOSTTY_ROW_DATA_WRAP,
    GHOSTTY_STYLE_COLOR_PALETTE, GHOSTTY_STYLE_COLOR_RGB, GHOSTTY_SUCCESS, GhosttyBuffer, GhosttyCell,
    GhosttyCellContentTag, GhosttyCellData, GhosttyCellWide, GhosttyColorRgb, GhosttyRenderState,
    GhosttyRenderStateColors, GhosttyRenderStateCursor, GhosttyRenderStateData, GhosttyRenderStateDirty,
    GhosttyRenderStateRowCells, GhosttyRenderStateRowCellsData, GhosttyRenderStateRowData, GhosttyRenderStateRowId,
    GhosttyRenderStateRowIterator, GhosttyRenderStateRowSelection, GhosttyRow, GhosttyStyle, GhosttyStyleColor,
    ghostty_cell_get, ghostty_render_state_clean, ghostty_render_state_get, ghostty_render_state_row_cells_get,
    ghostty_render_state_row_cells_next, ghostty_render_state_row_get, ghostty_render_state_row_iterator_next,
    ghostty_row_get, sized_init,
};

use super::{Cursor, CursorStyle, FrameCell, FrameRow, RenderView};
use crate::vt::color::{Rgb, blend_half};
use crate::vt::error::{VtError, check};
use crate::vt::search::SearchSpan;

// The style flag bits the frame passes through unchanged: the eight attributes and the underline kind.
const STYLE_BITS: u16 = 0x07FF;

// Each of these reads one key into a value of its documented type; callers pair key and type as the header says.
unsafe fn state_get<T: Copy>(state: GhosttyRenderState, data: GhosttyRenderStateData, initial: T) -> Option<T> {
    let mut value = initial;
    // SAFETY: the caller pairs data with T.
    let result = unsafe { ghostty_render_state_get(state, data, (&raw mut value).cast::<c_void>()) };
    (result == GHOSTTY_SUCCESS).then_some(value)
}

unsafe fn row_get<T: Copy>(
    rows: GhosttyRenderStateRowIterator,
    data: GhosttyRenderStateRowData,
    initial: T,
) -> Option<T> {
    let mut value = initial;
    // SAFETY: the caller pairs data with T and has moved the iterator onto a row.
    let result = unsafe { ghostty_render_state_row_get(rows, data, (&raw mut value).cast::<c_void>()) };
    (result == GHOSTTY_SUCCESS).then_some(value)
}

fn row_wraps(row: GhosttyRow) -> bool {
    let mut wraps = false;
    // SAFETY: WRAP writes a bool, and the row value was read for the iterator's current row.
    let result = unsafe { ghostty_row_get(row, GHOSTTY_ROW_DATA_WRAP, (&raw mut wraps).cast::<c_void>()) };
    result == GHOSTTY_SUCCESS && wraps
}

unsafe fn cells_get<T: Copy>(
    cells: GhosttyRenderStateRowCells,
    data: GhosttyRenderStateRowCellsData,
    initial: T,
) -> Option<T> {
    let mut value = initial;
    // SAFETY: the caller pairs data with T and has moved the cells onto a cell.
    let result = unsafe { ghostty_render_state_row_cells_get(cells, data, (&raw mut value).cast::<c_void>()) };
    (result == GHOSTTY_SUCCESS).then_some(value)
}

unsafe fn cell_get<T: Copy>(cell: GhosttyCell, data: GhosttyCellData, initial: T) -> T {
    let mut value = initial;
    // SAFETY: the caller pairs data with T.
    let result = unsafe { ghostty_cell_get(cell, data, (&raw mut value).cast::<c_void>()) };
    if result == GHOSTTY_SUCCESS { value } else { initial }
}

fn rgba(raw: GhosttyColorRgb) -> u32 {
    Rgb::from_raw(raw).rgba()
}

fn style_color(color: GhosttyStyleColor, palette: &[GhosttyColorRgb; 256]) -> u32 {
    match i32::from(color.tag) {
        GHOSTTY_STYLE_COLOR_PALETTE => {
            // SAFETY: the palette tag says the library wrote the palette field.
            let index = unsafe { color.value.palette };
            rgba(palette[usize::from(index)])
        }
        GHOSTTY_STYLE_COLOR_RGB => {
            // SAFETY: the RGB tag says the library wrote the rgb field.
            rgba(unsafe { color.value.rgb })
        }
        _ => 0,
    }
}

fn cursor_of(raw: &GhosttyRenderStateCursor, colors: &GhosttyRenderStateColors) -> Cursor {
    let style = match raw.visual_style {
        GHOSTTY_CURSOR_STYLE_BAR => CursorStyle::Bar,
        GHOSTTY_CURSOR_STYLE_UNDERLINE => CursorStyle::Underline,
        GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW => CursorStyle::BlockHollow,
        _ => CursorStyle::Block,
    };
    let (x, y) = match (raw.viewport_has_value, raw.wide_tail) {
        // On the tail of a wide character, the cursor covers the character from its head.
        (true, true) => (raw.viewport_x.saturating_sub(1), raw.viewport_y),
        (true, false) => (raw.viewport_x, raw.viewport_y),
        (false, _) => (0, 0),
    };
    Cursor {
        x,
        y,
        color: if colors.cursor_has_value {
            rgba(colors.cursor)
        } else {
            0
        },
        style,
        visible: raw.visible,
        blinking: raw.blinking,
        in_viewport: raw.viewport_has_value,
        password_input: raw.password_input,
        pending_wrap: false,
    }
}

struct Palette<'a> {
    fg: u32,
    bg: u32,
    colors: &'a [GhosttyColorRgb; 256],
}

impl RenderView {
    pub(super) fn pack(&mut self) -> Result<(), VtError> {
        let mut colors: GhosttyRenderStateColors = sized_init();
        let mut cursor: GhosttyRenderStateCursor = sized_init();
        // SAFETY: each key is paired with the output type render.h documents for it.
        let (dirty, cols, rows) = unsafe {
            colors = state_get(self.state, GHOSTTY_RENDER_STATE_DATA_COLORS, colors).unwrap_or(colors);
            cursor = state_get(self.state, GHOSTTY_RENDER_STATE_DATA_CURSOR, cursor).unwrap_or(cursor);
            (
                state_get::<GhosttyRenderStateDirty>(
                    self.state,
                    GHOSTTY_RENDER_STATE_DATA_DIRTY,
                    GHOSTTY_RENDER_STATE_DIRTY_FULL,
                )
                .unwrap_or(GHOSTTY_RENDER_STATE_DIRTY_FULL),
                state_get(self.state, GHOSTTY_RENDER_STATE_DATA_COLS, 0u16).unwrap_or(0),
                state_get(self.state, GHOSTTY_RENDER_STATE_DATA_ROWS, 0u16).unwrap_or(0),
            )
        };
        let full = dirty == GHOSTTY_RENDER_STATE_DIRTY_FULL
            || !self.packed
            || cols != self.frame.cols
            || rows != self.frame.rows;
        let palette = Palette {
            fg: rgba(colors.foreground),
            bg: rgba(colors.background),
            colors: &colors.palette,
        };
        let mut cursor = cursor_of(&cursor, &colors);
        cursor.pending_wrap = cursor.in_viewport && self.pending_wrap;
        let spans_changed = self.spans != self.previous_spans;
        let links_changed = self.scan.ids != self.frame.links || self.scan.uris != self.frame.link_uris;
        let changed = full
            || links_changed
            || dirty != GHOSTTY_RENDER_STATE_DIRTY_FALSE
            || spans_changed
            || cursor != self.frame.cursor
            || self.scrollbar != self.frame.scrollbar
            || self.screen != self.frame.screen
            || palette.fg != self.frame.foreground
            || palette.bg != self.frame.background;
        if full || dirty != GHOSTTY_RENDER_STATE_DIRTY_FALSE {
            self.pack_rows(full, cols, rows, &palette)?;
        } else {
            self.settle();
        }
        self.frame.full_redraw = full;
        self.apply_spans(spans_changed);
        self.previous_spans.clone_from(&self.spans);
        self.frame.cursor = cursor;
        self.frame.scrollbar = self.scrollbar;
        self.frame.screen = self.screen;
        self.frame.foreground = palette.fg;
        self.frame.background = palette.bg;
        // The scan's buffers take the old frame's links, which the next update overwrites.
        std::mem::swap(&mut self.frame.links, &mut self.scan.ids);
        std::mem::swap(&mut self.frame.link_uris, &mut self.scan.uris);
        self.packed = true;
        if changed {
            self.frame.generation += 1;
        }
        // SAFETY: the render state is live; the whole frame was read above.
        check("ghostty_render_state_clean", unsafe {
            ghostty_render_state_clean(self.state)
        })
    }

    fn pack_rows(&mut self, full: bool, cols: u16, rows: u16, palette: &Palette<'_>) -> Result<(), VtError> {
        let width = usize::from(cols);
        if full {
            self.frame.cols = cols;
            self.frame.rows = rows;
            self.frame.cells.clear();
            self.frame.cells.resize(width * usize::from(rows), FrameCell::default());
            self.frame.row_data.clear();
            self.frame.row_data.resize(usize::from(rows), FrameRow::default());
        }
        std::mem::swap(&mut self.frame.text, &mut self.previous_text);
        self.frame.text.clear();
        // SAFETY: ROW_ITERATOR fills the iterator handle passed by address.
        check("ghostty_render_state_get", unsafe {
            ghostty_render_state_get(
                self.state,
                GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                (&raw mut self.row_iterator).cast(),
            )
        })?;
        for y in 0..rows {
            // SAFETY: the iterator was filled from this render state above.
            let more = unsafe { ghostty_render_state_row_iterator_next(self.row_iterator) };
            let base = usize::from(y) * width;
            let (row_dirty, row) = if more {
                self.read_row(y)
            } else {
                (
                    true,
                    FrameRow {
                        y: y.into(),
                        ..FrameRow::default()
                    },
                )
            };
            if full || row_dirty {
                self.pack_cells(more, base, width, palette)?;
            } else {
                self.carry_row(base, width, y + 1 == rows);
            }
            let flags = if full || row_dirty {
                row.flags | FrameRow::DIRTY
            } else {
                row.flags
            };
            if let Some(slot) = self.frame.row_data.get_mut(usize::from(y)) {
                *slot = FrameRow { flags, ..row };
            }
        }
        Ok(())
    }

    fn read_row(&mut self, y: u16) -> (bool, FrameRow) {
        // SAFETY: the iterator sits on a row, and each key is paired with its documented output type.
        let (dirty, raw, id, selection) = unsafe {
            (
                row_get(self.row_iterator, GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY, true).unwrap_or(true),
                row_get::<GhosttyRow>(self.row_iterator, GHOSTTY_RENDER_STATE_ROW_DATA_RAW, 0),
                row_get(
                    self.row_iterator,
                    GHOSTTY_RENDER_STATE_ROW_DATA_ID,
                    GhosttyRenderStateRowId { bits: [0; 2] },
                ),
                row_get(
                    self.row_iterator,
                    GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION,
                    sized_init::<GhosttyRenderStateRowSelection>(),
                ),
            )
        };
        let mut row = FrameRow {
            id: id.map_or([0; 2], |id| id.bits),
            y: y.into(),
            ..FrameRow::default()
        };
        if raw.is_some_and(row_wraps) {
            row.flags |= FrameRow::WRAPPED;
        }
        if let Some(selection) = selection {
            row.flags |= FrameRow::SELECTED;
            row.selection_start = selection.start_x.into();
            row.selection_end = u32::from(selection.end_x) + 1;
        }
        (dirty, row)
    }

    fn pack_cells(&mut self, on_row: bool, base: usize, width: usize, palette: &Palette<'_>) -> Result<(), VtError> {
        if on_row {
            // SAFETY: ROW_DATA_CELLS fills the cells handle passed by address, for the iterator's current row.
            check("ghostty_render_state_row_get", unsafe {
                ghostty_render_state_row_get(
                    self.row_iterator,
                    GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                    (&raw mut self.row_cells).cast(),
                )
            })?;
        }
        for x in 0..width {
            // SAFETY: the cells handle was filled for this row above.
            let cell = if on_row && unsafe { ghostty_render_state_row_cells_next(self.row_cells) } {
                self.read_cell(palette)
            } else {
                FrameCell {
                    text_offset: self.text_offset(),
                    fg: palette.fg,
                    bg: palette.bg,
                    width: 1,
                    ..FrameCell::default()
                }
            };
            if let Some(slot) = self.frame.cells.get_mut(base + x) {
                *slot = cell;
            }
        }
        Ok(())
    }

    fn text_offset(&self) -> u32 {
        u32::try_from(self.frame.text.len()).unwrap_or(u32::MAX)
    }

    // A clean row keeps its cells; only its text moves into the new buffer.
    fn carry_row(&mut self, base: usize, width: usize, last: bool) {
        let cells = &mut self.frame.cells;
        let old_start = cells.get(base).map_or(0, |cell| cell.text_offset as usize);
        let old_end = match last {
            true => self.previous_text.len(),
            false => cells
                .get(base + width)
                .map_or(self.previous_text.len(), |cell| cell.text_offset as usize),
        };
        let new_start = u32::try_from(self.frame.text.len()).unwrap_or(u32::MAX);
        self.frame
            .text
            .push_str(self.previous_text.get(old_start..old_end).unwrap_or_default());
        let old_start = u32::try_from(old_start).unwrap_or(u32::MAX);
        for cell in cells.iter_mut().skip(base).take(width) {
            cell.text_offset = new_start.saturating_add(cell.text_offset.saturating_sub(old_start));
        }
    }

    fn read_cell(&mut self, palette: &Palette<'_>) -> FrameCell {
        let blank: GhosttyStyle = {
            // SAFETY: GhosttyStyle is plain integers; all zero bytes are the default style.
            unsafe { std::mem::zeroed() }
        };
        // SAFETY: the cells handle sits on a cell, and each key is paired with its documented output type.
        let (raw, wide, has_text, hyperlink, tag, style, own_fg, own_bg) = unsafe {
            let raw = cells_get(
                self.row_cells,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW,
                0 as GhosttyCell,
            )
            .unwrap_or(0);
            let tag = cell_get(
                raw,
                GHOSTTY_CELL_DATA_CONTENT_TAG,
                GHOSTTY_CELL_CONTENT_CODEPOINT as GhosttyCellContentTag,
            );
            let styled = cell_get(raw, GHOSTTY_CELL_DATA_HAS_STYLING, false);
            let has_bg =
                styled || tag == GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE || tag == GHOSTTY_CELL_CONTENT_BG_COLOR_RGB;
            let black = GhosttyColorRgb { r: 0, g: 0, b: 0 };
            (
                raw,
                cell_get(raw, GHOSTTY_CELL_DATA_WIDE, GHOSTTY_CELL_WIDE_NARROW as GhosttyCellWide),
                cell_get(raw, GHOSTTY_CELL_DATA_HAS_TEXT, false),
                cell_get(raw, GHOSTTY_CELL_DATA_HAS_HYPERLINK, false),
                tag,
                if styled {
                    cells_get(self.row_cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, blank).unwrap_or(blank)
                } else {
                    blank
                },
                if styled {
                    cells_get(self.row_cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR, black)
                } else {
                    None
                },
                if has_bg {
                    cells_get(self.row_cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR, black)
                } else {
                    None
                },
            )
        };
        let mut fg = own_fg.map_or(palette.fg, rgba);
        let mut bg = own_bg.map_or(palette.bg, rgba);
        let flags = style.flags & STYLE_BITS;
        if flags & FrameCell::INVERSE != 0 {
            std::mem::swap(&mut fg, &mut bg);
        }
        if flags & FrameCell::FAINT != 0 {
            fg = blend_half(fg, bg);
        }
        if flags & FrameCell::INVISIBLE != 0 {
            fg = bg;
        }
        let text_offset = self.text_offset();
        let width = match wide {
            GHOSTTY_CELL_WIDE_NARROW => 1,
            GHOSTTY_CELL_WIDE_WIDE => 2,
            _ => 0,
        };
        if has_text && width != 0 {
            self.push_text(raw, tag);
        }
        FrameCell {
            text_offset,
            fg,
            bg,
            underline_color: style_color(style.underline_color, palette.colors),
            flags: if hyperlink { flags | FrameCell::HYPERLINK } else { flags },
            width,
            reserved: 0,
        }
    }

    fn push_text(&mut self, raw: GhosttyCell, tag: GhosttyCellContentTag) {
        if tag == GHOSTTY_CELL_CONTENT_CODEPOINT {
            // SAFETY: CODEPOINT writes a u32.
            let codepoint = unsafe { cell_get(raw, GHOSTTY_CELL_DATA_CODEPOINT, 0u32) };
            self.frame
                .text
                .push(char::from_u32(codepoint).unwrap_or(char::REPLACEMENT_CHARACTER));
            return;
        }
        for _ in 0..2 {
            let mut buffer = GhosttyBuffer {
                ptr: self.grapheme.as_mut_ptr(),
                cap: self.grapheme.len(),
                len: 0,
            };
            // SAFETY: the buffer is valid for cap bytes; the cells handle sits on this cell.
            let result = unsafe {
                ghostty_render_state_row_cells_get(
                    self.row_cells,
                    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8,
                    (&raw mut buffer).cast(),
                )
            };
            match result {
                GHOSTTY_SUCCESS => {
                    let bytes = self.grapheme.get(..buffer.len).unwrap_or_default();
                    match std::str::from_utf8(bytes) {
                        Ok(text) => self.frame.text.push_str(text),
                        Err(_) => self.frame.text.push(char::REPLACEMENT_CHARACTER),
                    }
                    return;
                }
                GHOSTTY_OUT_OF_SPACE => self.grapheme.resize(buffer.len, 0),
                _ => break,
            }
        }
        self.frame.text.push(char::REPLACEMENT_CHARACTER);
    }

    fn apply_spans(&mut self, changed: bool) {
        let width = usize::from(self.frame.cols);
        if changed {
            for span in &self.previous_spans {
                let base = span.y as usize * width;
                for cell in self.frame.cells.iter_mut().skip(base).take(width) {
                    cell.flags &= !FrameCell::SEARCH;
                }
                mark_dirty(&mut self.frame.row_data, span);
            }
        }
        for span in &self.spans {
            let base = span.y as usize * width;
            let bits = if span.current {
                FrameCell::SEARCH
            } else {
                FrameCell::SEARCH_MATCH
            };
            let cells = self.frame.cells.iter_mut().skip(base + usize::from(span.start));
            for cell in cells.take(usize::from(span.end.saturating_sub(span.start)) + 1) {
                cell.flags |= bits;
            }
            if changed {
                mark_dirty(&mut self.frame.row_data, span);
            }
        }
    }
}

fn mark_dirty(rows: &mut [FrameRow], span: &SearchSpan) {
    if let Some(row) = rows.get_mut(span.y as usize) {
        row.flags |= FrameRow::DIRTY;
    }
}
