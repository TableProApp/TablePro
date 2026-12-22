use tablepro_terminal::{CellPoint, Frame, SessionView, TextModel, TextUnit};

use crate::terminal_abi::{
    TP_TERM_CURSOR_BLINKING, TP_TERM_CURSOR_IN_VIEWPORT, TP_TERM_CURSOR_PASSWORD_INPUT, TP_TERM_CURSOR_PENDING_WRAP,
    TP_TERM_CURSOR_VISIBLE, TpTermCell, TpTermCellRect, TpTermFrame, TpTermRow,
};

pub(super) const PALETTE_LEN: usize = 16;

// The session's one view, with the frame header and the announcement the C side reads. The text model is built from
// the frame the view last fetched, once per generation, so it never holds output the view has not drawn.
pub(crate) struct TermView {
    pub(super) view: SessionView,
    pub(super) frame: Option<TpTermFrame>,
    pub(super) announcement: String,
    pub(super) model: TextModel,
    pub(super) model_generation: Option<u64>,
}

impl TermView {
    pub(crate) fn fetch(&mut self) -> Option<&TpTermFrame> {
        let frame = match self.view.fetch() {
            Ok(frame) => frame,
            Err(error) => {
                tracing::debug!(code = error.code(), "a terminal frame could not be read");
                return None;
            }
        };
        self.frame = packed(frame);
        self.frame.as_ref()
    }

    pub(crate) fn announcement(&mut self) -> Option<&[u8]> {
        self.announcement = self.view.announcement()?;
        Some(self.announcement.as_bytes())
    }

    // One empty line before the first fetch.
    fn model(&mut self) -> &TextModel {
        if let Some(frame) = self.view.last_frame()
            && self.model_generation != Some(frame.generation)
        {
            self.model = TextModel::from_frame(frame);
            self.model_generation = Some(frame.generation);
        }
        &self.model
    }

    pub(crate) fn text(&mut self) -> (&[u8], u64) {
        let model = self.model();
        (model.text().as_bytes(), utf16(model.len().utf16))
    }

    pub(crate) fn line_count(&mut self) -> u64 {
        u64::try_from(self.model().line_count()).unwrap_or(u64::MAX)
    }

    pub(crate) fn line_range(&mut self, line: u64) -> Option<(u64, u64)> {
        let line = usize::try_from(line).ok()?;
        let model = self.model();
        Some((utf16(model.line_start(line)?.utf16), utf16(model.line_end(line)?.utf16)))
    }

    pub(crate) fn line_at(&mut self, offset: u64) -> Option<u64> {
        let line = self.model().line_at(usize::try_from(offset).ok()?, TextUnit::Utf16)?;
        u64::try_from(line).ok()
    }

    pub(crate) fn slice(&mut self, start: u64, end: u64) -> Option<&[u8]> {
        let (start, end) = (usize::try_from(start).ok()?, usize::try_from(end).ok()?);
        self.model().slice(start, end, TextUnit::Utf16).map(str::as_bytes)
    }

    pub(crate) fn cell_offset(&mut self, x: u32, y: u32) -> Option<u64> {
        let at = CellPoint {
            x: u16::try_from(x).ok()?,
            y,
        };
        Some(utf16(self.model().cell_offset(at)?.utf16))
    }

    pub(crate) fn offset_cell(&mut self, offset: u64) -> Option<TpTermCellRect> {
        let rect = self.model().cell_at(usize::try_from(offset).ok()?, TextUnit::Utf16)?;
        Some(cell_rect(rect))
    }

    pub(crate) fn range_rects(&mut self, start: u64, end: u64) -> Vec<TpTermCellRect> {
        let (Ok(start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) else {
            return Vec::new();
        };
        self.model()
            .rects(start, end, TextUnit::Utf16)
            .into_iter()
            .map(cell_rect)
            .collect()
    }

    pub(crate) fn caret(&mut self) -> Option<u64> {
        self.model().caret().map(|caret| utf16(caret.utf16))
    }

    pub(crate) fn selection(&mut self) -> Option<(u64, u64)> {
        let (start, end) = self.model().selection()?;
        Some((utf16(start.utf16), utf16(end.utf16)))
    }

    pub(crate) fn link_uri(&mut self, id: u32) -> Option<&[u8]> {
        self.view.last_frame()?.link_uri(id).map(str::as_bytes)
    }
}

fn utf16(offset: usize) -> u64 {
    u64::try_from(offset).unwrap_or(u64::MAX)
}

fn cell_rect(rect: tablepro_terminal::CellRect) -> TpTermCellRect {
    TpTermCellRect {
        x: rect.x.into(),
        y: rect.y,
        width: rect.width.into(),
        height: rect.height.into(),
    }
}

// The header points into the view's own buffers, which FrameRow and FrameCell lay out as TpTermRow and TpTermCell do.
fn packed(frame: &Frame) -> Option<TpTermFrame> {
    let cursor = &frame.cursor;
    let flag = |set: bool, bit: u32| if set { bit } else { 0 };
    Some(TpTermFrame {
        generation: frame.generation,
        scrollbar_total: frame.scrollbar.total,
        scrollbar_offset: frame.scrollbar.offset,
        scrollbar_len: frame.scrollbar.len,
        foreground: frame.foreground,
        background: frame.background,
        screen: frame.screen,
        cols: u32::from(frame.cols),
        rows: u32::from(frame.rows),
        cursor_x: u32::from(cursor.x),
        cursor_y: u32::from(cursor.y),
        cursor_color: cursor.color,
        cursor_style: u32::from(cursor.style as u8),
        cursor_flags: flag(cursor.visible, TP_TERM_CURSOR_VISIBLE)
            | flag(cursor.blinking, TP_TERM_CURSOR_BLINKING)
            | flag(cursor.in_viewport, TP_TERM_CURSOR_IN_VIEWPORT)
            | flag(cursor.password_input, TP_TERM_CURSOR_PASSWORD_INPUT)
            | flag(cursor.pending_wrap, TP_TERM_CURSOR_PENDING_WRAP),
        full_redraw: u32::from(frame.full_redraw),
        row_count: u32::try_from(frame.row_data().len()).ok()?,
        cell_count: u32::try_from(frame.cells().len()).ok()?,
        text_len: u32::try_from(frame.text().len()).ok()?,
        row_data: frame.row_data().as_ptr().cast::<TpTermRow>(),
        cells: frame.cells().as_ptr().cast::<TpTermCell>(),
        text: frame.text().as_ptr(),
        links: match frame.links().is_empty() {
            true => std::ptr::null(),
            false => frame.links().as_ptr(),
        },
        link_count: u32::try_from(frame.links().len()).ok()?,
        link_id_count: u32::try_from(frame.link_count()).ok()?,
    })
}
