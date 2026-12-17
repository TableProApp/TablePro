use std::path::PathBuf;
use std::sync::PoisonError;

use super::{Session, SessionError, SessionEvent, TermSize};
use crate::vt::{
    CellPoint, Clear, Mode, ScrollTarget, SearchDirection, SearchMatch, SearchState, TextRange, Theme, VtError,
};

// Every call that changes what the view shows queues a Redraw, so the owner has one trigger to draw on.
impl Session {
    // The terminal reflows first, then the program hears of the new size. An unchanged size does nothing.
    pub fn resize(&self, size: TermSize) -> Result<(), SessionError> {
        if size.cols == 0 || size.rows == 0 {
            return Err(VtError::InvalidSize {
                cols: size.cols,
                rows: size.rows,
            }
            .into());
        }
        let inner = self.inner();
        let mut current = inner.size.lock().unwrap_or_else(PoisonError::into_inner);
        if *current == size {
            return Ok(());
        }
        let (resized, effects) = {
            let mut screen = inner.screen();
            let resized = screen
                .terminal
                .resize(size.cols, size.rows, size.cell_width_px, size.cell_height_px);
            (resized, inner.take_effects(&mut screen))
        };
        if let Err(error) = resized {
            drop(current);
            inner.apply(effects, false);
            return Err(error.into());
        }
        *current = size;
        // A program that has ended has no terminal left to resize, while the view still shows its last screen.
        let result = match self.is_closed() || self.exit_status().is_some() {
            true => Ok(()),
            false => inner.device.resize(size.pty()).map_err(SessionError::ResizeFailed),
        };
        drop(current);
        // After the size lock too: the wake can run the owner's code.
        inner.apply(effects, true);
        result
    }

    pub fn size(&self) -> TermSize {
        *self.inner().size.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn scroll(&self, target: ScrollTarget) -> Result<(), SessionError> {
        Ok(self
            .inner()
            .locked(true, |screen| screen.terminal.scroll_viewport(target))?)
    }

    pub fn set_theme(&self, theme: &Theme) -> Result<(), SessionError> {
        Ok(self.inner().locked(true, |screen| screen.terminal.set_theme(theme))?)
    }

    pub fn mode(&self, mode: Mode) -> bool {
        self.inner().screen().terminal.mode(mode)
    }

    // When true, a click or drag goes to the program through mouse() instead of selecting text.
    pub fn mouse_tracking(&self) -> bool {
        self.inner().screen().terminal.mouse_tracking()
    }

    pub fn title(&self) -> String {
        self.inner().screen().terminal.title()
    }

    pub fn working_directory(&self) -> String {
        self.inner().screen().terminal.working_directory()
    }

    // Where a new shell opened from this one may start: see `cwd::local_directory`. The folder is checked outside the
    // terminal lock. A shell on another machine names none here, not even when that machine shares this one's name.
    pub fn local_working_directory(&self) -> Option<PathBuf> {
        self.handle.program.as_ref()?;
        let uri = self.working_directory();
        crate::cwd::local_directory(&uri)
    }

    pub fn has_prompt_marks(&self) -> bool {
        self.inner().screen().terminal.has_prompt_marks()
    }

    pub fn select_last_output(&self) -> Result<bool, SessionError> {
        Ok(self
            .inner()
            .locked(true, |screen| screen.terminal.select_last_output())?)
    }

    pub fn select(&self, start: CellPoint, end: CellPoint, rectangle: bool) -> Result<(), SessionError> {
        Ok(self
            .inner()
            .locked(true, |screen| screen.terminal.select(start, end, rectangle))?)
    }

    // A drag's first cell, kept on its content while the viewport scrolls and output arrives.
    pub fn begin_selection(&self, at: CellPoint) -> Result<(), SessionError> {
        Ok(self
            .inner()
            .locked(true, |screen| screen.terminal.begin_selection(at))?)
    }

    // False with no drag under way; a first cell that left the scrollback or the screen ends the drag.
    pub fn extend_selection(&self, to: CellPoint, rectangle: bool) -> Result<bool, SessionError> {
        Ok(self
            .inner()
            .locked(true, |screen| screen.terminal.extend_selection(to, rectangle))?)
    }

    // False when the drag's first cell had gone, which clears the selection.
    pub fn end_selection(&self) -> bool {
        self.inner().locked(true, |screen| screen.terminal.end_selection())
    }

    pub fn select_word(&self, at: CellPoint) -> Result<bool, SessionError> {
        Ok(self.inner().locked(true, |screen| screen.terminal.select_word(at))?)
    }

    pub fn select_line(&self, at: CellPoint) -> Result<bool, SessionError> {
        Ok(self.inner().locked(true, |screen| screen.terminal.select_line(at))?)
    }

    pub fn select_all(&self) -> Result<bool, SessionError> {
        Ok(self.inner().locked(true, |screen| screen.terminal.select_all())?)
    }

    pub fn clear_selection(&self) {
        self.inner().locked(true, |screen| screen.terminal.clear_selection());
    }

    pub fn has_selection(&self) -> bool {
        self.inner().screen().terminal.has_selection()
    }

    // The text a copy puts on the clipboard.
    pub fn selection_text(&self) -> Option<String> {
        self.inner().screen().terminal.selection_text()
    }

    // Runs to the end under the terminal lock, so output waits for it; a long scrollback makes it slow.
    pub fn search(&self, needle: &str) -> Result<SearchState, SessionError> {
        Ok(self.inner().locked(true, |screen| screen.terminal.search(needle))?)
    }

    pub fn search_state(&self) -> SearchState {
        self.inner().screen().terminal.search_state()
    }

    // The state as of the last feed, which each frame fetch makes, and whether the scrollback still has unread parts the
    // count could grow from, under one lock and with no feed of its own.
    pub fn search_progress(&self) -> (SearchState, bool) {
        let screen = self.inner().screen();
        (screen.terminal.search_snapshot(), screen.terminal.search_pending())
    }

    pub fn search_step(&self, direction: SearchDirection) -> Result<Option<SearchMatch>, SessionError> {
        Ok(self
            .inner()
            .locked(true, |screen| screen.terminal.search_step(direction))?)
    }

    pub fn clear_search(&self) {
        self.inner().locked(true, |screen| screen.terminal.clear_search());
    }

    // Formatted under the terminal lock; the whole scrollback takes as long as it is.
    pub fn text(&self, range: TextRange) -> String {
        self.inner().screen().terminal.text(range)
    }

    // Leaves the alternate screen to its program, and waits for a sequence the output stopped inside to end. Nothing
    // once Exited is queued, since no Redraw may follow it; finish queues Exited under the terminal lock too, so a
    // clear and its Redraw come wholly before it. A clear that moved the rows reaches a host that keeps its own screen.
    pub fn clear(&self) {
        let inner = self.inner();
        let (queued, done) = inner.locked(false, |screen| {
            if inner.events.is_finished() {
                return (false, false);
            }
            let done = screen.clear() == Clear::Done;
            (inner.events.enqueue([SessionEvent::Redraw]), done)
        });
        if done {
            inner.clear_host();
        }
        if queued {
            inner.events.wake();
        }
    }
}
