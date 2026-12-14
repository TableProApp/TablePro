// Offsets in Unicode scalars for AT-SPI and in UTF-16 units for AppKit and UI Automation.

#[cfg(test)]
mod tests;

use crate::vt::{CellPoint, Frame, FrameCell, FrameRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextUnit {
    Scalar,
    Utf16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TextOffset {
    pub scalars: usize,
    pub utf16: usize,
}

impl TextOffset {
    pub const fn get(self, unit: TextUnit) -> usize {
        match unit {
            TextUnit::Scalar => self.scalars,
            TextUnit::Utf16 => self.utf16,
        }
    }

    fn after(self, character: char) -> Self {
        Self {
            scalars: self.scalars + 1,
            utf16: self.utf16 + character.len_utf16(),
        }
    }

    fn of(text: &str) -> Self {
        text.chars().fold(Self::default(), Self::after)
    }
}

// A remove of `removed` at `start`, then an insert of `inserted` there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextEdit {
    pub start: TextOffset,
    pub removed: TextOffset,
    pub inserted: TextOffset,
}

// In cells: column x, viewport row y.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellRect {
    pub x: u16,
    pub y: u32,
    pub width: u16,
    pub height: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Line {
    start: TextOffset,
    // Before the line's `\n`.
    end: TextOffset,
    bytes: (usize, usize),
    clusters: (usize, usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cluster {
    x: u16,
    width: u16,
    start: TextOffset,
}

impl Cluster {
    const fn end_x(&self) -> u16 {
        self.x.saturating_add(self.width)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextModel {
    text: String,
    lines: Vec<Line>,
    clusters: Vec<Cluster>,
    // 0 for a model of plain text, which has no cells.
    cols: u16,
    rows: u16,
    caret: Option<TextOffset>,
    selection: Option<(TextOffset, TextOffset)>,
}

// One empty line, as `from_text("")` gives, so line 0 and offset 0 exist.
impl Default for TextModel {
    fn default() -> Self {
        Self::from_text("")
    }
}

impl TextModel {
    const fn empty() -> Self {
        Self {
            text: String::new(),
            lines: Vec::new(),
            clusters: Vec::new(),
            cols: 0,
            rows: 0,
            caret: None,
            selection: None,
        }
    }

    // Trailing blanks go, except before the caret, so a key typed after a prompt's space is one insert.
    pub fn from_frame(frame: &Frame) -> Self {
        let mut model = Self {
            cols: frame.cols,
            rows: frame.rows,
            ..Self::empty()
        };
        let cursor = frame.cursor.in_viewport.then_some(frame.cursor);
        // With a wrap pending the cursor sits on the cell the program filled, and the caret is past that cell. A row that
        // soft-wraps into the next keeps its trailing blanks, which the program wrote.
        let ends: Vec<u16> = (0..frame.rows)
            .map(|y| {
                if frame.row_data().get(usize::from(y)).is_some_and(FrameRow::wrapped) {
                    return frame.cols;
                }
                let caret = cursor
                    .filter(|cursor| cursor.y == y)
                    .map_or(0, |cursor| cursor.x.saturating_add(u16::from(cursor.pending_wrap)));
                text_end(frame, y).max(caret)
            })
            .collect();
        let kept = ends
            .iter()
            .rposition(|end| *end > 0)
            .max(cursor.map(|cursor| usize::from(cursor.y)))
            .map_or(1, |last| last + 1)
            .min(ends.len().max(1));
        let mut offset = TextOffset::default();
        for y in 0..kept {
            if y > 0 {
                model.text.push('\n');
                offset = offset.after('\n');
            }
            let row = u16::try_from(y).unwrap_or(u16::MAX);
            offset = model.push_row(frame, row, ends.get(y).copied().unwrap_or(0), offset);
        }
        model.caret = cursor.and_then(|cursor| match cursor.pending_wrap {
            true => Some(model.offset_after_cell((cursor.x, u32::from(cursor.y)))),
            false => model.cell_offset(CellPoint {
                x: cursor.x,
                y: u32::from(cursor.y),
            }),
        });
        model.selection = model.frame_selection(frame);
        model
    }

    pub fn from_text(text: &str) -> Self {
        let mut model = Self {
            text: text.to_owned(),
            ..Self::empty()
        };
        let mut offset = TextOffset::default();
        let mut byte = 0;
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                offset = offset.after('\n');
                byte += 1;
            }
            let start = offset;
            offset = TextOffset {
                scalars: offset.scalars + line.chars().count(),
                utf16: offset.utf16 + line.encode_utf16().count(),
            };
            model.lines.push(Line {
                start,
                end: offset,
                bytes: (byte, byte + line.len()),
                clusters: (0, 0),
            });
            byte += line.len();
        }
        model
    }

    fn push_row(&mut self, frame: &Frame, y: u16, end: u16, mut offset: TextOffset) -> TextOffset {
        let line_start = offset;
        let byte_start = self.text.len();
        let first = self.clusters.len();
        let base = usize::from(y) * usize::from(frame.cols);
        for (x, cell) in (0..end).zip(frame.row_cells(y)) {
            if cell.width == 0 {
                continue;
            }
            self.clusters.push(Cluster {
                x,
                width: u16::from(cell.width),
                start: offset,
            });
            let text = match frame.cell_text(base + usize::from(x)) {
                _ if concealed(cell) => " ",
                "" => " ",
                text => text,
            };
            self.text.push_str(text);
            offset = text.chars().fold(offset, TextOffset::after);
        }
        self.lines.push(Line {
            start: line_start,
            end: offset,
            bytes: (byte_start, self.text.len()),
            clusters: (first, self.clusters.len()),
        });
        offset
    }

    // From the first selected cell to past the last selected character, so a rectangle reads as the span it covers
    // and a wide character with only its first cell selected is in it, as in the terminal's own selection.
    fn frame_selection(&self, frame: &Frame) -> Option<(TextOffset, TextOffset)> {
        let mut spans = (0..frame.rows)
            .zip(frame.row_data())
            .filter_map(|(y, row)| row.selection().map(|span| (y, span)));
        let (first_y, (first_x, first_end)) = spans.next()?;
        let (last_y, last_end) = spans.next_back().map_or((first_y, first_end), |(y, (_, end))| (y, end));
        let point = |x: u32, y: u16| (u16::try_from(x).unwrap_or(u16::MAX), u32::from(y));
        Some((
            self.offset_of_cell(point(first_x, first_y)),
            self.offset_after_cell(point(last_end.saturating_sub(1), last_y)),
        ))
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> TextOffset {
        self.lines.last().map_or_else(TextOffset::default, |line| line.end)
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn line_count(&self) -> usize {
        self.lines.len().max(1)
    }

    pub fn line_start(&self, line: usize) -> Option<TextOffset> {
        self.lines.get(line).map(|line| line.start)
    }

    // Before the line's `\n`.
    pub fn line_end(&self, line: usize) -> Option<TextOffset> {
        self.lines.get(line).map(|line| line.end)
    }

    // A line's `\n` is in that line, and the end of the text in the last one.
    pub fn line_at(&self, offset: usize, unit: TextUnit) -> Option<usize> {
        if offset > self.len().get(unit) {
            return None;
        }
        let index = self.lines.partition_point(|line| line.end.get(unit) < offset);
        Some(index.min(self.lines.len().saturating_sub(1)))
    }

    // An offset inside a character, such as between a surrogate pair's halves, moves back to its start.
    pub fn offset(&self, offset: usize, unit: TextUnit) -> Option<TextOffset> {
        self.locate(offset, unit).map(|(found, _)| found)
    }

    pub fn slice(&self, start: usize, end: usize, unit: TextUnit) -> Option<&str> {
        if start > end {
            return None;
        }
        let (_, from) = self.locate(start, unit)?;
        let (_, to) = self.locate(end, unit)?;
        self.text.get(from..to)
    }

    pub fn caret(&self) -> Option<TextOffset> {
        self.caret
    }

    pub fn selection(&self) -> Option<(TextOffset, TextOffset)> {
        self.selection
    }

    // Both halves of a wide cell give its start, and a cell past a row's text gives the row's end.
    pub fn cell_offset(&self, at: CellPoint) -> Option<TextOffset> {
        if self.cols == 0 || at.x >= self.cols || at.y >= u32::from(self.rows) {
            return None;
        }
        Some(self.offset_of_cell((at.x, at.y)))
    }

    fn offset_of_cell(&self, (x, y): (u16, u32)) -> TextOffset {
        let Some(line) = usize::try_from(y).ok().and_then(|y| self.lines.get(y)) else {
            return self.len();
        };
        let clusters = self.clusters.get(line.clusters.0..line.clusters.1).unwrap_or_default();
        let index = clusters.partition_point(|cluster| cluster.end_x() <= x);
        match clusters.get(index) {
            Some(cluster) if cluster.x <= x => cluster.start,
            _ => line.end,
        }
    }

    // The offset past the character on the cell, or the row's end for a cell past its text.
    fn offset_after_cell(&self, (x, y): (u16, u32)) -> TextOffset {
        let Some(line) = usize::try_from(y).ok().and_then(|y| self.lines.get(y)) else {
            return self.len();
        };
        let clusters = self.clusters.get(line.clusters.0..line.clusters.1).unwrap_or_default();
        let index = clusters.partition_point(|cluster| cluster.end_x() <= x);
        match clusters.get(index) {
            Some(cluster) if cluster.x <= x => clusters.get(index + 1).map_or(line.end, |next| next.start),
            _ => line.end,
        }
    }

    // A line's end, where the caret sits after its text, is the cell after it.
    pub fn cell_at(&self, offset: usize, unit: TextUnit) -> Option<CellRect> {
        if self.cols == 0 {
            return None;
        }
        let index = self.line_at(offset, unit)?;
        let line = self.lines.get(index)?;
        let clusters = self.clusters.get(line.clusters.0..line.clusters.1).unwrap_or_default();
        let y = u32::try_from(index).unwrap_or(u32::MAX);
        if offset < line.end.get(unit) {
            let found = clusters
                .partition_point(|cluster| cluster.start.get(unit) <= offset)
                .checked_sub(1)
                .and_then(|found| clusters.get(found))?;
            return Some(CellRect {
                x: found.x,
                y,
                width: found.width,
                height: 1,
            });
        }
        let x = clusters
            .last()
            .map_or(0, Cluster::end_x)
            .min(self.cols.saturating_sub(1));
        Some(CellRect {
            x,
            y,
            width: 1,
            height: 1,
        })
    }

    // An empty range is the caret's cell, and a range holding only a `\n` is the cell after its line's text. Both ends
    // move back to their character's start, as slice moves them, so the rects cover the text slice gives.
    pub fn rects(&self, start: usize, end: usize, unit: TextUnit) -> Vec<CellRect> {
        if start > end {
            return Vec::new();
        }
        let (Some(start), Some(end)) = (self.offset(start, unit), self.offset(end, unit)) else {
            return Vec::new();
        };
        let (start, end) = (start.get(unit), end.get(unit));
        if start == end {
            return self.cell_at(start, unit).into_iter().collect();
        }
        let (Some(first), Some(last)) = (self.line_at(start, unit), self.line_at(end - 1, unit)) else {
            return Vec::new();
        };
        let mut rects = Vec::new();
        for line in self.lines.get(first..=last).unwrap_or_default() {
            let from = start.max(line.start.get(unit));
            let to = end.min(line.end.get(unit));
            let rect = match from < to {
                true => self
                    .cell_at(from, unit)
                    .zip(self.cell_at(to - 1, unit))
                    .map(|(head, tail)| CellRect {
                        width: tail.x.saturating_add(tail.width).saturating_sub(head.x),
                        ..head
                    }),
                false => self.cell_at(from, unit),
            };
            rects.extend(rect);
        }
        rects
    }

    // Common start and common end, compared by scalar, so no edit splits a UTF-16 surrogate pair.
    pub fn diff(old: &Self, new: &Self) -> Option<TextEdit> {
        if old.text == new.text {
            return None;
        }
        let mut start = TextOffset::default();
        let mut prefix = 0;
        for (before, after) in old.text.chars().zip(new.text.chars()) {
            if before != after {
                break;
            }
            start = start.after(before);
            prefix += before.len_utf8();
        }
        let (old_rest, new_rest) = (old.text.get(prefix..)?, new.text.get(prefix..)?);
        let suffix: usize = old_rest
            .chars()
            .rev()
            .zip(new_rest.chars().rev())
            .take_while(|(before, after)| before == after)
            .map(|(before, _)| before.len_utf8())
            .sum();
        Some(TextEdit {
            start,
            removed: TextOffset::of(old_rest.get(..old_rest.len() - suffix)?),
            inserted: TextOffset::of(new_rest.get(..new_rest.len() - suffix)?),
        })
    }

    fn locate(&self, offset: usize, unit: TextUnit) -> Option<(TextOffset, usize)> {
        let line = self.lines.get(self.line_at(offset, unit)?)?;
        let mut found = line.start;
        let mut byte = line.bytes.0;
        for character in self.text.get(line.bytes.0..line.bytes.1)?.chars() {
            let next = found.after(character);
            if next.get(unit) > offset {
                break;
            }
            found = next;
            byte += character.len_utf8();
        }
        Some((found, byte))
    }
}

fn text_end(frame: &Frame, y: u16) -> u16 {
    let base = usize::from(y) * usize::from(frame.cols);
    let mut end = 0;
    for (x, cell) in (0..frame.cols).zip(frame.row_cells(y)) {
        if cell.width == 0 {
            continue;
        }
        let text = frame.cell_text(base + usize::from(x));
        if !concealed(cell) && !text.chars().all(char::is_whitespace) {
            end = x.saturating_add(u16::from(cell.width));
        }
    }
    end.min(frame.cols)
}

// SGR 8 hides a cell's text on screen, and the packer keeps it, so a screen reader would speak what the user cannot see.
fn concealed(cell: &FrameCell) -> bool {
    cell.flags & FrameCell::INVISIBLE != 0
}
