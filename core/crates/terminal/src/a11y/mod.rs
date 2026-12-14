// What a screen reader reads from a terminal: the visible text, and the lines that are new since the last
// announcement. Rows are matched by their (screen, id), so output that scrolls up is never read twice. The cursor's
// row is read once the cursor leaves it, unless the user typed there: a prompt and its answer are theirs.

#[cfg(test)]
mod tests;
mod text;

use std::collections::{HashMap, VecDeque};

pub use text::{CellRect, TextEdit, TextModel, TextOffset, TextUnit};

use crate::vt::Frame;

// Rows remembered after they leave the screen, so a full-screen program's exit does not read the old screen again.
const SEEN_LIMIT: usize = 4096;
// What waits for an owner that never asks; the oldest lines go first.
const PENDING_LIMIT: usize = 1000;

type RowKey = (u32, [u64; 2]);

#[derive(Debug, Default)]
pub struct Announcer {
    seen: HashMap<RowKey, Seen>,
    pending: VecDeque<String>,
    generation: Option<u64>,
    size: Option<(u16, u16)>,
    cursor: Option<RowKey>,
    tick: u64,
}

#[derive(Debug, Default)]
struct Seen {
    // What the listener already has for this row: the text read out, or the user's own typing let pass.
    said: String,
    typed: bool,
    tick: u64,
}

impl Announcer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn announce(&mut self, frame: &Frame) -> Option<String> {
        self.observe(frame);
        self.take()
    }

    // Collects without speaking: feed it every frame and take() when the screen reader can talk, so no line that came
    // and went between two announcements is lost.
    pub fn observe(&mut self, frame: &Frame) {
        if self.generation == Some(frame.generation) {
            return;
        }
        self.generation = Some(frame.generation);
        // History the user scrolled back to is being read, not arriving.
        let scrollbar = frame.scrollbar;
        if scrollbar.offset.saturating_add(scrollbar.len) < scrollbar.total {
            return;
        }
        self.tick += 1;
        // A reflow gives every row a new id; the rows are the same text, so they are remembered without being read.
        let resized = self.size.is_some_and(|size| size != (frame.cols, frame.rows));
        self.size = Some((frame.cols, frame.rows));
        // The cursor's row may still be growing: a line of output waiting for its end, a prompt or the user's typing.
        let cursor_row = frame.cursor.in_viewport.then_some(frame.cursor.y);
        self.cursor = None;
        for (y, row) in (0..frame.rows).zip(frame.row_data()) {
            let mut text = frame.row_string(y);
            text.truncate(text.trim_end().len());
            let id = if row.id == [0; 2] {
                [u64::MAX, u64::from(y)]
            } else {
                row.id
            };
            let key = (frame.screen, id);
            let seen = self.seen.entry(key).or_default();
            seen.tick = self.tick;
            if cursor_row == Some(y) {
                self.cursor = Some(key);
                if resized {
                    seen.said = text;
                }
                continue;
            }
            if std::mem::take(&mut seen.typed) || resized {
                seen.said = text;
            } else if seen.said != text {
                if !text.is_empty() {
                    self.pending.push_back(text.clone());
                }
                seen.said = text;
            }
        }
        while self.pending.len() > PENDING_LIMIT {
            self.pending.pop_front();
        }
        self.forget_oldest();
    }

    // The user sent input while the last frame observed was on screen, so its cursor row holds their prompt and
    // answer, not output to read.
    pub fn note_input(&mut self) {
        if let Some(seen) = self.cursor.and_then(|key| self.seen.get_mut(&key)) {
            seen.typed = true;
        }
    }

    pub fn take(&mut self) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let lines: Vec<String> = self.pending.drain(..).collect();
        Some(lines.join("\n"))
    }

    fn forget_oldest(&mut self) {
        if self.seen.len() <= SEEN_LIMIT {
            return;
        }
        let mut ticks: Vec<u64> = self.seen.values().map(|seen| seen.tick).collect();
        let keep = SEEN_LIMIT / 2;
        let cut = ticks.len() - keep;
        let (_, oldest_kept, _) = ticks.select_nth_unstable(cut);
        let oldest_kept = *oldest_kept;
        self.seen.retain(|_, seen| seen.tick >= oldest_kept);
    }
}

// One line per row, trailing blanks and trailing empty rows left out.
pub fn visible_text(frame: &Frame) -> String {
    let mut text = String::new();
    for y in 0..frame.rows {
        let line = frame.row_string(y);
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text.truncate(text.trim_end().len());
    text
}
