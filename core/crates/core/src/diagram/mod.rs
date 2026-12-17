// A schema's entity-relationship diagram: each table a card of its columns, each foreign key a line between the rows
// it joins. The core builds, lays out and places it; each app measures its text, draws it and exports it (core ADR
// 0130).

mod arranged;
pub mod card;
pub mod export;
pub mod layout;
mod model;
pub mod scene;
pub mod zoom;

pub use arranged::ArrangedDiagram;
pub use model::{DiagramColumn, DiagramRelation, DiagramTable, SchemaDiagram, TableRead};
