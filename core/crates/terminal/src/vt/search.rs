use std::ptr::{null, null_mut};

use ghostty_vt_sys::{
    GHOSTTY_NO_VALUE, GHOSTTY_OUT_OF_SPACE, GHOSTTY_POINT_TAG_VIEWPORT, GHOSTTY_SEARCH_DATA_SELECTED_INDEX,
    GHOSTTY_SEARCH_DATA_SELECTED_MATCH, GHOSTTY_SEARCH_DATA_STATUS, GHOSTTY_SEARCH_DATA_TOTAL_MATCHES,
    GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES, GHOSTTY_SEARCH_OPT_NEEDLE, GHOSTTY_SEARCH_STATUS_COMPLETE,
    GHOSTTY_SEARCH_STATUS_RUNNING, GHOSTTY_SUCCESS, GhosttyGridRef, GhosttyPointCoordinate, GhosttySearchData,
    GhosttySearchStatus, GhosttySelection, GhosttySelectionBuffer, GhosttyString, ghostty_search_feed,
    ghostty_search_get, ghostty_search_new, ghostty_search_run, ghostty_search_select_next, ghostty_search_select_prev,
    ghostty_search_set, ghostty_search_tick, ghostty_terminal_point_from_grid_ref,
};

use super::error::{check, check_create};
use super::selection::{CellPoint, EMPTY_SELECTION};
use super::{Terminal, VtError};

// Each feed reads a bounded slice of scrollback, so a render keeps the terminal lock short.
const TICKS_PER_FEED: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchState {
    pub total: usize,
    // 0 is the newest match, the one nearest the bottom.
    pub selected: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchDirection {
    // Up into history, the direction a search from the prompt starts in.
    Older,
    Newer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    pub index: usize,
    pub total: usize,
    // None when that end lies outside the viewport.
    pub start: Option<CellPoint>,
    pub end: Option<CellPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SearchSpan {
    pub(super) y: u32,
    pub(super) start: u16,
    // Inclusive, as the library reports a match's last cell.
    pub(super) end: u16,
    pub(super) current: bool,
}

impl Terminal {
    // ASCII letters always match either case: the library has no case-sensitive mode.
    pub fn search(&mut self, needle: &str) -> Result<SearchState, VtError> {
        if needle.is_empty() {
            self.clear_search();
            return Ok(SearchState::default());
        }
        if self.search.is_null() {
            // SAFETY: the terminal is live and the out pointer is a field of self, freed in Drop.
            check_create("search", unsafe {
                ghostty_search_new(null(), &mut self.search, self.raw)
            })?;
        }
        let value = GhosttyString {
            ptr: needle.as_ptr(),
            len: needle.len(),
        };
        // SAFETY: the search is live and copies the needle's bytes.
        check("ghostty_search_set", unsafe {
            ghostty_search_set(self.search, GHOSTTY_SEARCH_OPT_NEEDLE, (&raw const value).cast())
        })?;
        // SAFETY: the search and its terminal are live; &mut self serialises this with every other terminal call.
        check("ghostty_search_run", unsafe { ghostty_search_run(self.search) })?;
        Ok(self.search_counts())
    }

    pub fn search_state(&mut self) -> SearchState {
        self.feed_search();
        self.search_counts()
    }

    // The counts as of the last feed, a frame fetch's included, with no feed of its own.
    pub fn search_snapshot(&self) -> SearchState {
        self.search_counts()
    }

    // True while the last feed left part of the scrollback unread, as after a resize, which restarts the search: the
    // count can still grow with no new output, so the caller feeds again.
    pub fn search_pending(&self) -> bool {
        // SAFETY: STATUS writes a GhosttySearchStatus.
        let status = unsafe { self.search_value(GHOSTTY_SEARCH_DATA_STATUS, GHOSTTY_SEARCH_STATUS_COMPLETE) };
        status.is_some_and(|status| status != GHOSTTY_SEARCH_STATUS_COMPLETE)
    }

    pub fn search_step(&mut self, direction: SearchDirection) -> Result<Option<SearchMatch>, VtError> {
        if self.search.is_null() {
            return Ok(None);
        }
        // SAFETY: the search and its terminal are live; the viewport scrolls to the match if it has to.
        let result = unsafe {
            match direction {
                SearchDirection::Older => ghostty_search_select_next(self.search),
                SearchDirection::Newer => ghostty_search_select_prev(self.search),
            }
        };
        if result == GHOSTTY_NO_VALUE {
            return Ok(None);
        }
        check("ghostty_search_select", result)?;
        let counts = self.search_counts();
        // SAFETY: SELECTED_MATCH writes a GhosttySelection snapshot, read before any mutating call.
        let selected = unsafe { self.search_value(GHOSTTY_SEARCH_DATA_SELECTED_MATCH, EMPTY_SELECTION) };
        let (start, end) = match selected {
            Some(selection) => (
                self.viewport_point(&selection.start),
                self.viewport_point(&selection.end),
            ),
            None => (None, None),
        };
        Ok(Some(SearchMatch {
            index: counts.selected.unwrap_or(0),
            total: counts.total,
            start,
            end,
        }))
    }

    pub fn clear_search(&mut self) {
        if self.search.is_null() {
            return;
        }
        // SAFETY: a null needle returns the search to idle and releases what it tracks in the terminal.
        unsafe { ghostty_search_set(self.search, GHOSTTY_SEARCH_OPT_NEEDLE, null()) };
    }

    fn search_counts(&self) -> SearchState {
        // SAFETY: TOTAL_MATCHES and SELECTED_INDEX write a size_t.
        unsafe {
            SearchState {
                total: self
                    .search_value(GHOSTTY_SEARCH_DATA_TOTAL_MATCHES, 0usize)
                    .unwrap_or(0),
                selected: self.search_value(GHOSTTY_SEARCH_DATA_SELECTED_INDEX, 0usize),
            }
        }
    }

    unsafe fn search_value<T: Copy>(&self, data: GhosttySearchData, initial: T) -> Option<T> {
        if self.search.is_null() {
            return None;
        }
        let mut value = initial;
        // SAFETY: the caller pairs the key with the output type the header documents for it.
        let result = unsafe { ghostty_search_get(self.search, data, (&raw mut value).cast()) };
        (result == GHOSTTY_SUCCESS).then_some(value)
    }

    fn feed_search(&mut self) {
        if self.search.is_null() {
            return;
        }
        let mut status: GhosttySearchStatus = GHOSTTY_SEARCH_STATUS_RUNNING;
        // SAFETY: the search and its terminal are live; &mut self serialises the feed with terminal writes.
        unsafe {
            ghostty_search_feed(self.search);
            for _ in 0..TICKS_PER_FEED {
                if ghostty_search_tick(self.search, &mut status) != GHOSTTY_SUCCESS
                    || status != GHOSTTY_SEARCH_STATUS_RUNNING
                {
                    break;
                }
            }
        }
    }

    fn viewport_point(&self, grid_ref: &GhosttyGridRef) -> Option<CellPoint> {
        let mut point = GhosttyPointCoordinate { x: 0, y: 0 };
        // SAFETY: the ref is a snapshot taken since the last mutating call, and the out pointer is valid.
        let result =
            unsafe { ghostty_terminal_point_from_grid_ref(self.raw, grid_ref, GHOSTTY_POINT_TAG_VIEWPORT, &mut point) };
        (result == GHOSTTY_SUCCESS).then_some(CellPoint { x: point.x, y: point.y })
    }

    // Runs under the same lock as the render state's update, so the refs it reads are fresh.
    pub(super) fn search_spans(&mut self, out: &mut Vec<SearchSpan>, scratch: &mut Vec<GhosttySelection>) {
        out.clear();
        if self.search.is_null() {
            return;
        }
        self.feed_search();
        let mut buffer = GhosttySelectionBuffer {
            ptr: null_mut(),
            cap: 0,
            len: 0,
        };
        let mut result = GHOSTTY_OUT_OF_SPACE;
        for _ in 0..2 {
            scratch.resize(scratch.capacity().max(buffer.len), EMPTY_SELECTION);
            buffer = GhosttySelectionBuffer {
                ptr: scratch.as_mut_ptr(),
                cap: scratch.len(),
                len: 0,
            };
            // SAFETY: the buffer points at scratch.len() initialised selections.
            result = unsafe {
                ghostty_search_get(
                    self.search,
                    GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES,
                    (&raw mut buffer).cast(),
                )
            };
            if result != GHOSTTY_OUT_OF_SPACE {
                break;
            }
        }
        if result != GHOSTTY_SUCCESS {
            return;
        }
        let (cols, rows) = self.size();
        // SAFETY: as in search_step.
        let current = unsafe { self.search_value(GHOSTTY_SEARCH_DATA_SELECTED_MATCH, EMPTY_SELECTION) };
        let current = current.and_then(|selection| self.ends(&selection));
        for selection in scratch.iter().take(buffer.len) {
            let Some((start, end)) = self.ends(selection) else {
                continue;
            };
            let is_current = current == Some((start, end));
            push_spans(out, start, end, cols, rows, is_current);
        }
    }

    // A viewport match crosses the viewport, so an end that has no viewport point lies above it or below it: a wrapped
    // match keeps the part still on screen.
    fn ends(&self, selection: &GhosttySelection) -> Option<(CellPoint, CellPoint)> {
        let (cols, rows) = self.size();
        let first = CellPoint { x: 0, y: 0 };
        let last = CellPoint {
            x: cols.saturating_sub(1),
            y: u32::from(rows.saturating_sub(1)),
        };
        match (
            self.viewport_point(&selection.start),
            self.viewport_point(&selection.end),
        ) {
            (Some(a), Some(b)) => Some(if (a.y, a.x) <= (b.y, b.x) { (a, b) } else { (b, a) }),
            (None, Some(b)) => Some((first, b)),
            (Some(a), None) => Some((a, last)),
            (None, None) => Some((first, last)),
        }
    }
}

fn push_spans(out: &mut Vec<SearchSpan>, start: CellPoint, end: CellPoint, cols: u16, rows: u16, current: bool) {
    let last_col = cols.saturating_sub(1);
    for y in start.y..=end.y.min(u32::from(rows).saturating_sub(1)) {
        let from = if y == start.y { start.x } else { 0 };
        let to = if y == end.y { end.x } else { last_col };
        out.push(SearchSpan {
            y,
            start: from,
            end: to.min(last_col),
            current,
        });
    }
}
