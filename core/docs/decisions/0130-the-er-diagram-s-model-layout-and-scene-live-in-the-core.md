# 0130: The ER diagram's model, layout and scene live in the core

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

The Linux app reads a schema, builds its entity-relationship diagram, lays it out and draws it in `ui/diagram/` of its own crate. The macOS app has its own diagram in Swift. The Windows app has none. Everything but measuring text, drawing and writing a file is the same on every platform. ROADMAP C-14 moves it.

## Decision

- `tablepro_core::diagram` holds the model, moved from Linux: `SchemaDiagram`, the tables sorted by name with their columns and key marks, and the foreign keys between them as relations. A relation is optional when a key column takes NULL, and unique when its columns hold the primary key or a unique index's.
- It also holds the layout and scene, card sizing from the text an app measured (`card::lay_out`), the zoom levels with Best Fit and the zoom a diagram opens at (`zoom`), and a PNG's scale and the file name a save dialog offers (`export`).
- `ArrangedDiagram` places the cards and routes one line per relation. It keeps the order cards are drawn in, with a raised card on top, and keeps a moved card's place through a refresh. The area a view scrolls over keeps the room a moved card left, so a move or a refresh never shifts what is on screen.
- `tablepro_session::diagram::read_diagram` reads every table of a schema with its columns, keys and indexes, two at a time, with progress and Stop. It lists the tables itself rather than through the catalog, whose reads cannot be stopped. One table that fails fails the read, rather than draw the schema without it.
- The FFI's `DatabaseSession::read_diagram` returns an `ErDiagram`. `ErDiagram::arrange` gives an `ErDiagramLayout`, which an app draws and moves cards on. The `diagram_*` functions give the card metrics, the zoom steps and the export sizing.
- Each app measures text, draws and exports PNG and SVG with its own toolkit.

## Rationale

- One schema lays out the same on Linux and Windows.
- The read runs in the session, beside the tabs and the object tree, and Stop ends it.

## Consequences

- Linux's diagram behaves as before, and its tests run unchanged against the core.
- The Mac keeps its Swift diagram until it moves onto the core.
