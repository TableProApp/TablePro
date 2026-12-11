# 0039: Copy As and pasting rows in the grid

- **Status**: Accepted; amends [0003](0003-data-grid-control.md) and [0006](0006-editing-table-rows.md)
- **Date**: 2026-12-11

## Context

The grid's menu and Edit had one Copy, the selection as Excel's TSV. The core renders every other copy and reads a paste of rows into the tracker (core [0093](../../../core/docs/decisions/0093-copy-as-and-pasted-rows-cross-the-ffi-through-the-table-editor.md)). Paste reached only the SQL editor. A table tab has no editor, so Edit's Undo and Redo were off there, and the grid answered neither Ctrl+Z nor Ctrl+Y, which left its row edits without an undo.

## Decision

### Copy

- Copy keeps its output. Copy with headers is the same text with the columns' names first, on every grid.
- Copy as, on a results grid, holds CSV, CSV with headers, JSON, Markdown, then INSERT statements and IN clause, as macOS's Copy Special. Each takes the selected rows under the selected columns in the order shown, with their pending edits and new rows; the IN list takes the one column a range covers, else the focused cell's. INSERT needs a table the rows are one of, and IN an engine that reads SQL. The work runs on the pool; a failure, a copy whose rows an edit moved meanwhile, and the values an IN list left out show in the tab's status.
- The grid's menu and Edit have both, Edit's Copy as a submenu. Keys follow macOS with Shift for Option, since Ctrl+Alt is AltGr in some languages (0025): Copy with headers Ctrl+Shift+C, Copy as JSON Ctrl+Shift+J. Both are rebindable in the Data grid group (0028); Ctrl+C in the grid now copies only without Shift. A submenu's items are not in the tree while it is closed, so Copy as JSON's key sits on the window's content and runs the item.
- Every copy of a results grid's rows puts the core's cells beside the text in the format `grid_cells_format` names, as a stream, so a paste reads each value and NULL back exactly and places copied columns by name.

### Paste

- Ctrl+V or Shift+Insert in an editable grid, Edit > Paste while the grid had focus last or the tab has no editor, and Paste on the grid's menu read the cells a copy offered, else the text, and paste from the focused cell's column on, over the columns shown. Edit > Paste still pastes text into the SQL editor otherwise.
- One value goes into the focused cell as typed there, a NULL as Set value puts it, unless an edit moved the rows while the paste was read. Rows go in as new rows after the data, one undo step, and are selected; the status says how many and how many values no column took. Past 1,000 rows a dialog asks first, Paste the default. A table tab's grid and an editable query result paste alike.
- What the core could not read, a locked table and a table read again meanwhile are said in the tab's status, as other edit refusals are.

### Undo

- In an editable grid, Ctrl+Z undoes and Ctrl+Y, Ctrl+Shift+Z or Ctrl+Shift+Y redoes the row edits, and Edit's Undo and Redo reach them in a table tab. The keymap keeps the shifted redo keys from the grid's commands.

## Rationale

- The copy the user sees is the one the core renders, with the pending edits the grid shows, so a pasted copy and an exported page agree.
- The cells beside the text carry what Excel's TSV cannot: a NULL apart from an empty string, and the column each value came from.
- Shift is the modifier the platform leaves free next to Ctrl, and the copy keys keep macOS's letters.

## Consequences

- `DataGridView` raises `PasteRequested`, `UndoRequested` and `RedoRequested`, and takes `CopyCells` from its host; `GridClipboard` sets and reads the two formats, reading another program's clipboard only up to `PasteSource.ByteLimit` (64 MiB of UTF-8) before it holds more.
- A grid with no core rows, as Structure's lists, copies with headers but has no Copy as or Paste.

## Alternatives considered

- **Copy as on the Copy item itself, as a split button.** WinUI's menus have none, and the formats are a list of their own on macOS and Linux.
- **Ctrl+Alt+C and Ctrl+Alt+J.** 0025 refuses Ctrl+Alt for AltGr.
- **Text alone on the clipboard.** A NULL would paste back as an empty string, and a copy between tables would fill columns by place.
