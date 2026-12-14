use std::collections::HashMap;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, graphene, gsk, pango};
use tablepro_terminal::{CursorStyle, Frame, FrameCell, Underline};

use super::bidi::{self, VisualOrder};
use super::builtin;

// Shaped runs a grid reuses; a scrollback of new text would grow it without end.
const GLYPH_CACHE_LIMIT: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CellMetrics {
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) ascent: f64,
    pub(crate) underline_offset: f64,
    pub(crate) line: f64,
    pub(crate) strike_offset: f64,
    // Device pixels per logical one, which the drawn glyphs snap to.
    pub(crate) scale: f64,
}

impl Default for CellMetrics {
    fn default() -> Self {
        Self::snapped(8.0, 16.0, 13.0, 1.0)
    }
}

impl CellMetrics {
    pub(crate) fn measure(context: &pango::Context, font: &pango::FontDescription, scale: f64) -> Self {
        let metrics = context.metrics(Some(font), None);
        let units = f64::from(pango::SCALE);
        let width = f64::from(metrics.approximate_digit_width()) / units;
        let ascent = f64::from(metrics.ascent()) / units;
        let descent = f64::from(metrics.descent()) / units;
        let mut cell = Self::snapped(width, ascent + descent, ascent, scale);
        let pixel = 1.0 / scale.max(1.0);
        cell.line = (f64::from(metrics.underline_thickness()) / units).max(pixel);
        cell.underline_offset =
            (cell.ascent - f64::from(metrics.underline_position()) / units).min(cell.height - cell.line);
        cell.strike_offset = cell.ascent - f64::from(metrics.strikethrough_position()) / units;
        cell
    }

    // Whole device pixels, so every column and row starts on a pixel at any scale.
    pub(crate) fn snapped(width: f64, height: f64, ascent: f64, scale: f64) -> Self {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let snap = |logical: f64| (logical * scale).ceil().max(1.0) / scale;
        let height = snap(height);
        let ascent = ((ascent * scale).round() / scale).min(height);
        Self {
            width: snap(width),
            height,
            ascent,
            underline_offset: (ascent + 1.0 / scale).min(height - 1.0 / scale),
            line: 1.0 / scale,
            strike_offset: ascent * 0.65,
            scale,
        }
    }

    pub(crate) fn x(&self, column: u16) -> f64 {
        f64::from(column) * self.width
    }

    pub(crate) fn y(&self, row: u32) -> f64 {
        f64::from(row) * self.height
    }

    pub(crate) fn device_px(&self, scale: f64) -> (u32, u32) {
        let px = |logical: f64| (logical * scale).round().clamp(1.0, f64::from(u32::MAX)) as u32;
        (px(self.width), px(self.height))
    }
}

pub(crate) fn rgba(color: u32) -> gdk::RGBA {
    let [r, g, b, a] = color.to_be_bytes();
    gdk::RGBA::new(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        f32::from(a) / 255.0,
    )
}

fn opaque(color: u32) -> gdk::RGBA {
    let mut rgba = rgba(color);
    rgba.set_alpha(1.0);
    rgba
}

#[derive(Clone)]
struct Glyph {
    font: pango::Font,
    glyph: u32,
    x: i32,
    y_offset: i32,
    width: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
struct Style {
    bold: bool,
    italic: bool,
    // In a right-to-left run, so the shaper mirrors a bracket.
    rtl: bool,
}

impl Style {
    fn of(cell: &FrameCell, rtl: bool) -> Self {
        Self {
            bold: cell.flags & FrameCell::BOLD != 0,
            italic: cell.flags & FrameCell::ITALIC != 0,
            rtl,
        }
    }
}

#[derive(Default)]
pub(crate) struct GlyphCache {
    shaped: HashMap<(String, Style), Rc<[Glyph]>>,
}

impl GlyphCache {
    pub(crate) fn clear(&mut self) {
        self.shaped.clear();
    }

    fn shape(
        &mut self,
        context: &pango::Context,
        font: &pango::FontDescription,
        text: &str,
        style: Style,
    ) -> Rc<[Glyph]> {
        let key = (text.to_owned(), style);
        if let Some(glyphs) = self.shaped.get(&key) {
            return Rc::clone(glyphs);
        }
        if self.shaped.len() >= GLYPH_CACHE_LIMIT {
            self.shaped.clear();
        }
        let mut description = font.clone();
        if style.bold {
            description.set_weight(pango::Weight::Bold);
        }
        if style.italic {
            description.set_style(pango::Style::Italic);
        }
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrFontDesc::new(&description));
        let mut glyphs = Vec::new();
        let mut x = 0;
        let length = i32::try_from(text.len()).unwrap_or(i32::MAX);
        // An explicit base, whatever the desktop's: a lone bracket on a right-to-left desktop would mirror otherwise.
        let base = match style.rtl {
            true => pango::Direction::Rtl,
            false => pango::Direction::Ltr,
        };
        for item in pango::itemize_with_base_dir(context, base, text, 0, length, &attributes, None) {
            let start = usize::try_from(item.offset()).unwrap_or_default();
            let end = start + usize::try_from(item.length()).unwrap_or_default();
            let Some(piece) = text.get(start..end) else {
                continue;
            };
            let mut shaped = pango::GlyphString::new();
            pango::shape(piece, item.analysis(), &mut shaped);
            let font = item.analysis().font();
            for info in shaped.glyph_info() {
                let geometry = info.geometry();
                glyphs.push(Glyph {
                    font: font.clone(),
                    glyph: info.glyph(),
                    x: x + geometry.x_offset(),
                    y_offset: geometry.y_offset(),
                    width: geometry.width(),
                });
                x += geometry.width();
            }
        }
        let glyphs: Rc<[Glyph]> = glyphs.into();
        self.shaped.insert(key, Rc::clone(&glyphs));
        glyphs
    }
}

pub(crate) struct Painter<'a> {
    pub(crate) context: &'a pango::Context,
    pub(crate) font: &'a pango::FontDescription,
    pub(crate) metrics: CellMetrics,
    pub(crate) glyphs: &'a mut GlyphCache,
}

struct Run {
    font: pango::Font,
    color: u32,
    glyphs: Vec<(u32, i32, i32, i32)>,
}

impl Painter<'_> {
    // One row at the origin, each cell at its column in `order`: backgrounds that differ from the frame's, glyphs
    // grouped by font and color, the drawn box and block characters, decorations.
    pub(crate) fn row(&mut self, frame: &Frame, y: u16, order: Option<&VisualOrder>) -> Option<gsk::RenderNode> {
        let snapshot = gtk4::Snapshot::new();
        let cells = frame.row_cells(y);
        let start = usize::from(y) * usize::from(frame.cols);
        let metrics = self.metrics;
        for (from, to, color) in backgrounds(frame, y, order) {
            snapshot.append_color(
                &opaque(color),
                &rect(metrics.x(from), 0.0, metrics.x(to - from), metrics.height),
            );
        }
        let mut runs: Vec<Run> = Vec::new();
        let mut drawn: Vec<(u32, u16, u8, u32)> = Vec::new();
        for (offset, cell) in cells.iter().enumerate() {
            let text = frame.cell_text(start + offset);
            if cell.width == 0 || text.is_empty() || text == " " || cell.flags & FrameCell::INVISIBLE != 0 {
                continue;
            }
            let x = u16::try_from(offset).unwrap_or(u16::MAX);
            let at = bidi::visual(order, x);
            if let Some(scalar) = builtin::builtin(text) {
                drawn.push((scalar, at, cell.width, cell.fg));
                continue;
            }
            let rtl = order.is_some_and(|order| order.is_rtl(x));
            self.push_glyphs(&mut runs, text, Style::of(cell, rtl), cell.fg, at, cell.width);
        }
        for run in &runs {
            if let Some(node) = text_node(run, metrics) {
                snapshot.append_node(&node);
            }
        }
        for (scalar, at, width, color) in drawn {
            builtin::draw(&snapshot, scalar, self.cell_box(at, width), opaque(color), metrics);
        }
        for (offset, cell) in cells.iter().enumerate() {
            let x = u16::try_from(offset).unwrap_or(u16::MAX);
            decorate(&snapshot, cell, metrics, bidi::visual(order, x));
        }
        snapshot.to_node()
    }

    fn cell_box(&self, column: u16, cells: u8) -> builtin::Cell {
        builtin::Cell {
            left: self.metrics.x(column),
            width: self.metrics.width * f64::from(cells.max(1)),
            height: self.metrics.height,
        }
    }

    // A glyph narrower than its cells, as a fallback font's wide character often is, sits in their middle.
    fn push_glyphs(&mut self, runs: &mut Vec<Run>, text: &str, style: Style, color: u32, column: u16, cells: u8) {
        let shaped = self.glyphs.shape(self.context, self.font, text, style);
        let advance: i32 = shaped.iter().map(|glyph| glyph.width).sum();
        let room = (self.metrics.width * f64::from(cells.max(1)) * f64::from(pango::SCALE)) as i32;
        let origin = (self.metrics.x(column) * f64::from(pango::SCALE)) as i32 + ((room - advance) / 2).max(0);
        for glyph in shaped.iter() {
            let entry = (glyph.glyph, origin + glyph.x, glyph.y_offset, glyph.width);
            match runs
                .iter_mut()
                .find(|run| run.color == color && run.font.as_ptr() == glyph.font.as_ptr())
            {
                Some(run) => run.glyphs.push(entry),
                None => runs.push(Run {
                    font: glyph.font.clone(),
                    color,
                    glyphs: vec![entry],
                }),
            }
        }
    }

    // The cell under a block cursor at logical column x, drawn again at its column in `order` in the color the
    // cursor leaves readable.
    pub(crate) fn cell(
        &mut self,
        frame: &Frame,
        x: u16,
        y: u16,
        color: u32,
        order: Option<&VisualOrder>,
    ) -> Option<gsk::RenderNode> {
        let index = usize::from(y) * usize::from(frame.cols) + usize::from(x);
        let cell = frame.cells().get(index)?;
        let text = frame.cell_text(index);
        // SGR 8 keeps the text but hides it, and a cursor must not show what the row does not.
        if text.is_empty() || text == " " || cell.flags & FrameCell::INVISIBLE != 0 {
            return None;
        }
        let at = bidi::visual(order, x);
        if let Some(scalar) = builtin::builtin(text) {
            let snapshot = gtk4::Snapshot::new();
            builtin::draw(
                &snapshot,
                scalar,
                self.cell_box(at, cell.width),
                opaque(color),
                self.metrics,
            );
            return snapshot.to_node();
        }
        let rtl = order.is_some_and(|order| order.is_rtl(x));
        self.styled(text, Style::of(cell, rtl), at, color, cell.width)
    }

    // Text placed at a column of a row at the origin, as the preedit is drawn.
    pub(crate) fn text(&mut self, text: &str, column: u16, cells: u16, color: u32) -> Option<gsk::RenderNode> {
        self.styled(text, Style::default(), column, color, u8::try_from(cells).unwrap_or(2))
    }

    fn styled(&mut self, text: &str, style: Style, column: u16, color: u32, cells: u8) -> Option<gsk::RenderNode> {
        let mut runs = Vec::new();
        self.push_glyphs(&mut runs, text, style, color, column, cells);
        let snapshot = gtk4::Snapshot::new();
        for run in &runs {
            if let Some(node) = text_node(run, self.metrics) {
                snapshot.append_node(&node);
            }
        }
        snapshot.to_node()
    }
}

// The [from, to) column runs of a row, as drawn, whose background differs from the frame's, with that color. The
// second half of a wide character takes its first half's color; a zero-width cell after a narrow one is where a wide
// character wrapped from, and keeps its own.
fn backgrounds(frame: &Frame, y: u16, order: Option<&VisualOrder>) -> Vec<(u16, u16, u32)> {
    let cells = frame.row_cells(y);
    let mut runs: Vec<(u16, u16, u32)> = Vec::new();
    for column in 0..frame.cols {
        let logical = usize::from(bidi::logical(order, column));
        let lead = match cells.get(logical) {
            Some(cell) if cell.width == 0 && logical > 0 => {
                cells.get(logical - 1).filter(|before| before.width == 2).or(Some(cell))
            }
            found => found,
        };
        let Some(cell) = lead else {
            continue;
        };
        if cell.bg == frame.background || cell.bg & 0xff == 0 {
            continue;
        }
        match runs.last_mut() {
            Some((_, to, color)) if *to == column && *color == cell.bg => *to = column + 1,
            _ => runs.push((column, column + 1, cell.bg)),
        }
    }
    runs
}

// x is absolute in the first glyph and relative to the running advance after it, as GSK lays a glyph string out.
fn text_node(run: &Run, metrics: CellMetrics) -> Option<gsk::RenderNode> {
    let first = run.glyphs.first()?;
    let mut glyphs = pango::GlyphString::new();
    glyphs.set_size(i32::try_from(run.glyphs.len()).ok()?);
    let origin = first.1;
    let mut advance = origin;
    for (index, (info, (glyph, x, y_offset, width))) in glyphs.glyph_info_mut().iter_mut().zip(&run.glyphs).enumerate()
    {
        info.set_glyph(*glyph);
        let geometry = info.geometry_mut();
        geometry.set_width(*width);
        geometry.set_y_offset(*y_offset);
        if index == 0 {
            geometry.set_x_offset(0);
        } else {
            geometry.set_x_offset(*x - advance);
        }
        advance += *width;
    }
    let offset = graphene::Point::new(
        (f64::from(origin) / f64::from(pango::SCALE)) as f32,
        metrics.ascent as f32,
    );
    gsk::TextNode::new(&run.font, &glyphs, &opaque(run.color), &offset).map(|node| node.upcast())
}

fn decorate(snapshot: &gtk4::Snapshot, cell: &FrameCell, metrics: CellMetrics, x: u16) {
    if cell.width == 0 || cell.flags & FrameCell::INVISIBLE != 0 {
        return;
    }
    let left = metrics.x(x);
    let width = metrics.width * f64::from(cell.width);
    let line_color = if cell.underline_color & 0xff == 0 {
        cell.fg
    } else {
        cell.underline_color
    };
    let line = |top: f64, color: u32| snapshot.append_color(&opaque(color), &rect(left, top, width, metrics.line));
    match cell.underline() {
        Underline::None => {}
        Underline::Double => {
            line(metrics.underline_offset, line_color);
            line((metrics.underline_offset - 2.0 * metrics.line).max(0.0), line_color);
        }
        Underline::Single | Underline::Curly | Underline::Dotted | Underline::Dashed => {
            line(metrics.underline_offset, line_color);
        }
    }
    if cell.flags & FrameCell::STRIKETHROUGH != 0 {
        line(metrics.strike_offset, cell.fg);
    }
    if cell.flags & FrameCell::OVERLINE != 0 {
        line(0.0, cell.fg);
    }
}

pub(crate) fn rect(x: f64, y: f64, width: f64, height: f64) -> graphene::Rect {
    graphene::Rect::new(x as f32, y as f32, width as f32, height as f32)
}

// The cursor's shape in its cell, or None when it draws nothing.
pub(crate) fn cursor_rects(
    style: CursorStyle,
    focused: bool,
    metrics: CellMetrics,
    x: u16,
    y: u32,
    cells: u16,
) -> Vec<graphene::Rect> {
    let left = metrics.x(x);
    let top = metrics.y(y);
    let width = metrics.width * f64::from(cells.max(1));
    let thick = (metrics.line * 2.0).max(1.0);
    let hollow = || {
        vec![
            rect(left, top, width, metrics.line),
            rect(left, top + metrics.height - metrics.line, width, metrics.line),
            rect(left, top, metrics.line, metrics.height),
            rect(left + width - metrics.line, top, metrics.line, metrics.height),
        ]
    };
    match style {
        CursorStyle::Block if focused => vec![rect(left, top, width, metrics.height)],
        CursorStyle::Block | CursorStyle::BlockHollow => hollow(),
        CursorStyle::Bar => vec![rect(left, top, thick, metrics.height)],
        CursorStyle::Underline => vec![rect(left, top + metrics.height - thick, width, thick)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_whole_device_pixels_at_scale_two() {
        let metrics = CellMetrics::snapped(7.23, 15.6, 12.2, 2.0);

        assert_eq!(metrics.width * 2.0, (metrics.width * 2.0).round());
        assert_eq!(metrics.height * 2.0, (metrics.height * 2.0).round());
        assert_eq!(metrics.width, 7.5);
        assert_eq!(metrics.height, 16.0);
        assert!(metrics.width >= 7.23 && metrics.height >= 15.6);
    }

    #[test]
    fn a_column_starts_at_its_index_times_the_cell_width() {
        let metrics = CellMetrics::snapped(7.23, 15.6, 12.2, 2.0);

        for column in [0u16, 1, 10, 79, 200] {
            assert_eq!(metrics.x(column), f64::from(column) * metrics.width);
            assert_eq!((metrics.x(column) * 2.0).fract(), 0.0);
        }
        assert_eq!(metrics.y(3), 3.0 * metrics.height);
    }

    #[test]
    fn device_pixels_follow_the_scale() {
        let metrics = CellMetrics::snapped(7.23, 15.6, 12.2, 2.0);

        assert_eq!(metrics.device_px(2.0), (15, 32));
    }

    #[test]
    fn colors_unpack_from_rgba() {
        let color = rgba(0x3366_99ff);

        assert!((color.red() - 0.2).abs() < 0.01);
        assert!((color.green() - 0.4).abs() < 0.01);
        assert!((color.blue() - 0.6).abs() < 0.01);
        assert!((color.alpha() - 1.0).abs() < f32::EPSILON);
    }

    fn row_backgrounds(bytes: &[u8]) -> Vec<(u16, u16)> {
        let mut terminal = tablepro_terminal::Terminal::new(4, 3, 0).expect("a terminal");
        terminal.write(bytes);
        let mut view = tablepro_terminal::RenderView::new(&terminal).expect("a render view");
        let frame = view.fetch(&mut terminal).expect("a frame");
        backgrounds(frame, 0, None)
            .into_iter()
            .map(|(from, to, _)| (from, to))
            .collect()
    }

    #[test]
    fn a_wide_character_colors_both_halves_and_a_wrap_point_keeps_its_own() {
        assert_eq!(row_backgrounds("\x1b[41m\u{65e5}\x1b[0m".as_bytes()), [(0, 2)]);
        // The wide character does not fit after three cells, so the fourth is where it wrapped from.
        assert_eq!(row_backgrounds("\x1b[41mabc\x1b[0m\u{65e5}".as_bytes()), [(0, 3)]);
    }

    #[test]
    fn an_unfocused_block_cursor_is_hollow() {
        let metrics = CellMetrics::snapped(8.0, 16.0, 12.0, 1.0);

        assert_eq!(cursor_rects(CursorStyle::Block, true, metrics, 2, 1, 1).len(), 1);
        assert_eq!(cursor_rects(CursorStyle::Block, false, metrics, 2, 1, 1).len(), 4);
        let bar = cursor_rects(CursorStyle::Bar, true, metrics, 2, 1, 1);
        assert_eq!(bar[0].x(), 16.0);
        assert_eq!(bar[0].y(), 16.0);
    }
}
