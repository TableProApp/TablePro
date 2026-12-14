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
    // A stroke reaches half its width past its path, so it is clipped to its cell, which the next cell's text owns.
    cell: graphene::Rect,
}

impl Pen<'_> {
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
        self.snapshot.push_clip(&self.cell);
        self.snapshot
            .append_stroke(&path.to_path(), &gsk::Stroke::new(width as f32), &self.color);
        self.snapshot.pop();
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
        cell: graphene::Rect::new(cell.left as f32, 0.0, cell.width as f32, cell.height as f32),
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
    // Where a light or heavy stroke lies across an axis `length` pixels long, as [from, to).
    let bar = |weight: u8, length: f64| {
        let thick = if weight == 2 { light * 2.0 } else { light };
        let start = ((length - thick) / 2.0).floor().max(0.0);
        (start, start + thick)
    };
    // The middle of a light stroke, for the strokes drawn as paths.
    let (center_x, center_y) = (
        (x0 + bar(1, width).0 + light / 2.0) / pen.scale,
        (bar(1, height).0 + light / 2.0) / pen.scale,
    );
    match glyph {
        BoxGlyph::Lines { up, right, down, left } => {
            draw_lines(pen, Arms { up, right, down, left }, (x0, width, height), light)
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
                    let (left, right) = bar(weight, width);
                    pen.fill_px(x0 + left, from, x0 + right, to);
                } else {
                    let (top, bottom) = bar(weight, height);
                    pen.fill_px(x0 + from, top, x0 + to, bottom);
                }
            }
        }
        BoxGlyph::Arc(corner) => {
            let right_edge = cell.left + cell.width;
            // The stroke's middle sits on a pixel, a little off the cell's, and the curve keeps inside the cell.
            let radius = (center_x - cell.left)
                .min(right_edge - center_x)
                .min(center_y)
                .min(cell.height - center_y);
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

#[derive(Debug, Clone, Copy)]
struct Arms {
    up: u8,
    right: u8,
    down: u8,
    left: u8,
}

const NONE: u8 = 0;
const HEAVY: u8 = 2;
const DOUBLE: u8 = 3;

// How far each arm reaches into the middle, after libghostty-vt's box.zig, so a double corner leaves the gap between
// its two strokes and a heavy crossing covers a light one. `cell` is its left, width and height in device pixels.
fn draw_lines(pen: &Pen<'_>, arms: Arms, cell: (f64, f64, f64), light: f64) {
    let Arms { up, right, down, left } = arms;
    let (x0, width, height) = cell;
    let heavy = light * 2.0;
    let h_light_top = ((height - light) / 2.0).floor().max(0.0);
    let h_light_bottom = h_light_top + light;
    let h_heavy_top = ((height - heavy) / 2.0).floor().max(0.0);
    let h_heavy_bottom = h_heavy_top + heavy;
    let h_double_top = (h_light_top - light).max(0.0);
    let h_double_bottom = h_light_bottom + light;
    let v_light_left = ((width - light) / 2.0).floor().max(0.0);
    let v_light_right = v_light_left + light;
    let v_heavy_left = ((width - heavy) / 2.0).floor().max(0.0);
    let v_heavy_right = v_heavy_left + heavy;
    let v_double_left = (v_light_left - light).max(0.0);
    let v_double_right = v_light_right + light;
    let pick = |heavy_side: bool, unequal: bool, double: bool, none: bool| -> u8 {
        match (heavy_side, unequal, double, none) {
            (true, _, _, _) => 0,
            (false, true, true, _) => 1,
            (false, true, false, _) => 2,
            (false, false, _, true) => 2,
            (false, false, _, false) => 3,
        }
    };
    let across = |first: u8, second: u8, along: (u8, u8)| {
        pick(
            first == HEAVY || second == HEAVY,
            first != second || along.0 == along.1,
            first == DOUBLE || second == DOUBLE,
            first == NONE && second == NONE,
        )
    };
    let up_bottom =
        [h_heavy_bottom, h_double_bottom, h_light_bottom, h_light_top][usize::from(across(left, right, (down, up)))];
    let down_top =
        [h_heavy_top, h_double_top, h_light_top, h_light_bottom][usize::from(across(left, right, (up, down)))];
    let left_right =
        [v_heavy_right, v_double_right, v_light_right, v_light_left][usize::from(across(up, down, (left, right)))];
    let right_left =
        [v_heavy_left, v_double_left, v_light_left, v_light_right][usize::from(across(up, down, (right, left)))];
    let fill = |left_edge: f64, top: f64, right_edge: f64, bottom: f64| {
        pen.fill_px(x0 + left_edge, top, x0 + right_edge, bottom);
    };
    match up {
        NONE => {}
        HEAVY => fill(v_heavy_left, 0.0, v_heavy_right, up_bottom),
        DOUBLE => {
            let left_bottom = if left == DOUBLE { h_light_top } else { up_bottom };
            let right_bottom = if right == DOUBLE { h_light_top } else { up_bottom };
            fill(v_double_left, 0.0, v_light_left, left_bottom);
            fill(v_light_right, 0.0, v_double_right, right_bottom);
        }
        _ => fill(v_light_left, 0.0, v_light_right, up_bottom),
    }
    match right {
        NONE => {}
        HEAVY => fill(right_left, h_heavy_top, width, h_heavy_bottom),
        DOUBLE => {
            let top_left = if up == DOUBLE { v_light_right } else { right_left };
            let bottom_left = if down == DOUBLE { v_light_right } else { right_left };
            fill(top_left, h_double_top, width, h_light_top);
            fill(bottom_left, h_light_bottom, width, h_double_bottom);
        }
        _ => fill(right_left, h_light_top, width, h_light_bottom),
    }
    match down {
        NONE => {}
        HEAVY => fill(v_heavy_left, down_top, v_heavy_right, height),
        DOUBLE => {
            let left_top = if left == DOUBLE { h_light_bottom } else { down_top };
            let right_top = if right == DOUBLE { h_light_bottom } else { down_top };
            fill(v_double_left, left_top, v_light_left, height);
            fill(v_light_right, right_top, v_double_right, height);
        }
        _ => fill(v_light_left, down_top, v_light_right, height),
    }
    match left {
        NONE => {}
        HEAVY => fill(0.0, h_heavy_top, left_right, h_heavy_bottom),
        DOUBLE => {
            let top_right = if up == DOUBLE { v_light_left } else { left_right };
            let bottom_right = if down == DOUBLE { v_light_left } else { left_right };
            fill(0.0, h_double_top, top_right, h_light_top);
            fill(0.0, h_light_bottom, bottom_right, h_double_bottom);
        }
        _ => fill(0.0, h_light_top, left_right, h_light_bottom),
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
    let px = |logical: f64| (logical * pen.scale).round();
    let (x0, cell_width, cell_height) = (px(left), px(width), px(height));
    // Fractions of the cell, left to right and top to bottom, in device pixels. A block too thin for one keeps a pixel
    // on the side of the cell it belongs to, so it never draws nothing.
    let fill = |from_x: f64, from_y: f64, to_x: f64, to_y: f64| {
        let keep = |from: f64, to: f64, length: f64| {
            let (start, end) = ((from * length).round(), (to * length).round());
            match (end > start, to >= 1.0) {
                (true, _) => (start, end),
                (false, true) => (end - 1.0, end),
                (false, false) => (start, start + 1.0),
            }
        };
        let (x_start, x_end) = keep(from_x, to_x, cell_width);
        let (y_start, y_end) = keep(from_y, to_y, cell_height);
        pen.fill_px(x0 + x_start, y_start, x0 + x_end, y_end);
    };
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
                cell: pen.cell,
            };
            shaded.fill_px(x0, 0.0, x0 + cell_width, cell_height);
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
                pen.stroke(&path, px(metrics.line).max(1.0) / pen.scale);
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

    fn rects(scalar: u32, cell: Cell) -> Vec<graphene::Rect> {
        let snapshot = gtk::Snapshot::new();
        draw(
            &snapshot,
            scalar,
            cell,
            gdk::RGBA::BLACK,
            CellMetrics::snapped(8.0, 16.0, 12.0, 1.0),
        );
        let node = snapshot.to_node().expect("a drawn glyph");
        match node.downcast_ref::<gsk::ContainerNode>() {
            Some(container) => (0..container.n_children())
                .map(|at| container.child(at).bounds())
                .collect(),
            None => vec![node.bounds()],
        }
    }

    #[gtk4::test]
    fn a_double_corner_keeps_the_gap_between_its_strokes() {
        let cell = Cell {
            left: 0.0,
            width: 8.0,
            height: 16.0,
        };
        let corner = rects(0x2554, cell);
        let inside = graphene::Point::new(3.5, 7.5);

        assert_eq!(corner.len(), 4, "╔ is two nested corners: {corner:?}");
        assert!(
            corner.iter().all(|rect| !rect.contains_point(&inside)),
            "the gap between ╔'s strokes is filled: {corner:?}"
        );
        let cross = rects(0x253C, cell);
        assert!(
            cross
                .iter()
                .any(|rect| rect.contains_point(&graphene::Point::new(3.5, 7.5))),
            "┼ meets in the middle"
        );
    }

    #[gtk4::test]
    fn an_eighth_block_keeps_a_pixel_in_a_narrow_cell() {
        let narrow = Cell {
            left: 4.0,
            width: 4.0,
            height: 8.0,
        };

        let right = bounds(0x2595, narrow, 1.0);
        assert_eq!((right.x(), right.width()), (7.0, 1.0), "▕ keeps the right edge");
        let lower = bounds(0x2581, narrow, 1.0);
        assert_eq!((lower.y(), lower.height()), (7.0, 1.0), "▁ keeps the bottom edge");
        let left = bounds(0x258F, narrow, 1.0);
        assert_eq!((left.x(), left.width()), (4.0, 1.0), "▏ keeps the left edge");
    }

    #[gtk4::test]
    fn a_rounded_corner_stays_inside_its_cell() {
        let cell = Cell {
            left: 8.0,
            width: 8.0,
            height: 16.0,
        };
        for scalar in 0x256D..=0x2570 {
            let snapshot = gtk::Snapshot::new();
            draw(
                &snapshot,
                scalar,
                cell,
                gdk::RGBA::BLACK,
                CellMetrics::snapped(8.0, 16.0, 12.0, 1.0),
            );
            let node = snapshot.to_node().expect("a corner");
            let clipped = node.bounds();
            assert!(
                clipped.x() >= 8.0 && clipped.x() + clipped.width() <= 16.0,
                "U+{scalar:04X} paints past its cell: {clipped:?}"
            );
            let path = node
                .downcast_ref::<gsk::ClipNode>()
                .expect("a stroke clipped to its cell")
                .child()
                .downcast_ref::<gsk::StrokeNode>()
                .expect("a stroke")
                .path()
                .bounds()
                .expect("a curve");

            assert!(
                path.x() >= 8.0 && path.x() + path.width() <= 16.0,
                "U+{scalar:04X}: {path:?}"
            );
            assert!(
                path.y() >= 0.0 && path.y() + path.height() <= 16.0,
                "U+{scalar:04X}: {path:?}"
            );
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
