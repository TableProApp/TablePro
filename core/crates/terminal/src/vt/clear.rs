use std::fmt::Write;

use ghostty_vt_sys::{
    GHOSTTY_FORMATTER_EXTRA_SCROLLING_REGION, GHOSTTY_FORMATTER_EXTRAS_NONE, GHOSTTY_FORMATTER_FORMAT_VT,
    GHOSTTY_NO_VALUE, GHOSTTY_SUCCESS, GHOSTTY_TERMINAL_BOUNDARY_GROUND, GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP,
    GHOSTTY_TERMINAL_DATA_CURSOR_X, GHOSTTY_TERMINAL_DATA_CURSOR_Y, GHOSTTY_TERMINAL_DATA_VT_GROUND, GhosttySelection,
    GhosttyTerminalWriteStop, ghostty_terminal_vt_write_until, sized_init,
};

use super::{CellPoint, Mode, ScrollTarget, Terminal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    Done,
    // The screen's state would change what the clear's sequence does, so the screen and the cursor stay and only the
    // scrollback goes.
    ScrollbackOnly,
    // The program's output stopped inside a sequence, which the terminal's own would split; clear once it ends.
    MidSequence,
    // A full-screen program owns that screen and draws all of it.
    AlternateScreen,
}

impl Terminal {
    // Fed to the terminal as output would be, so the program hears nothing.
    pub fn clear(&mut self) -> Clear {
        // Before the sequence check: the one pending could be the program leaving this screen, and a clear run then
        // would erase the primary screen it puts back.
        if self.mode(Mode::AltScreen) {
            return Clear::AlternateScreen;
        }
        // SAFETY: VT_GROUND writes a bool.
        if !unsafe { self.get_or(GHOSTTY_TERMINAL_DATA_VT_GROUND, true) } {
            return Clear::MidSequence;
        }
        // SAFETY: CURSOR_X and CURSOR_Y write a u16, the cursor's place in the active area.
        let (x, y) = unsafe {
            (
                self.get_or(GHOSTTY_TERMINAL_DATA_CURSOR_X, 0u16),
                self.get_or(GHOSTTY_TERMINAL_DATA_CURSOR_Y, 0u16),
            )
        };
        let full = self.moves_rows_as_written();
        self.clear_selection();
        let mut sequence = String::from("\x1b[3J");
        if full {
            let (_, rows) = self.size();
            // DL, since ED keeps text the program protected with SPA and EPA.
            let below = rows.saturating_sub(y).saturating_sub(1);
            if below > 0 {
                let _ = write!(sequence, "\x1b[{};1H\x1b[{below}M", u32::from(y) + 2);
            }
            // Lines deleted at the top never reach the scrollback, where a scroll up could put them.
            if y > 0 {
                let _ = write!(sequence, "\x1b[H\x1b[{y}M");
            }
            let _ = write!(sequence, "\x1b[1;{}H", u32::from(x) + 1);
        }
        self.write(sequence.as_bytes());
        if let Err(error) = self.scroll_viewport(ScrollTarget::Bottom) {
            tracing::debug!(code = error.code(), "the cleared viewport stayed where it was");
        }
        match full {
            true => Clear::Done,
            false => Clear::ScrollbackOnly,
        }
    }

    // CUP counts from the screen's corner, and DL reaches every row, only with no origin mode, no left and right
    // margins, and a scrolling region over the whole screen: rows below a shorter one only ED reaches, and it keeps
    // protected text. The last CUP would also drop a pending wrap, so the next character would overwrite the row's
    // last cell.
    fn moves_rows_as_written(&mut self) -> bool {
        // SAFETY: CURSOR_PENDING_WRAP writes a bool.
        let pending_wrap = unsafe { self.get_or(GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP, true) };
        if pending_wrap || self.mode(Mode::Origin) || self.mode(Mode::LeftRightMargins) {
            return false;
        }
        let (_, rows) = self.size();
        self.top_and_bottom_margins() == Some((0, rows.saturating_sub(1)))
    }

    // libghostty-vt 1.1.0 has no getter for the margins. Its formatter writes them as DECSTBM after the text, and only
    // when they are not the whole screen, so the bytes that extra adds to the same one-cell format are the margins.
    fn top_and_bottom_margins(&mut self) -> Option<(u16, u16)> {
        let corner = self.grid_ref(CellPoint::default()).ok()?;
        let cell = GhosttySelection {
            start: corner,
            end: corner,
            rectangle: false,
        };
        let text = self.format_bytes(
            GHOSTTY_FORMATTER_FORMAT_VT,
            GHOSTTY_FORMATTER_EXTRAS_NONE,
            Some(&cell),
            false,
        )?;
        let with_margins = self.format_bytes(
            GHOSTTY_FORMATTER_FORMAT_VT,
            GHOSTTY_FORMATTER_EXTRA_SCROLLING_REGION,
            Some(&cell),
            false,
        )?;
        let added = with_margins.strip_prefix(text.as_slice())?;
        if added.is_empty() {
            let (_, rows) = self.size();
            return Some((0, rows.saturating_sub(1)));
        }
        top_and_bottom(added)
    }

    // Nothing when the stream is already between sequences, all of it when the sequence goes on past `bytes`.
    pub fn write_to_ground(&mut self, bytes: &[u8]) -> usize {
        let mut stop: GhosttyTerminalWriteStop = sized_init();
        let boundary = u32::try_from(GHOSTTY_TERMINAL_BOUNDARY_GROUND).unwrap_or(1);
        // SAFETY: the terminal is live, the slice is valid for its length and the stop is a sized local.
        let result =
            unsafe { ghostty_terminal_vt_write_until(self.raw, bytes.as_ptr(), bytes.len(), boundary, &mut stop) };
        match result {
            GHOSTTY_SUCCESS | GHOSTTY_NO_VALUE => stop.consumed.min(bytes.len()),
            _ => {
                self.write(bytes);
                bytes.len()
            }
        }
    }
}

// `ESC [ top ; bottom r`, 1-based, as rows from 0.
fn top_and_bottom(sequence: &[u8]) -> Option<(u16, u16)> {
    let rest = sequence.strip_prefix(b"\x1b[")?;
    let end = rest.iter().position(|byte| *byte == b'r')?;
    let (top, bottom) = std::str::from_utf8(rest.get(..end)?).ok()?.split_once(';')?;
    let row = |number: &str| number.parse::<u16>().ok()?.checked_sub(1);
    Some((row(top)?, row(bottom)?))
}
