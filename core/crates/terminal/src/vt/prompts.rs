use ghostty_vt_sys::{
    GHOSTTY_ROW_DATA_SEMANTIC_PROMPT, GHOSTTY_ROW_SEMANTIC_NONE, GHOSTTY_ROW_SEMANTIC_PROMPT_CONTINUATION,
    GHOSTTY_SUCCESS, GHOSTTY_TERMINAL_DATA_CURSOR_Y, GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS,
    GHOSTTY_TERMINAL_SCREEN_ALTERNATE, GhosttyPointCoordinate, GhosttyRow, GhosttyRowSemanticPrompt,
    ghostty_grid_ref_row, ghostty_row_get, ghostty_terminal_select_output,
};

use super::Terminal;
use super::error::VtError;
use super::selection::EMPTY_SELECTION;

impl Terminal {
    // What the view hears with its keyboard focus; a clipboard write is refused without it (core ADR 0137).
    pub fn set_focused(&mut self, focused: bool) {
        self.shared().focused = focused;
    }

    // The shell marks its prompts (OSC 133) and the primary screen shows, so a jump or a select has something to use.
    pub fn has_prompt_marks(&mut self) -> bool {
        self.shared().prompts && self.active_screen() != GHOSTTY_TERMINAL_SCREEN_ALTERNATE
    }

    // Selects what the last command printed: the running command's output so far, or at a prompt, the output above
    // it. False with no marks, on the alternate screen, or when that command printed nothing.
    pub fn select_last_output(&mut self) -> Result<bool, VtError> {
        self.drag = None;
        if !self.has_prompt_marks() {
            return Ok(false);
        }
        let Some(row) = self.last_output_row() else {
            return Ok(false);
        };
        let Some(cell) = self.screen_ref(GhosttyPointCoordinate { x: 0, y: row }) else {
            return Ok(false);
        };
        let mut selection = EMPTY_SELECTION;
        // SAFETY: the ref is fresh and the out pointer is valid.
        let result = unsafe { ghostty_terminal_select_output(self.raw, &raw const cell, &mut selection) };
        self.install_derived("ghostty_terminal_select_output", result, &selection)
    }

    // A screen row inside the last command's output, walking up from the cursor past the prompt it sits at.
    fn last_output_row(&self) -> Option<u32> {
        // SAFETY: SCROLLBACK_ROWS writes a size_t and CURSOR_Y a uint16_t.
        let (scrollback, cursor) = unsafe {
            (
                self.get_or::<usize>(GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS, 0),
                self.get_or::<u16>(GHOSTTY_TERMINAL_DATA_CURSOR_Y, 0),
            )
        };
        let mut row = u32::try_from(scrollback.checked_add(usize::from(cursor))?).ok()?;
        let mut mark = self.row_mark(row)?;
        if mark == GHOSTTY_ROW_SEMANTIC_NONE {
            return Some(row);
        }
        while mark == GHOSTTY_ROW_SEMANTIC_PROMPT_CONTINUATION {
            row = row.checked_sub(1)?;
            mark = self.row_mark(row)?;
        }
        let above = row.checked_sub(1)?;
        (self.row_mark(above)? == GHOSTTY_ROW_SEMANTIC_NONE).then_some(above)
    }

    fn row_mark(&self, y: u32) -> Option<GhosttyRowSemanticPrompt> {
        let cell = self.screen_ref(GhosttyPointCoordinate { x: 0, y })?;
        let mut row: GhosttyRow = 0;
        // SAFETY: the ref is fresh and the out pointer is valid.
        if unsafe { ghostty_grid_ref_row(&raw const cell, &mut row) } != GHOSTTY_SUCCESS {
            return None;
        }
        let mut mark: GhosttyRowSemanticPrompt = GHOSTTY_ROW_SEMANTIC_NONE;
        // SAFETY: SEMANTIC_PROMPT writes a GhosttyRowSemanticPrompt; the row is read before any mutating call.
        let result = unsafe { ghostty_row_get(row, GHOSTTY_ROW_DATA_SEMANTIC_PROMPT, (&raw mut mark).cast()) };
        (result == GHOSTTY_SUCCESS).then_some(mark)
    }
}
