use std::collections::HashMap;

use super::layout::{self, COLUMN_GAP, Point, ROW_GAP, Size};
use super::model::SchemaDiagram;
use super::scene::{self, Card, CardShape, EdgePath, Rect};

const NOTHING: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 1.0,
    height: 1.0,
};

// The diagram with each table placed: its cards, one line per relation in the diagram's order, the order cards are
// drawn in (a card raised last on top), and the area a view scrolls over. That area keeps the room a moved card left,
// so a move or a refresh never shifts what is on screen; `bounds` is what the cards and lines cover now.
#[derive(Debug, Clone)]
pub struct ArrangedDiagram {
    diagram: SchemaDiagram,
    cards: Vec<Card>,
    edges: Vec<EdgePath>,
    order: Vec<usize>,
    extent: Rect,
    moved: bool,
}

impl ArrangedDiagram {
    // `shapes` holds one per table. Each table `kept` names goes back where it was and a table new since then goes in a
    // column right of them; without `kept`, or when it names none of the tables, the automatic layout places them all.
    pub fn new(diagram: SchemaDiagram, shapes: &[CardShape], kept: Option<&HashMap<String, Point>>) -> Self {
        let count = diagram.tables.len();
        let cards = (0..count)
            .map(|at| Card {
                at: Point { x: 0.0, y: 0.0 },
                shape: shapes.get(at).copied().unwrap_or_default(),
            })
            .collect();
        let mut arranged = Self {
            diagram,
            cards,
            edges: Vec::new(),
            order: (0..count).collect(),
            extent: NOTHING,
            moved: false,
        };
        let placed = kept.is_some_and(|kept| arranged.place_kept(kept));
        if !placed {
            arranged.lay_out();
        }
        arranged.route_all();
        arranged.extent = arranged.bounds();
        arranged
    }

    pub fn diagram(&self) -> &SchemaDiagram {
        &self.diagram
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    pub fn card(&self, index: usize) -> Option<Card> {
        self.cards.get(index).copied()
    }

    pub fn edges(&self) -> &[EdgePath] {
        &self.edges
    }

    pub fn order(&self) -> &[usize] {
        &self.order
    }

    pub fn extent(&self) -> Rect {
        self.extent
    }

    // The user moved a card since the automatic layout placed them.
    pub fn moved(&self) -> bool {
        self.moved
    }

    // What Best Fit and an export show.
    pub fn bounds(&self) -> Rect {
        scene::extent(&self.cards, &self.edges).unwrap_or(NOTHING)
    }

    // A diagram read again keeps the area the one before it scrolled over.
    pub fn set_extent(&mut self, extent: Rect) {
        self.extent = extent;
    }

    // The scrolled area takes in what the cards and lines cover now and keeps all it held; the shift is how far its
    // corner moved, which a view adds to its scroll so nothing on screen moves.
    pub fn grow_extent(&mut self) -> (f64, f64) {
        let before = self.extent;
        self.extent = scene::union(before, self.bounds());
        (before.x - self.extent.x, before.y - self.extent.y)
    }

    // Every table back where the automatic layout places it.
    pub fn arrange(&mut self) {
        self.lay_out();
        self.route_all();
        self.extent = self.bounds();
    }

    // The scrolled area stays as it was until the view grows it, as a drag ends.
    pub fn move_card(&mut self, index: usize, at: Point) -> bool {
        let Some(card) = self.cards.get_mut(index) else {
            return false;
        };
        card.at = at;
        self.reroute(index);
        self.moved = true;
        true
    }

    pub fn raise(&mut self, index: usize) {
        if index < self.cards.len() {
            self.order.retain(|&at| at != index);
            self.order.push(index);
        }
    }

    pub fn hit(&self, point: Point) -> Option<usize> {
        scene::hit(&self.cards, &self.order, point)
    }

    // Where every table is, by name, once the user has moved one: a refresh and a restore put them back there.
    pub fn kept_places(&self) -> Option<HashMap<String, Point>> {
        self.moved.then(|| {
            self.diagram
                .tables
                .iter()
                .zip(&self.cards)
                .map(|(table, card)| (table.table.name.clone(), card.at))
                .collect()
        })
    }

    // After the font changed: false when no card's shape did. A layout the user did not move is made again.
    pub fn reshape(&mut self, shapes: &[CardShape]) -> bool {
        let same =
            shapes.len() == self.cards.len() && self.cards.iter().zip(shapes).all(|(card, shape)| card.shape == *shape);
        if same {
            return false;
        }
        for (card, shape) in self.cards.iter_mut().zip(shapes) {
            card.shape = *shape;
        }
        if !self.moved {
            self.lay_out();
        }
        self.route_all();
        self.extent = self.bounds();
        true
    }

    fn lay_out(&mut self) {
        let sizes: Vec<Size> = self.cards.iter().map(|card| card.shape.size()).collect();
        let pairs: Vec<(usize, usize)> = self
            .diagram
            .relations
            .iter()
            .map(|relation| (relation.from, relation.to))
            .collect();
        for (card, at) in self.cards.iter_mut().zip(layout::arrange(&sizes, &pairs)) {
            card.at = at;
        }
        self.moved = false;
    }

    fn route_all(&mut self) {
        let cards = &self.cards;
        self.edges = self
            .diagram
            .relations
            .iter()
            .map(|relation| match (cards.get(relation.from), cards.get(relation.to)) {
                (Some(from), Some(to)) => scene::route(from, &relation.from_columns, to, &relation.to_columns),
                _ => scene::route(&Card::default(), &[], &Card::default(), &[]),
            })
            .collect();
    }

    fn reroute(&mut self, table: usize) {
        for (at, relation) in self.diagram.relations.iter().enumerate() {
            if relation.from != table && relation.to != table {
                continue;
            }
            let (Some(from), Some(to)) = (self.cards.get(relation.from), self.cards.get(relation.to)) else {
                continue;
            };
            if let Some(edge) = self.edges.get_mut(at) {
                *edge = scene::route(from, &relation.from_columns, to, &relation.to_columns);
            }
        }
    }

    fn place_kept(&mut self, kept: &HashMap<String, Point>) -> bool {
        let mut right = f64::NEG_INFINITY;
        let mut top = f64::INFINITY;
        let mut placed = vec![false; self.cards.len()];
        for (at, table) in self.diagram.tables.iter().enumerate() {
            if let (Some(point), Some(card)) = (kept.get(&table.table.name), self.cards.get_mut(at)) {
                card.at = *point;
                placed[at] = true;
                right = right.max(point.x + card.shape.width);
                top = top.min(point.y);
            }
        }
        if !placed.contains(&true) {
            return false;
        }
        let mut y = top;
        for (at, card) in self.cards.iter_mut().enumerate() {
            if placed[at] {
                continue;
            }
            card.at = Point {
                x: right + COLUMN_GAP,
                y,
            };
            y += card.shape.size().height + ROW_GAP;
        }
        self.moved = true;
        true
    }
}

#[cfg(test)]
#[path = "arranged_tests.rs"]
mod tests;
