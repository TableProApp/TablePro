use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tablepro_core::diagram::card::{self, CardLayout, RowText, TextSize};
use tablepro_core::diagram::layout::Point;
use tablepro_core::diagram::scene::{Card, CardShape, EdgePath, Rect};
use tablepro_core::diagram::{
    ArrangedDiagram, DiagramColumn, DiagramRelation, DiagramTable, SchemaDiagram, export, zoom,
};
use tablepro_core::meta::TableRef;
use tablepro_session::diagram::{ReadProgress, read_diagram};

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::CoreError;
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

// In diagram units, which are logical pixels at 100%.
#[derive(Debug, Clone, Copy, PartialEq, Default, uniffi::Record)]
pub struct DiagramPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, uniffi::Record)]
pub struct DiagramRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

// `footer` sits below the last row.
#[derive(Debug, Clone, Copy, PartialEq, Default, uniffi::Record)]
pub struct DiagramCardShape {
    pub width: f64,
    pub header_height: f64,
    pub row_height: f64,
    pub rows: u32,
    pub footer: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct DiagramCard {
    pub at: DiagramPoint,
    pub shape: DiagramCardShape,
}

// Straight out of each card for its markers, then a cubic curve from `start_stub` through the two controls to
// `end_stub`. `start` is at the card that holds the key; a dir is 1 when the line leaves its card to the right, -1 to
// the left.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct DiagramEdge {
    pub start: DiagramPoint,
    pub start_stub: DiagramPoint,
    pub control_start: DiagramPoint,
    pub control_end: DiagramPoint,
    pub end_stub: DiagramPoint,
    pub end: DiagramPoint,
    pub start_dir: f64,
    pub end_dir: f64,
}

// The line of relation `relation`, after a card it touches moved.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct DiagramRoutedEdge {
    pub relation: u32,
    pub edge: DiagramEdge,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DiagramColumnInfo {
    pub name: String,
    pub type_name: String,
    pub primary_key: bool,
    pub foreign_key: bool,
    pub nullable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DiagramTableInfo {
    pub table: TableName,
    pub columns: Vec<DiagramColumnInfo>,
}

// `from` and `to` index the tables, the columns index each table's columns. `optional`: a key column takes NULL.
// `unique`: at most one row points at each referenced row.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DiagramRelationInfo {
    pub name: String,
    pub from: u32,
    pub from_columns: Vec<u32>,
    pub to: u32,
    pub to_columns: Vec<u32>,
    pub optional: bool,
    pub unique: bool,
}

// Each table once, by name.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DiagramNeighbours {
    pub references: Vec<String>,
    pub referenced_by: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct DiagramKeyRow {
    pub table: u32,
    pub row: u32,
}

// Where the user put a table, by its name.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DiagramPlace {
    pub table: String,
    pub at: DiagramPoint,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, uniffi::Record)]
pub struct DiagramTextSize {
    pub width: f64,
    pub height: f64,
}

// `badge` is None for a column that is no key.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct DiagramRowText {
    pub badge: Option<DiagramTextSize>,
    pub name: DiagramTextSize,
    pub type_name: DiagramTextSize,
}

// `name_x` is where each row's name starts from the card's left edge.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct DiagramCardLayout {
    pub shape: DiagramCardShape,
    pub name_x: f64,
}

// The spacing a card's text is laid out with, and the widths past which a name, a type and a header are cut.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct DiagramCardMetrics {
    pub pad_x: f64,
    pub badge_gap: f64,
    pub type_gap: f64,
    pub max_header: f64,
    pub max_name: f64,
    pub max_type: f64,
    pub badge_scale: f64,
}

// `levels` are the steps Zoom In and Out take; Best Fit reaches down to `min`. A row's text is drawn from `detail` up.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DiagramZoomLevels {
    pub levels: Vec<f64>,
    pub min: f64,
    pub max: f64,
    pub detail: f64,
}

// The zoom a new diagram opens at, and whether all of it shows there, else it opens on its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct DiagramOpening {
    pub zoom: f64,
    pub whole: bool,
}

// Tables read so far, of how many, which the app reads while the read runs; the total is 0 while the list is read.
#[derive(Debug, Default, uniffi::Object)]
pub struct DiagramProgress {
    done: AtomicU64,
    total: AtomicU64,
}

#[uniffi::export]
impl DiagramProgress {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }
}

impl DiagramProgress {
    fn set(&self, progress: ReadProgress) {
        self.total.store(progress.total as u64, Ordering::Relaxed);
        self.done.store(progress.done as u64, Ordering::Relaxed);
    }
}

#[uniffi::export]
impl DatabaseSession {
    // Every table of `schema`, or of the connection's default one with None, with its columns and keys (core ADR 0130).
    pub async fn read_diagram(
        &self,
        schema: Option<String>,
        progress: Option<Arc<DiagramProgress>>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<ErDiagram>, CoreError> {
        let session = self.session().clone();
        let cancel = token(cancel);
        on_runtime(self.tasks(), async move {
            let diagram = read_diagram(session, schema, cancel, move |read| {
                if let Some(progress) = &progress {
                    progress.set(read);
                }
            })
            .await?;
            Ok(Arc::new(ErDiagram { diagram }))
        })
        .await
    }
}

// A schema's tables sorted by name and the foreign keys between them.
#[derive(Debug, uniffi::Object)]
pub struct ErDiagram {
    diagram: SchemaDiagram,
}

#[uniffi::export]
impl ErDiagram {
    pub fn tables(&self) -> Vec<DiagramTableInfo> {
        self.diagram.tables.iter().map(DiagramTableInfo::from).collect()
    }

    pub fn relations(&self) -> Vec<DiagramRelationInfo> {
        self.diagram.relations.iter().map(DiagramRelationInfo::from).collect()
    }

    pub fn neighbours(&self, table: u32) -> DiagramNeighbours {
        let (references, referenced_by) = self.diagram.neighbours(index(table));
        DiagramNeighbours {
            references: references.into_iter().map(str::to_owned).collect(),
            referenced_by: referenced_by.into_iter().map(str::to_owned).collect(),
        }
    }

    // The rows of every key `table` holds or is pointed at by, at both ends, which a selected table marks.
    pub fn key_rows(&self, table: u32) -> Vec<DiagramKeyRow> {
        self.diagram
            .key_rows_of(index(table))
            .into_iter()
            .map(|(table, row)| DiagramKeyRow {
                table: position(table),
                row: position(row),
            })
            .collect()
    }

    pub fn position_of(&self, table: TableName) -> Option<u32> {
        self.diagram.position_of(&TableRef::from(table)).map(position)
    }

    // `shapes` holds one per table. Each table `kept` names goes back where it was and the others go in a column right
    // of them; with none of them named, the automatic layout places every table.
    pub fn arrange(&self, shapes: Vec<DiagramCardShape>, kept: Vec<DiagramPlace>) -> Arc<ErDiagramLayout> {
        let shapes: Vec<CardShape> = shapes.into_iter().map(CardShape::from).collect();
        let kept: HashMap<String, Point> = kept
            .into_iter()
            .map(|place| (place.table, Point::from(place.at)))
            .collect();
        let kept = (!kept.is_empty()).then_some(&kept);
        Arc::new(ErDiagramLayout {
            arranged: Mutex::new(ArrangedDiagram::new(self.diagram.clone(), &shapes, kept)),
        })
    }
}

// Where each card and line of a diagram is, the order cards are drawn in and the area a view scrolls over.
#[derive(Debug, uniffi::Object)]
pub struct ErDiagramLayout {
    arranged: Mutex<ArrangedDiagram>,
}

#[uniffi::export]
impl ErDiagramLayout {
    pub fn cards(&self) -> Vec<DiagramCard> {
        self.lock().cards().iter().map(DiagramCard::from).collect()
    }

    // One per relation, in the diagram's order.
    pub fn edges(&self) -> Vec<DiagramEdge> {
        self.lock().edges().iter().map(DiagramEdge::from).collect()
    }

    // The last is drawn on top.
    pub fn order(&self) -> Vec<u32> {
        self.lock().order().iter().copied().map(position).collect()
    }

    // The area a view scrolls over, which keeps the room a moved card left.
    pub fn extent(&self) -> DiagramRect {
        self.lock().extent().into()
    }

    // What the cards and lines cover now, with a margin, which Best Fit and an export show.
    pub fn bounds(&self) -> DiagramRect {
        self.lock().bounds().into()
    }

    pub fn moved(&self) -> bool {
        self.lock().moved()
    }

    // A diagram read again keeps the area the one before it scrolled over.
    pub fn set_extent(&self, extent: DiagramRect) {
        self.lock().set_extent(extent.into());
    }

    // The area takes in where the cards are now; the shift is how far its corner moved.
    pub fn grow_extent(&self) -> DiagramPoint {
        let (x, y) = self.lock().grow_extent();
        DiagramPoint { x, y }
    }

    // Every table back where the automatic layout places it.
    pub fn arrange(&self) {
        self.lock().arrange();
    }

    // The lines of the relations the card is at an end of, after the move; none for a table not in the diagram.
    pub fn move_card(&self, table: u32, at: DiagramPoint) -> Vec<DiagramRoutedEdge> {
        let table = index(table);
        let mut arranged = self.lock();
        if !arranged.move_card(table, at.into()) {
            return Vec::new();
        }
        let relations = &arranged.diagram().relations;
        arranged
            .edges()
            .iter()
            .enumerate()
            .filter(|(at, _)| {
                relations
                    .get(*at)
                    .is_some_and(|relation| relation.from == table || relation.to == table)
            })
            .map(|(at, edge)| DiagramRoutedEdge {
                relation: position(at),
                edge: edge.into(),
            })
            .collect()
    }

    pub fn raise(&self, table: u32) {
        self.lock().raise(index(table));
    }

    // The card drawn last at `point` wins.
    pub fn hit(&self, point: DiagramPoint) -> Option<u32> {
        self.lock().hit(point.into()).map(position)
    }

    // Where every table is, once one was moved; empty while the automatic layout's places stand.
    pub fn kept_places(&self) -> Vec<DiagramPlace> {
        let mut places: Vec<DiagramPlace> = self
            .lock()
            .kept_places()
            .unwrap_or_default()
            .into_iter()
            .map(|(table, at)| DiagramPlace { table, at: at.into() })
            .collect();
        places.sort_by(|a, b| a.table.cmp(&b.table));
        places
    }

    // After the text was measured again; false when no card's shape changed.
    pub fn reshape(&self, shapes: Vec<DiagramCardShape>) -> bool {
        let shapes: Vec<CardShape> = shapes.into_iter().map(CardShape::from).collect();
        self.lock().reshape(&shapes)
    }
}

impl ErDiagramLayout {
    fn lock(&self) -> MutexGuard<'_, ArrangedDiagram> {
        self.arranged.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

// A card's shape from its measured text: as wide as its longest row and as tall as its rows.
#[uniffi::export]
pub fn diagram_lay_out_card(header: DiagramTextSize, rows: Vec<DiagramRowText>) -> DiagramCardLayout {
    let rows: Vec<RowText> = rows.into_iter().map(RowText::from).collect();
    DiagramCardLayout::from(card::lay_out(header.into(), &rows))
}

#[uniffi::export]
pub fn diagram_text_metrics() -> DiagramCardMetrics {
    DiagramCardMetrics {
        pad_x: card::PAD_X,
        badge_gap: card::BADGE_GAP,
        type_gap: card::TYPE_GAP,
        max_header: card::MAX_HEADER,
        max_name: card::MAX_NAME,
        max_type: card::MAX_TYPE,
        badge_scale: card::BADGE_SCALE,
    }
}

#[uniffi::export]
pub fn diagram_zoom_range() -> DiagramZoomLevels {
    DiagramZoomLevels {
        levels: zoom::LEVELS.to_vec(),
        min: zoom::MIN,
        max: zoom::MAX,
        detail: zoom::DETAIL,
    }
}

#[uniffi::export]
pub fn diagram_zoom_in(zoom: f64) -> f64 {
    zoom::step_in(zoom)
}

#[uniffi::export]
pub fn diagram_zoom_out(zoom: f64) -> f64 {
    zoom::step_out(zoom)
}

#[uniffi::export]
pub fn diagram_zoom_clamp(zoom: f64) -> f64 {
    zoom::clamp(zoom)
}

// The zoom that shows a `width` by `height` diagram whole in the viewport, never past 100%.
#[uniffi::export]
pub fn diagram_zoom_fit(width: f64, height: f64, viewport_width: f64, viewport_height: f64) -> f64 {
    zoom::fit((width, height), (viewport_width, viewport_height))
}

#[uniffi::export]
pub fn diagram_zoom_opening(width: f64, height: f64, viewport_width: f64, viewport_height: f64) -> DiagramOpening {
    let (zoom, whole) = zoom::opening((width, height), (viewport_width, viewport_height));
    DiagramOpening { zoom, whole }
}

// The zoom as a label shows it, a whole percent.
#[uniffi::export]
pub fn diagram_zoom_percent(zoom: f64) -> u32 {
    zoom::percent(zoom)
}

// Pixels per diagram unit in a PNG of a `width` by `height` diagram.
#[uniffi::export]
pub fn diagram_png_scale(width: f64, height: f64) -> f64 {
    export::png_scale(width, height)
}

// The name a save dialog offers for the diagram of `schema`, with `extension` and no dot before it.
#[uniffi::export]
pub fn diagram_file_name(schema: Option<String>, extension: String) -> String {
    export::file_name(schema.as_deref(), &extension)
}

fn position(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

fn index(at: u32) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX)
}

impl From<&DiagramColumn> for DiagramColumnInfo {
    fn from(column: &DiagramColumn) -> Self {
        Self {
            name: column.name.clone(),
            type_name: column.type_name.clone(),
            primary_key: column.primary_key,
            foreign_key: column.foreign_key,
            nullable: column.nullable,
        }
    }
}

impl From<&DiagramTable> for DiagramTableInfo {
    fn from(table: &DiagramTable) -> Self {
        Self {
            table: TableName {
                schema: table.table.schema.clone(),
                name: table.table.name.clone(),
            },
            columns: table.columns.iter().map(DiagramColumnInfo::from).collect(),
        }
    }
}

impl From<&DiagramRelation> for DiagramRelationInfo {
    fn from(relation: &DiagramRelation) -> Self {
        Self {
            name: relation.name.clone(),
            from: position(relation.from),
            from_columns: relation.from_columns.iter().copied().map(position).collect(),
            to: position(relation.to),
            to_columns: relation.to_columns.iter().copied().map(position).collect(),
            optional: relation.optional,
            unique: relation.unique,
        }
    }
}

impl From<Point> for DiagramPoint {
    fn from(point: Point) -> Self {
        Self { x: point.x, y: point.y }
    }
}

impl From<DiagramPoint> for Point {
    fn from(point: DiagramPoint) -> Self {
        Self { x: point.x, y: point.y }
    }
}

impl From<Rect> for DiagramRect {
    fn from(rect: Rect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }
}

impl From<DiagramRect> for Rect {
    fn from(rect: DiagramRect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }
}

impl From<CardShape> for DiagramCardShape {
    fn from(shape: CardShape) -> Self {
        Self {
            width: shape.width,
            header_height: shape.header_height,
            row_height: shape.row_height,
            rows: position(shape.rows),
            footer: shape.footer,
        }
    }
}

impl From<DiagramCardShape> for CardShape {
    fn from(shape: DiagramCardShape) -> Self {
        Self {
            width: shape.width,
            header_height: shape.header_height,
            row_height: shape.row_height,
            rows: index(shape.rows),
            footer: shape.footer,
        }
    }
}

impl From<&Card> for DiagramCard {
    fn from(card: &Card) -> Self {
        Self {
            at: card.at.into(),
            shape: card.shape.into(),
        }
    }
}

impl From<&EdgePath> for DiagramEdge {
    fn from(edge: &EdgePath) -> Self {
        Self {
            start: edge.start.into(),
            start_stub: edge.start_stub.into(),
            control_start: edge.control_start.into(),
            control_end: edge.control_end.into(),
            end_stub: edge.end_stub.into(),
            end: edge.end.into(),
            start_dir: edge.start_dir,
            end_dir: edge.end_dir,
        }
    }
}

impl From<DiagramTextSize> for TextSize {
    fn from(size: DiagramTextSize) -> Self {
        Self {
            width: size.width,
            height: size.height,
        }
    }
}

impl From<DiagramRowText> for RowText {
    fn from(row: DiagramRowText) -> Self {
        Self {
            badge: row.badge.map(TextSize::from),
            name: row.name.into(),
            type_name: row.type_name.into(),
        }
    }
}

impl From<CardLayout> for DiagramCardLayout {
    fn from(layout: CardLayout) -> Self {
        Self {
            shape: layout.shape.into(),
            name_x: layout.name_x,
        }
    }
}

#[cfg(test)]
#[path = "diagram_tests.rs"]
mod tests;
