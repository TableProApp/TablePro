use super::layout::{Point, Size};

// The straight part of a line at each card, where its markers go.
pub const STUB: f64 = 18.0;
const BEND: f64 = 48.0;
// Round the diagram, on screen and in an export.
pub const MARGIN: f64 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x && point.x < self.right() && point.y >= self.y && point.y < self.bottom()
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }

    fn around(points: &[Point]) -> Rect {
        let (mut left, mut top) = (f64::INFINITY, f64::INFINITY);
        let (mut right, mut bottom) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for point in points {
            left = left.min(point.x);
            top = top.min(point.y);
            right = right.max(point.x);
            bottom = bottom.max(point.y);
        }
        Rect {
            x: left,
            y: top,
            width: (right - left).max(0.0),
            height: (bottom - top).max(0.0),
        }
    }
}

// `footer` sits below the last row, so it does not touch the card's edge.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CardShape {
    pub width: f64,
    pub header_height: f64,
    pub row_height: f64,
    pub rows: usize,
    pub footer: f64,
}

impl CardShape {
    pub fn size(&self) -> Size {
        Size {
            width: self.width,
            height: self.header_height + self.row_height * self.rows as f64 + self.footer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Card {
    pub at: Point,
    pub shape: CardShape,
}

impl Card {
    pub fn rect(&self) -> Rect {
        let size = self.shape.size();
        Rect {
            x: self.at.x,
            y: self.at.y,
            width: size.width,
            height: size.height,
        }
    }

    pub fn row_rect(&self, row: usize) -> Rect {
        Rect {
            x: self.at.x,
            y: self.at.y + self.shape.header_height + self.shape.row_height * row as f64,
            width: self.shape.width,
            height: self.shape.row_height,
        }
    }

    // The middle of the first of `rows`, or of the header when the key names no column the card shows.
    fn anchor_y(&self, rows: &[usize]) -> f64 {
        match rows.first() {
            Some(&row) if row < self.shape.rows => {
                let rect = self.row_rect(row);
                rect.y + rect.height / 2.0
            }
            _ => self.at.y + self.shape.header_height / 2.0,
        }
    }
}

// Straight out of each card for its markers, and a curve between. `start` is at the card that holds the key; a dir is
// +1 when the line leaves its card to the right, -1 to the left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePath {
    pub start: Point,
    pub start_stub: Point,
    pub control_start: Point,
    pub control_end: Point,
    pub end_stub: Point,
    pub end: Point,
    pub start_dir: f64,
    pub end_dir: f64,
}

impl EdgePath {
    pub fn bounds(&self) -> Rect {
        Rect::around(&[
            self.start,
            self.start_stub,
            self.control_start,
            self.control_end,
            self.end_stub,
            self.end,
        ])
    }
}

// Cards side by side join their facing edges; cards above one another, and a card that points at itself, join on the
// right.
pub fn route(from: &Card, from_rows: &[usize], to: &Card, to_rows: &[usize]) -> EdgePath {
    let (a, b) = (from.rect(), to.rect());
    let (start_y, end_y) = (from.anchor_y(from_rows), to.anchor_y(to_rows));
    let (start_dir, end_dir) = if b.right() + 2.0 * STUB <= a.x {
        (-1.0, 1.0)
    } else if a.right() + 2.0 * STUB <= b.x {
        (1.0, -1.0)
    } else {
        (1.0, 1.0)
    };
    let start = Point {
        x: if start_dir > 0.0 { a.right() } else { a.x },
        y: start_y,
    };
    let end = Point {
        x: if end_dir > 0.0 { b.right() } else { b.x },
        y: end_y,
    };
    let start_stub = Point {
        x: start.x + start_dir * STUB,
        y: start.y,
    };
    let end_stub = Point {
        x: end.x + end_dir * STUB,
        y: end.y,
    };
    let (control_start, control_end) = if start_dir == end_dir {
        // Out past the wider of the two cards, then back.
        let outer = start_stub.x.max(end_stub.x) + BEND;
        // A key on the row it points at would close on itself.
        let lift = match (start.y - end.y).abs() < from.shape.row_height / 2.0 {
            true => from.shape.row_height,
            false => 0.0,
        };
        (
            Point {
                x: outer,
                y: start_stub.y - lift,
            },
            Point {
                x: outer,
                y: end_stub.y + lift,
            },
        )
    } else {
        let reach = BEND.max((end_stub.x - start_stub.x).abs() / 2.0);
        (
            Point {
                x: start_stub.x + start_dir * reach,
                y: start_stub.y,
            },
            Point {
                x: end_stub.x + end_dir * reach,
                y: end_stub.y,
            },
        )
    };
    EdgePath {
        start,
        start_stub,
        control_start,
        control_end,
        end_stub,
        end,
        start_dir,
        end_dir,
    }
}

pub fn extent(cards: &[Card], edges: &[EdgePath]) -> Option<Rect> {
    let mut corners: Vec<Point> = Vec::with_capacity((cards.len() + edges.len()) * 2);
    for rect in cards.iter().map(Card::rect).chain(edges.iter().map(EdgePath::bounds)) {
        corners.push(Point { x: rect.x, y: rect.y });
        corners.push(Point {
            x: rect.right(),
            y: rect.bottom(),
        });
    }
    if corners.is_empty() {
        return None;
    }
    let inner = Rect::around(&corners);
    Some(Rect {
        x: inner.x - MARGIN,
        y: inner.y - MARGIN,
        width: inner.width + 2.0 * MARGIN,
        height: inner.height + 2.0 * MARGIN,
    })
}

// The card drawn last wins where cards overlap; `order` is the drawing order.
pub fn hit(cards: &[Card], order: &[usize], point: Point) -> Option<usize> {
    order
        .iter()
        .rev()
        .copied()
        .find(|&at| cards.get(at).is_some_and(|card| card.rect().contains(point)))
}

pub fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        width: a.right().max(b.right()) - x,
        height: a.bottom().max(b.bottom()) - y,
    }
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
