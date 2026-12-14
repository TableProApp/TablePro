// Box drawing, block elements and the powerline arrows, drawn as paths that fill their cells, so a line or a block
// meets the next cell's at every size, which no font does (Linux ADR 0055). The shapes follow the macOS view's.

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, graphene, gsk};

use super::box_table::box_glyph;
use super::render::CellMetrics;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Corner {
    DownRight,
    DownLeft,
    UpLeft,
    UpRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Diagonal {
    Rising,
    Falling,
    Cross,
}

// Arm weights: 0 none, 1 light, 2 heavy, 3 double.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BoxGlyph {
    Lines { up: u8, right: u8, down: u8, left: u8 },
    Dash { vertical: bool, count: u8, weight: u8 },
    Arc(Corner),
    Diagonal(Diagonal),
}

pub(super) const fn lines(up: u8, right: u8, down: u8, left: u8) -> BoxGlyph {
    BoxGlyph::Lines { up, right, down, left }
}

pub(super) const fn dash(vertical: bool, count: u8, weight: u8) -> BoxGlyph {
    BoxGlyph::Dash {
        vertical,
        count,
        weight,
    }
}

// The scalar a cell's text is, when the view draws it itself.
pub(super) fn builtin(text: &str) -> Option<u32> {
    let mut chars = text.chars();
    let scalar = u32::from(chars.next()?);
    let drawn = (0x2500..=0x259F).contains(&scalar) || (0xE0B0..=0xE0B3).contains(&scalar);
    (drawn && chars.next().is_none()).then_some(scalar)
}

// A cell's box in a row's coordinates, y down from the row's top.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cell {
    pub(super) left: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

struct Pen<'a> {
    snapshot: &'a gtk::Snapshot,
    color: gdk::RGBA,
    scale: f64,
}

impl Pen<'_> {
    // To whole device pixels, so two cells' shapes meet on the same pixel.
    fn snap(&self, value: f64) -> f64 {
        (value * self.scale).round() / self.scale
    }

    fn fill(&self, left: f64, top: f64, right: f64, bottom: f64) {
        let (left, top, right, bottom) = (self.snap(left), self.snap(top), self.snap(right), self.snap(bottom));
        if right > left && bottom > top {
            self.snapshot.append_color(
                &self.color,
                &graphene::Rect::new(left as f32, top as f32, (right - left) as f32, (bottom - top) as f32),
            );
        }
    }

    // A rectangle already in device pixels.
    fn fill_px(&self, left: f64, top: f64, right: f64, bottom: f64) {
        if right > left && bottom > top {
            let scale = self.scale;
            self.snapshot.append_color(
                &self.color,
                &graphene::Rect::new(
                    (left / scale) as f32,
                    (top / scale) as f32,
                    ((right - left) / scale) as f32,
                    ((bottom - top) / scale) as f32,
                ),
            );
        }
    }

    fn stroke(&self, path: &gsk::PathBuilder, width: f64) {
        self.snapshot
            .append_stroke(&path.to_path(), &gsk::Stroke::new(width as f32), &self.color);
    }

    fn fill_path(&self, path: &gsk::PathBuilder) {
        self.snapshot
            .append_fill(&path.to_path(), gsk::FillRule::Winding, &self.color);
    }
}

pub(super) fn draw(snapshot: &gtk::Snapshot, scalar: u32, cell: Cell, color: gdk::RGBA, metrics: CellMetrics) {
    let pen = Pen {
        snapshot,
        color,
        scale: metrics.scale,
    };
    match box_glyph(scalar) {
        Some(glyph) => draw_box(&pen, glyph, cell, metrics),
        None => draw_block(&pen, scalar, cell, metrics),
    }
}

// In whole device pixels: a stroke's far edge is its near edge plus its thickness, so no scale rounds it away, and
// each cell puts a stroke at the same offset, so it meets its neighbours'.
fn draw_box(pen: &Pen<'_>, glyph: BoxGlyph, cell: Cell, metrics: CellMetrics) {
    let px = |logical: f64| (logical * pen.scale).round();
    let (x0, width, height) = (px(cell.left), px(cell.width), px(cell.height));
    let light = px(metrics.line).max(1.0);
    let extent = |weight: u8| match weight {
        0 => 0.0,
        2 => light * 2.0,
        3 => light * 3.0,
        _ => light,
    };
    // Where a stroke of `weight` lies across an axis `length` pixels long, as [from, to) bars, two for a double.
    let bars = |weight: u8, length: f64| -> Vec<(f64, f64)> {
        let start = ((length - extent(weight)) / 2.0).floor();
        match weight {
            0 => Vec::new(),
            3 => vec![(start, start + light), (start + light * 2.0, start + light * 3.0)],
            _ => vec![(start, start + extent(weight))],
        }
    };
    // The band two crossing arms cover, which each arm reaches across, so a corner closes.
    let band = |first: u8, second: u8, length: f64| {
        let thick = extent(first).max(extent(second)).max(light);
        let start = ((length - thick) / 2.0).floor();
        (start, start + thick)
    };
    // The middle of a light stroke, for the strokes drawn as paths.
    let (center_x, center_y) = (
        (x0 + ((width - light) / 2.0).floor() + light / 2.0) / pen.scale,
        (((height - light) / 2.0).floor() + light / 2.0) / pen.scale,
    );
    match glyph {
        BoxGlyph::Lines { up, right, down, left } => {
            let (across_from, across_to) = band(left, right, height);
            let (along_from, along_to) = band(up, down, width);
            for (from, to) in bars(up, width) {
                pen.fill_px(x0 + from, 0.0, x0 + to, across_to);
            }
            for (from, to) in bars(down, width) {
                pen.fill_px(x0 + from, across_from, x0 + to, height);
            }
            for (from, to) in bars(right, height) {
                pen.fill_px(x0 + along_from, from, x0 + width, to);
            }
            for (from, to) in bars(left, height) {
                pen.fill_px(x0, from, x0 + along_to, to);
            }
        }
        BoxGlyph::Dash {
            vertical,
            count,
            weight,
        } => {
            let length = if vertical { height } else { width };
            // Each dash keeps a pixel and each gap a pixel however narrow the cell.
            let segment = length / f64::from(count.max(1));
            let gap = (segment * 0.3).round().clamp(1.0, (segment - 1.0).max(1.0));
            for index in 0..count {
                let from = (f64::from(index) * segment + gap / 2.0).floor();
                let to = (f64::from(index + 1) * segment - gap / 2.0).floor().max(from + 1.0);
                if vertical {
                    for (left, right) in bars(weight, width) {
                        pen.fill_px(x0 + left, from, x0 + right, to);
                    }
                } else {
                    for (top, bottom) in bars(weight, height) {
                        pen.fill_px(x0 + from, top, x0 + to, bottom);
                    }
                }
            }
        }
        BoxGlyph::Arc(corner) => {
            let right_edge = cell.left + cell.width;
            let radius = cell.width.min(cell.height) / 2.0;
            let (from_y, to_x) = match corner {
                Corner::DownRight => (cell.height, right_edge),
                Corner::DownLeft => (cell.height, cell.left),
                Corner::UpLeft => (0.0, cell.left),
                Corner::UpRight => (0.0, right_edge),
            };
            let toward_y = if from_y > center_y { radius } else { -radius };
            let toward_x = if to_x > center_x { radius } else { -radius };
            let path = gsk::PathBuilder::new();
            path.move_to(center_x as f32, from_y as f32);
            path.line_to(center_x as f32, (center_y + toward_y) as f32);
            path.quad_to(
                center_x as f32,
                center_y as f32,
                (center_x + toward_x) as f32,
                center_y as f32,
            );
            path.line_to(to_x as f32, center_y as f32);
            pen.stroke(&path, light / pen.scale);
        }
        BoxGlyph::Diagonal(kind) => {
            let right_edge = cell.left + cell.width;
            let path = gsk::PathBuilder::new();
            if kind != Diagonal::Falling {
                path.move_to(right_edge as f32, 0.0);
                path.line_to(cell.left as f32, cell.height as f32);
            }
            if kind != Diagonal::Rising {
                path.move_to(cell.left as f32, 0.0);
                path.line_to(right_edge as f32, cell.height as f32);
            }
            pen.stroke(&path, light / pen.scale);
        }
    }
}

// Upper left, upper right, lower left, lower right.
fn quadrants(scalar: u32) -> [bool; 4] {
    match scalar {
        0x2596 => [false, false, true, false],
        0x2597 => [false, false, false, true],
        0x2598 => [true, false, false, false],
        0x2599 => [true, false, true, true],
        0x259A => [true, false, false, true],
        0x259B => [true, true, true, false],
        0x259C => [true, true, false, true],
        0x259D => [false, true, false, false],
        0x259E => [false, true, true, false],
        0x259F => [false, true, true, true],
        _ => [false; 4],
    }
}

fn draw_block(pen: &Pen<'_>, scalar: u32, cell: Cell, metrics: CellMetrics) {
    let (left, width, height) = (cell.left, cell.width, cell.height);
    // Fractions of the cell, left to right and top to bottom.
    let fill =
        |x0: f64, y0: f64, x1: f64, y1: f64| pen.fill(left + x0 * width, y0 * height, left + x1 * width, y1 * height);
    let eighths = |count: u32| f64::from(count) / 8.0;
    match scalar {
        0x2580 => fill(0.0, 0.0, 1.0, 0.5),
        0x2581..=0x2588 => fill(0.0, 1.0 - eighths(scalar - 0x2580), 1.0, 1.0),
        0x2589..=0x258F => fill(0.0, 0.0, eighths(0x2590 - scalar), 1.0),
        0x2590 => fill(0.5, 0.0, 1.0, 1.0),
        0x2591..=0x2593 => {
            let mut shade = pen.color;
            shade.set_alpha(pen.color.alpha() * (scalar - 0x2590) as f32 * 0.25);
            let shaded = Pen {
                snapshot: pen.snapshot,
                color: shade,
                scale: pen.scale,
            };
            shaded.fill(left, 0.0, left + width, height);
        }
        0x2594 => fill(0.0, 0.0, 1.0, eighths(1)),
        0x2595 => fill(1.0 - eighths(1), 0.0, 1.0, 1.0),
        0x2596..=0x259F => {
            let [upper_left, upper_right, lower_left, lower_right] = quadrants(scalar);
            if upper_left {
                fill(0.0, 0.0, 0.5, 0.5);
            }
            if upper_right {
                fill(0.5, 0.0, 1.0, 0.5);
            }
            if lower_left {
                fill(0.0, 0.5, 0.5, 1.0);
            }
            if lower_right {
                fill(0.5, 0.5, 1.0, 1.0);
            }
        }
        0xE0B0..=0xE0B3 => {
            let points_right = matches!(scalar, 0xE0B0 | 0xE0B1);
            let (base, tip) = if points_right {
                (left, left + width)
            } else {
                (left + width, left)
            };
            let path = gsk::PathBuilder::new();
            path.move_to(base as f32, 0.0);
            path.line_to(tip as f32, (height / 2.0) as f32);
            path.line_to(base as f32, height as f32);
            if matches!(scalar, 0xE0B0 | 0xE0B2) {
                path.close();
                pen.fill_path(&path);
            } else {
                pen.stroke(&path, pen.snap(metrics.line).max(1.0 / pen.scale));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_drawn_character_is_drawn() {
        assert_eq!(builtin("─"), Some(0x2500));
        assert_eq!(builtin("█"), Some(0x2588));
        assert_eq!(builtin("\u{e0b0}"), Some(0xE0B0));
        assert_eq!(
            builtin("\u{e0b4}"),
            None,
            "a powerline shape the view leaves to the font"
        );
        assert_eq!(builtin("a"), None);
        assert_eq!(builtin("─\u{301}"), None, "a mark on the line is text");
        assert_eq!(builtin(""), None);
    }

    fn bounds(scalar: u32, cell: Cell, scale: f64) -> graphene::Rect {
        let snapshot = gtk::Snapshot::new();
        draw(
            &snapshot,
            scalar,
            cell,
            gdk::RGBA::BLACK,
            CellMetrics::snapped(8.0, 16.0, 12.0, scale),
        );
        snapshot.to_node().expect("a drawn glyph").bounds()
    }

    #[gtk4::test]
    fn lines_and_blocks_reach_the_edges_their_neighbours_meet() {
        let cell = Cell {
            left: 8.0,
            width: 8.0,
            height: 16.0,
        };

        let across = bounds(0x2500, cell, 1.0);
        assert_eq!((across.x(), across.width()), (8.0, 8.0), "─ meets the cells beside it");
        let down = bounds(0x2502, cell, 1.0);
        assert_eq!(
            (down.y(), down.height()),
            (0.0, 16.0),
            "│ meets the rows above and below"
        );
        let corner = bounds(0x250C, cell, 2.0);
        assert_eq!(corner.x() + corner.width(), 16.0, "┌ reaches right");
        assert_eq!(corner.y() + corner.height(), 16.0, "┌ reaches down");
        let full = bounds(0x2588, cell, 1.5);
        assert_eq!((full.x(), full.y(), full.width(), full.height()), (8.0, 0.0, 8.0, 16.0));
        let lower = bounds(0x2584, cell, 1.0);
        assert_eq!((lower.y(), lower.height()), (8.0, 8.0), "▄ is the lower half");
        let arrow = bounds(0xE0B0, cell, 1.0);
        assert_eq!(
            (arrow.x(), arrow.y(), arrow.width(), arrow.height()),
            (8.0, 0.0, 8.0, 16.0)
        );
    }

    #[gtk4::test]
    fn a_light_line_keeps_a_pixel_at_every_fractional_scale() {
        for scale in [1.25, 1.5, 1.75] {
            let metrics = CellMetrics::snapped(8.0, 16.0, 12.0, scale);
            for column in 0..4 {
                let cell = Cell {
                    left: metrics.x(column),
                    width: metrics.width,
                    height: metrics.height,
                };
                let down = bounds(0x2502, cell, scale);
                assert!(down.width() * scale as f32 >= 0.99, "│ at {scale} in column {column}");
                assert_eq!(down.height(), metrics.height as f32);
                let across = bounds(0x2500, cell, scale);
                assert!(
                    across.height() * scale as f32 >= 0.99,
                    "─ at {scale} in column {column}"
                );
                assert_eq!(across.width(), metrics.width as f32, "─ fills its cell at {scale}");
            }
        }
    }

    #[gtk4::test]
    fn a_dash_keeps_a_pixel_in_a_narrow_cell() {
        let snapshot = gtk::Snapshot::new();
        let narrow = Cell {
            left: 0.0,
            width: 8.0,
            height: 16.0,
        };
        draw(
            &snapshot,
            0x2508,
            narrow,
            gdk::RGBA::BLACK,
            CellMetrics::snapped(8.0, 16.0, 12.0, 1.0),
        );
        let node = snapshot.to_node().expect("four dashes");
        let dashes = node
            .downcast::<gsk::ContainerNode>()
            .expect("several rectangles")
            .n_children();

        assert_eq!(dashes, 4);
    }

    #[test]
    fn every_box_drawing_character_has_a_shape() {
        for scalar in 0x2500..0x2580 {
            assert!(box_glyph(scalar).is_some(), "U+{scalar:04X}");
        }
        assert_eq!(box_glyph(0x2580), None);
        assert_eq!(box_glyph(0x250C), Some(lines(0, 1, 1, 0)));
        assert_eq!(box_glyph(0x256D), Some(BoxGlyph::Arc(Corner::DownRight)));
        assert_eq!(box_glyph(0x2571), Some(BoxGlyph::Diagonal(Diagonal::Rising)));
    }
}
