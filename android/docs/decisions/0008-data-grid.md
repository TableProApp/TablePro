# 0008: A data grid of our own

- **Status**: Accepted. Not yet measured on a phone
- **Date**: 2026-12-28

## Context

A page of a table can have 1,000 rows and dozens of columns. It has to scroll both ways without dropping frames, keep its header and key column in place, and work with touch, a mouse, a keyboard and TalkBack. Material has no data table for Compose. The lazy layouts of Compose scroll one way, and a grid of them composes every cell on the screen.

## Decision

- **Rows are items of a `LazyColumn`, and a row draws its cells itself.** One node per row, not one per cell. Sideways scrolling only draws again.
- **A cell becomes a node when a screen reader explores the screen**, and only while it is visible.
- **The core keeps the rows.** `GridModel` asks for the block around what is shown, off the main thread, and never holds the whole result. A table and a query's result use the same grid.
- **Column widths come from the first rows** and stay, so a column never moves under a finger.
- **On a phone, rows are cards unless someone picks the grid.** A grid shows two or three columns there.

## Consequences

- Hit testing, the ripple, focus, the selection and what TalkBack reads are our code, with tests on Robolectric.
- The grid passes when 95 percent of frames take less than 8.3 ms on a 120 Hz phone, for 1,000 rows by 30 columns. `:benchmark` measures it, and [`CONTRIBUTING.md`](../../CONTRIBUTING.md) says how. An emulator's numbers don't count.
- If it fails on layout, the next step is one node for all rows on the screen.

## Alternatives considered

- **A composable for each cell.** It is the usual way, and every cell would get its semantics for nothing. At 20 rows by 12 columns, each new row composes 12 texts in the frame it appears.
- **`RecyclerView` in an `AndroidView`.** It is proven for long lists. It scrolls one way too, and brings views, their themes and their focus into a Compose screen.
- **A web view with a table.** Selection, TalkBack and the keyboard would all behave unlike the rest of the app.
