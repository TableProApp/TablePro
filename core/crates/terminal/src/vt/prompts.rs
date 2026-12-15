use ghostty_vt_sys::{
    GHOSTTY_NO_VALUE, GHOSTTY_ROW_DATA_SEMANTIC_PROMPT, GHOSTTY_ROW_SEMANTIC_NONE,
    GHOSTTY_ROW_SEMANTIC_PROMPT_CONTINUATION, GHOSTTY_SUCCESS, GHOSTTY_TERMINAL_DATA_CURSOR_X,
    GHOSTTY_TERMINAL_DATA_CURSOR_Y, GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS, GHOSTTY_TERMINAL_SCREEN_ALTERNATE,
    GhosttyPointCoordinate, GhosttyRow, GhosttyRowSemanticPrompt, GhosttySelection, ghostty_grid_ref_row,
    ghostty_row_get, ghostty_terminal_select_output,
};

use super::Terminal;
use super::effects::ClipboardTargets;
use super::error::VtError;
use super::selection::EMPTY_SELECTION;

impl Terminal {
    // What the view hears with its keyboard focus; a clipboard write is refused without it (core ADR 0139).
    pub fn set_focused(&mut self, focused: bool) {
        self.shared().focused = focused;
    }

    pub fn set_clipboard_targets(&mut self, targets: ClipboardTargets) {
        self.shared().clipboard = targets;
    }

    // The shell marks its prompts (OSC 133) and the primary screen shows, so a jump or a select has something to use.
    pub fn has_prompt_marks(&mut self) -> bool {
        self.shared().marks.prompt && self.active_screen() != GHOSTTY_TERMINAL_SCREEN_ALTERNATE
    }

    // Selects what the last command printed: the running command's output so far, or at a prompt, the output above
    // it. False with no marks or on the alternate screen; false with nothing left selected when no command has run or
    // the last one printed nothing, so a copy never takes an older selection for its output.
    pub fn select_last_output(&mut self) -> Result<bool, VtError> {
        self.drag = None;
        if !self.has_prompt_marks() {
            return Ok(false);
        }
        self.unselect();
        if !self.shared().marks.output {
            return Ok(false);
        }
        let Some(cell) = self
            .last_output_row()
            .and_then(|row| self.screen_ref(GhosttyPointCoordinate { x: 0, y: row }))
        else {
            return Ok(false);
        };
        let mut selection = EMPTY_SELECTION;
        // SAFETY: the ref is fresh and the out pointer is valid.
        let mut result = unsafe { ghostty_terminal_select_output(self.raw, &raw const cell, &mut selection) };
        if result == GHOSTTY_NO_VALUE
            && let Some(rest) = self.output_past_its_prompt()
        {
            selection = rest;
            result = GHOSTTY_SUCCESS;
        }
        self.install_derived("ghostty_terminal_select_output", result, &selection)
    }

    // The cursor's column and its row counted from the top of the scrollback.
    fn cursor_on_screen(&self) -> Option<GhosttyPointCoordinate> {
        // SAFETY: SCROLLBACK_ROWS writes a size_t, CURSOR_X and CURSOR_Y a uint16_t.
        let (scrollback, x, y) = unsafe {
            (
                self.get_or::<usize>(GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS, 0),
                self.get_or::<u16>(GHOSTTY_TERMINAL_DATA_CURSOR_X, 0),
                self.get_or::<u16>(GHOSTTY_TERMINAL_DATA_CURSOR_Y, 0),
            )
        };
        let y = u32::try_from(scrollback.checked_add(usize::from(y))?).ok()?;
        Some(GhosttyPointCoordinate { x, y })
    }

    // A screen row inside the last command's output, walking up from the cursor past the prompt it sits at.
    fn last_output_row(&self) -> Option<u32> {
        let mut row = self.cursor_on_screen()?.y;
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

    // A running command that printed more than the scrollback holds has pushed its own prompt out, and the library
    // names no output with no prompt left. Every row kept is then that command's.
    fn output_past_its_prompt(&mut self) -> Option<GhosttySelection> {
        let cursor = self.cursor_on_screen()?.y;
        if (0..=cursor).any(|row| self.row_mark(row) != Some(GHOSTTY_ROW_SEMANTIC_NONE)) {
            return None;
        }
        // A carriage return leaves the cursor at the start of a row that still shows text, so the row is read.
        let cursor_row = self.rows(cursor, cursor)?;
        let blank = self.format(Some(&cursor_row), true).trim().is_empty();
        self.rows(0, if blank { cursor.checked_sub(1)? } else { cursor })
    }

    fn rows(&self, first: u32, last: u32) -> Option<GhosttySelection> {
        let (cols, _) = self.size();
        Some(GhosttySelection {
            start: self.screen_ref(GhosttyPointCoordinate { x: 0, y: first })?,
            end: self.screen_ref(GhosttyPointCoordinate {
                x: cols.saturating_sub(1),
                y: last,
            })?,
            rectangle: false,
        })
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
