//! A schema's entity-relationship diagram: each table as a card of its
//! columns, each foreign key as a line between the rows it joins.
//!
//! The tab reads the schema's tables in the background with Stop, and
//! the core lays them out by their keys (core ADR 0130); the tab draws
//! them on a canvas that pans, zooms, moves cards and exports PNG and
//! SVG. A focusable widget stands where each card is drawn, so the
//! keyboard and a screen reader move from table to table and hear each
//! one's columns and the tables it joins.

mod canvas;
mod canvas_imp;
mod canvas_input;
mod card_text;
mod describe;
mod draw;
#[cfg(test)]
mod engines;
mod export;
mod fetch;
#[cfg(test)]
mod fixtures;
mod node;
mod palette;
mod tab;
mod tab_imp;
#[cfg(test)]
mod tests;

pub(crate) use self::tab::{DiagramTab, DiagramTabInit};
