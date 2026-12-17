// The OSC 8 links of the viewport, read under the terminal's lock with the render state, so a frame names only links
// the screen it shows holds.

use std::collections::HashMap;
use std::ffi::c_void;

use ghostty_vt_sys::{
    GHOSTTY_CELL_DATA_WIDE, GHOSTTY_CELL_WIDE_NARROW, GHOSTTY_CELL_WIDE_SPACER_TAIL, GHOSTTY_OUT_OF_SPACE,
    GHOSTTY_ROW_DATA_HYPERLINK, GHOSTTY_SUCCESS, GhosttyCell, GhosttyCellWide, GhosttyGridRef, GhosttyRow,
    ghostty_cell_get, ghostty_grid_ref_cell, ghostty_grid_ref_hyperlink_uri, ghostty_grid_ref_row, ghostty_row_get,
};

use crate::vt::{CellPoint, Terminal};

// A longer URI is left without an id; its cells keep FrameCell::HYPERLINK.
pub(crate) const URI_LIMIT: usize = 8192;

#[derive(Debug, Default)]
pub(super) struct LinkScan {
    // One per cell, row major; empty when no cell holds a link.
    pub(super) ids: Vec<u32>,
    // The URI of id n at n - 1.
    pub(super) uris: Vec<String>,
    interned: HashMap<String, u32>,
    buffer: Vec<u8>,
}

impl LinkScan {
    pub(super) fn read(&mut self, terminal: &Terminal) {
        self.ids.clear();
        self.uris.clear();
        self.interned.clear();
        let (cols, rows) = terminal.size();
        let width = usize::from(cols);
        for y in 0..rows {
            let Ok(head) = terminal.grid_ref(CellPoint { x: 0, y: y.into() }) else {
                continue;
            };
            if !row_has_links(&head) {
                continue;
            }
            for x in 0..cols {
                let Ok(cell) = terminal.grid_ref(CellPoint { x, y: y.into() }) else {
                    continue;
                };
                let index = usize::from(y) * width + usize::from(x);
                let mut id = self.uri_id(&cell);
                // The right half of a wide character takes its left half's link.
                if id == 0 && x > 0 && spacer_tail(&cell) {
                    id = self.ids.get(index - 1).copied().unwrap_or(0);
                }
                if id == 0 {
                    continue;
                }
                if self.ids.is_empty() {
                    self.ids.resize(width * usize::from(rows), 0);
                }
                if let Some(slot) = self.ids.get_mut(index) {
                    *slot = id;
                }
            }
        }
    }

    // 0 for a cell with no link, or one whose URI is too long or not UTF-8.
    fn uri_id(&mut self, cell: &GhosttyGridRef) -> u32 {
        let mut written = 0usize;
        // SAFETY: a null buffer of length 0 asks only for the size; a cell with no link answers success with 0.
        let sized = unsafe { ghostty_grid_ref_hyperlink_uri(cell, std::ptr::null_mut(), 0, &mut written) };
        if sized != GHOSTTY_OUT_OF_SPACE || written == 0 || written > URI_LIMIT {
            return 0;
        }
        self.buffer.resize(written, 0);
        let mut copied = 0usize;
        // SAFETY: the buffer holds `written` bytes, the size the library asked for.
        let result = unsafe { ghostty_grid_ref_hyperlink_uri(cell, self.buffer.as_mut_ptr(), written, &mut copied) };
        if result != GHOSTTY_SUCCESS {
            return 0;
        }
        let Some(Ok(uri)) = self.buffer.get(..copied).map(std::str::from_utf8) else {
            return 0;
        };
        if let Some(id) = self.interned.get(uri) {
            return *id;
        }
        let Ok(id) = u32::try_from(self.uris.len() + 1) else {
            return 0;
        };
        self.uris.push(uri.to_owned());
        self.interned.insert(uri.to_owned(), id);
        id
    }
}

// The library sets the flag when a cell of the row gets a link and may leave it set after, so it only rules rows out.
fn row_has_links(head: &GhosttyGridRef) -> bool {
    let mut row: GhosttyRow = 0;
    // SAFETY: the ref was just made under the terminal's lock, and the out pointer is valid.
    if unsafe { ghostty_grid_ref_row(head, &mut row) } != GHOSTTY_SUCCESS {
        return false;
    }
    let mut flagged = false;
    // SAFETY: HYPERLINK writes a bool.
    let result = unsafe { ghostty_row_get(row, GHOSTTY_ROW_DATA_HYPERLINK, (&raw mut flagged).cast::<c_void>()) };
    result == GHOSTTY_SUCCESS && flagged
}

fn spacer_tail(at: &GhosttyGridRef) -> bool {
    let mut cell: GhosttyCell = 0;
    // SAFETY: the ref was just made under the terminal's lock, and the out pointer is valid.
    if unsafe { ghostty_grid_ref_cell(at, &mut cell) } != GHOSTTY_SUCCESS {
        return false;
    }
    let mut wide = GHOSTTY_CELL_WIDE_NARROW as GhosttyCellWide;
    // SAFETY: WIDE writes a GhosttyCellWide.
    let result = unsafe { ghostty_cell_get(cell, GHOSTTY_CELL_DATA_WIDE, (&raw mut wide).cast::<c_void>()) };
    result == GHOSTTY_SUCCESS && wide == GHOSTTY_CELL_WIDE_SPACER_TAIL
}
