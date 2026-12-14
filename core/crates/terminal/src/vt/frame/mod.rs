mod links;
mod pack;

use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ghostty_vt_sys::{
    GhosttyRenderState, GhosttyRenderStateRowCells, GhosttyRenderStateRowIterator, GhosttySelection,
    ghostty_render_state_begin_update, ghostty_render_state_end_update, ghostty_render_state_free,
    ghostty_render_state_new, ghostty_render_state_row_cells_free, ghostty_render_state_row_cells_new,
    ghostty_render_state_row_iterator_free, ghostty_render_state_row_iterator_new,
};

use self::links::LinkScan;
use super::error::{check, check_create};
use super::search::SearchSpan;
use super::{Mode, Scrollbar, Terminal, VtError};

// A program that never ends a synchronized update must not freeze the view.
pub(crate) const HOLD_LIMIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
    BlockHollow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub x: u16,
    pub y: u16,
    // 0xRRGGBBAA; alpha 0 means draw it in the foreground color.
    pub color: u32,
    pub style: CursorStyle,
    pub visible: bool,
    pub blinking: bool,
    // False when the viewport is scrolled away from the cursor; x and y are then 0.
    pub in_viewport: bool,
    pub password_input: bool,
    // The program filled the row's last cell, where the cursor stays until the next character wraps to the next row.
    pub pending_wrap: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct FrameRow {
    // With the frame's screen, the row's identity: an equal (screen, id) is the same row across fetches, whatever its
    // y. Each screen numbers its rows on its own, so the same id comes back on the other screen.
    pub id: [u64; 2],
    pub y: u32,
    pub flags: u32,
    pub selection_start: u32,
    // Exclusive.
    pub selection_end: u32,
}

impl FrameRow {
    pub const DIRTY: u32 = 1 << 0;
    pub const SELECTED: u32 = 1 << 1;
    // The row soft-wraps into the next, so its trailing blanks are text the program wrote.
    pub const WRAPPED: u32 = 1 << 2;

    pub const fn dirty(&self) -> bool {
        self.flags & Self::DIRTY != 0
    }

    pub const fn wrapped(&self) -> bool {
        self.flags & Self::WRAPPED != 0
    }

    pub const fn selection(&self) -> Option<(u32, u32)> {
        if self.flags & Self::SELECTED != 0 {
            Some((self.selection_start, self.selection_end))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Underline {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

// Colors are 0xRRGGBBAA, already resolved: defaults filled in, inverse swapped, faint blended, invisible hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct FrameCell {
    // The cell's UTF-8 runs from here to the next cell's offset; blank and spacer cells hold none.
    pub text_offset: u32,
    pub fg: u32,
    pub bg: u32,
    // Alpha 0 means underline in the foreground color.
    pub underline_color: u32,
    pub flags: u16,
    // 0 for the spacer after a wide character, else 1 or 2.
    pub width: u8,
    reserved: u8,
}

impl FrameCell {
    pub const BOLD: u16 = 1 << 0;
    pub const ITALIC: u16 = 1 << 1;
    pub const FAINT: u16 = 1 << 2;
    pub const BLINK: u16 = 1 << 3;
    pub const INVERSE: u16 = 1 << 4;
    pub const INVISIBLE: u16 = 1 << 5;
    pub const STRIKETHROUGH: u16 = 1 << 6;
    pub const OVERLINE: u16 = 1 << 7;
    pub const UNDERLINE_SHIFT: u16 = 8;
    pub const UNDERLINE_MASK: u16 = 0x7 << Self::UNDERLINE_SHIFT;
    pub const HYPERLINK: u16 = 1 << 11;
    pub const SEARCH_MATCH: u16 = 1 << 12;
    pub const SEARCH_CURRENT: u16 = 1 << 13;

    const SEARCH: u16 = Self::SEARCH_MATCH | Self::SEARCH_CURRENT;

    pub const fn underline(&self) -> Underline {
        match (self.flags & Self::UNDERLINE_MASK) >> Self::UNDERLINE_SHIFT {
            0 => Underline::None,
            1 => Underline::Single,
            2 => Underline::Double,
            3 => Underline::Curly,
            4 => Underline::Dotted,
            _ => Underline::Dashed,
        }
    }
}

#[derive(Debug, Default)]
pub struct Frame {
    pub generation: u64,
    pub scrollbar: Scrollbar,
    pub foreground: u32,
    pub background: u32,
    // Frame::PRIMARY or Frame::ALTERNATE.
    pub screen: u32,
    pub cols: u16,
    pub rows: u16,
    pub cursor: Cursor,
    pub full_redraw: bool,
    row_data: Vec<FrameRow>,
    cells: Vec<FrameCell>,
    text: String,
    links: Vec<u32>,
    link_uris: Vec<String>,
}

impl Frame {
    pub const PRIMARY: u32 = 0;
    // The full-screen programs' screen, modes 47, 1047 and 1049, which keeps no scrollback.
    pub const ALTERNATE: u32 = 1;

    pub fn row_data(&self) -> &[FrameRow] {
        &self.row_data
    }

    // Row major, rows * cols long.
    pub fn cells(&self) -> &[FrameCell] {
        &self.cells
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    // The OSC 8 link of each cell, row major, 0 for none; empty when no cell of the frame holds one. A wide character's
    // two cells share its link.
    pub fn links(&self) -> &[u32] {
        &self.links
    }

    pub fn link_at(&self, x: u16, y: u16) -> u32 {
        let index = usize::from(y) * usize::from(self.cols) + usize::from(x);
        match x < self.cols {
            true => self.links.get(index).copied().unwrap_or(0),
            false => 0,
        }
    }

    // The URI of a link id this frame's cells carry, from 1. Each URI has one id per frame.
    pub fn link_uri(&self, id: u32) -> Option<&str> {
        let index = usize::try_from(id).ok()?.checked_sub(1)?;
        self.link_uris.get(index).map(String::as_str)
    }

    pub fn link_count(&self) -> usize {
        self.link_uris.len()
    }

    pub fn row_cells(&self, y: u16) -> &[FrameCell] {
        let cols = usize::from(self.cols);
        let start = usize::from(y) * cols;
        self.cells.get(start..start + cols).unwrap_or_default()
    }

    pub fn cell_text(&self, index: usize) -> &str {
        let Some(cell) = self.cells.get(index) else { return "" };
        let end = self
            .cells
            .get(index + 1)
            .map_or(self.text.len(), |next| next.text_offset as usize);
        self.text.get(cell.text_offset as usize..end).unwrap_or_default()
    }

    // One line per row, trailing blanks kept, wide spacers skipped.
    pub fn row_string(&self, y: u16) -> String {
        let start = usize::from(y) * usize::from(self.cols);
        let mut line = String::new();
        for (offset, cell) in self.row_cells(y).iter().enumerate() {
            match self.cell_text(start + offset) {
                "" if cell.width != 0 => line.push(' '),
                text => line.push_str(text),
            }
        }
        line
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Begun,
    Ready,
}

// One per terminal: the library's render state consumes the terminal's dirty flags, so a second one would miss rows.
pub struct RenderView {
    state: GhosttyRenderState,
    row_iterator: GhosttyRenderStateRowIterator,
    row_cells: GhosttyRenderStateRowCells,
    slot: Arc<AtomicBool>,
    phase: Phase,
    packed: bool,
    frame: Frame,
    previous_text: String,
    grapheme: Vec<u8>,
    scrollbar: Scrollbar,
    screen: u32,
    pending_wrap: bool,
    spans: Vec<SearchSpan>,
    previous_spans: Vec<SearchSpan>,
    matches: Vec<GhosttySelection>,
    scan: LinkScan,
}

// SAFETY: the render state and its iterators own their memory and never reach the terminal outside update().
unsafe impl Send for RenderView {}

impl RenderView {
    pub fn new(terminal: &Terminal) -> Result<Self, VtError> {
        let slot = Arc::clone(&terminal.view);
        if slot
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(VtError::ViewInUse);
        }
        let mut view = Self {
            state: null_mut(),
            row_iterator: null_mut(),
            row_cells: null_mut(),
            slot,
            phase: Phase::Idle,
            packed: false,
            frame: Frame::default(),
            previous_text: String::new(),
            grapheme: vec![0; 64],
            scrollbar: Scrollbar::default(),
            screen: Frame::PRIMARY,
            pending_wrap: false,
            spans: Vec::new(),
            previous_spans: Vec::new(),
            matches: Vec::new(),
            scan: LinkScan::default(),
        };
        // SAFETY: the out pointers are fields of view, and Drop frees whatever was created when a later step fails.
        unsafe {
            check_create("render state", ghostty_render_state_new(null(), &mut view.state))?;
            check_create(
                "row iterator",
                ghostty_render_state_row_iterator_new(null(), &mut view.row_iterator),
            )?;
            check_create(
                "row cells",
                ghostty_render_state_row_cells_new(null(), &mut view.row_cells),
            )?;
        }
        Ok(view)
    }

    // The only step that reads the terminal: call it under the terminal's lock, then frame() after unlocking.
    pub fn update(&mut self, terminal: &mut Terminal) -> Result<(), VtError> {
        if !Arc::ptr_eq(&self.slot, &terminal.view) {
            return Err(VtError::WrongTerminal);
        }
        self.finish_update()?;
        if let Some(since) = terminal.hold_started() {
            if since.elapsed() < HOLD_LIMIT {
                return Ok(());
            }
            terminal.end_render_hold();
        }
        // SAFETY: both handles are live, and &mut Terminal serialises this read with every terminal change.
        check("ghostty_render_state_begin_update", unsafe {
            ghostty_render_state_begin_update(self.state, terminal.raw)
        })?;
        self.phase = Phase::Begun;
        self.scrollbar = terminal.scrollbar();
        self.pending_wrap = terminal.pending_wrap();
        self.screen = match terminal.mode(Mode::AltScreen) {
            true => Frame::ALTERNATE,
            false => Frame::PRIMARY,
        };
        terminal.search_spans(&mut self.spans, &mut self.matches);
        self.scan.read(terminal);
        Ok(())
    }

    // The frame the last fetch packed, read again without the terminal; None before the first.
    pub fn last(&self) -> Option<&Frame> {
        self.packed.then_some(&self.frame)
    }

    // Needs no lock. The frame stays valid until the next call on this view.
    pub fn frame(&mut self) -> Result<&Frame, VtError> {
        self.finish_update()?;
        if self.phase == Phase::Ready {
            self.pack()?;
            self.phase = Phase::Idle;
        } else {
            self.settle();
        }
        Ok(&self.frame)
    }

    pub fn fetch(&mut self, terminal: &mut Terminal) -> Result<&Frame, VtError> {
        self.update(terminal)?;
        self.frame()
    }

    fn finish_update(&mut self) -> Result<(), VtError> {
        if self.phase == Phase::Begun {
            // SAFETY: the render state is live; the end phase touches only its own memory.
            check("ghostty_render_state_end_update", unsafe {
                ghostty_render_state_end_update(self.state)
            })?;
            self.phase = Phase::Ready;
        }
        Ok(())
    }

    // A fetch with nothing new reports nothing dirty.
    fn settle(&mut self) {
        self.frame.full_redraw = false;
        for row in &mut self.frame.row_data {
            row.flags &= !FrameRow::DIRTY;
        }
    }

    #[cfg(test)]
    pub(super) fn capacities(&self) -> [usize; 7] {
        [
            self.frame.row_data.capacity(),
            self.frame.cells.capacity(),
            self.frame.text.capacity(),
            self.previous_text.capacity(),
            self.grapheme.capacity(),
            self.spans.capacity(),
            self.matches.capacity(),
        ]
    }
}

impl Drop for RenderView {
    fn drop(&mut self) {
        // SAFETY: each handle is live or null, and each free accepts null.
        unsafe {
            ghostty_render_state_row_cells_free(self.row_cells);
            ghostty_render_state_row_iterator_free(self.row_iterator);
            ghostty_render_state_free(self.state);
        }
        self.slot.store(false, Ordering::Release);
    }
}
