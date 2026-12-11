# 0093: Copy As and pasted rows cross the FFI through the table editor

- **Status**: Accepted; amends [0030](0030-storage-import-and-library-through-the-ffi.md) and [0068](0068-the-pending-edit-tracker-and-undo-move-to-the-core.md)
- **Date**: 2026-12-11

## Context

`core::grid::copy` renders a grid copy in every format, and the FFI exposed it over a `ResultSet` and a `DatabaseSession` (#4653): rows as they were read, an INSERT whose columns are all plain and nullable. A grid with pending edits shows other values than the set holds, and an INSERT of a new row has to leave out what the server fills, which only the table's catalog columns say. The Linux grid copies its rows through the tracker for both.

0030 kept `PastedTable` and `PastedRows` off the FFI until a paste into the grid had its key-based edits. 0068 moved the tracker into the core, keyed by primary key, with the FFI's `TableEditor` holding it. How the Linux app reads a paste (cells or text, the size check, one value for the cell, rows against the columns) lived in its `edit/paste.rs`.

The tracker keeps new rows bottom up for a grid that shows the newest on top, and puts a batch in last first so it reads down in its own order. The FFI's `TableEditor` placed new rows after the data in that map's order, so the Windows grid showed several duplicated rows reversed.

## Decision

- `TableEditor` copies: `copy(rows, places, columns, format)` in every `GridCopyFormat`, `copy_as_insert(rows, places, columns)` and `copy_in_clause(rows, places, column)`. `places` are grid rows, the set's data rows then the new rows; `columns` are result columns in the order the grid shows them. A data row lays its pending values over what was read, and a new row reads a value the server fills as NULL, as Linux's snapshot does. A copy reads the tracker under one hold, so an edit or an undo made while it runs cannot mix two states, and a new row gone by then is refused rather than copied as NULLs; the app still drops a copy whose rows moved since it named them by place. An INSERT takes the editor's catalog columns, leaves out the ones that write nothing and a new row's server-filled cells, and needs a table (`copies_inserts`). `DatabaseSession::speaks_sql` says whether an IN list is SQL the engine runs, and `grid_cells_format` names the clipboard format a copy's cells go in.
- `core::import::read_paste(source, columns, in_order, at_cell)` reads a paste as Linux did: cells or text past `MAX_CSV_FILE_BYTES` are too large, then nothing, too many cells, one value for the cell, rows, or the line a value is refused on. `PASTE_CONFIRM_ROWS` (1,000) is when an app asks first, and `PastedRows::read_nulls` gives a document engine's NULL the new row's cell. The Linux app calls them. `paste_byte_limit` gives the FFI's apps the same bound, so they stop reading another program's clipboard there.
- `TableEditor::read_paste(source, in_order, at_cell)` reads against the editor's columns off the UI thread and returns `PasteRead`. A query result's columns go by the names it read, aliases included, as its copies name them; a name two of its columns share names neither, so a value under it goes in by place or is left out, never into the other column; its rows stay in the core as a `PastedRows` object with the count, the values left out and whether to ask first. `insert_pasted(rows)` inserts them as one `InsertDrafts` step, so one undo takes them back; rows another editor read, or rows already inserted, are refused with `edit.paste_changed`.
- The FFI's `TableEditor` lists new rows in the order they were made, by draft id, wherever a place names one: the overlay, a cell edit, a duplicate, a delete, a copy and the row a failed save names.

## Rationale

- A copy and a paste take the values the grid shows and the rows the user made, which only the tracker holds.
- The rows of a paste cross the boundary once: the app learns how many there are before asking, and the insert uses what was read.
- One reading of a paste for every app, with the Linux tests behind it.
- Draft ids grow as rows are made, so their order is the order a grid that adds rows at the bottom shows, and it does not change after an undo puts a row back.

## Consequences

- 0030's `PastedTable` and `PastedRows` stay off the FFI as types; the editor's `read_paste` and `PastedRows` object are their FFI form.
- The C# bindings are regenerated. The Windows app copies and pastes through `TableEditor` where a tab has one, and through `ResultSet::copy` and `copy_result_in_clause` for a result no editor holds.
- A Linux paste reads as before, through the core.

## Alternatives considered

- **The app sends the shown values to the core.** Each value would cross as text and lose the type the copy writes it with.
- **Paste returns the rows to the app.** A paste of 100,000 rows would cross twice, and the app has nothing to do with them but hand them back.
- **Reverse a batch in the FFI's insert.** The tracker's own undo and the Linux grid read the map's order, so only where the FFI names a place may change.
