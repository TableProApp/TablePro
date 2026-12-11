# 0041: Find in the grid and highlight rules

- **Status**: Accepted
- **Date**: 2026-12-11

## Context

Edit > Find and Ctrl+F reached only the SQL editor, and the app had no highlight rules. The Linux app has a find bar over its result grid and highlight rules per table, and the macOS app has both. The core now holds the matching, the rules and their file ([core 0094](../../../core/docs/decisions/0094-find-in-the-grid-and-highlight-rules-live-in-the-core.md)).

## Decision

### Find

- With a result grid focused, the keys of the `find` command (Ctrl+F unless a preset moved them) and Edit > Find open a find bar above the grid, laid out as the SQL editor's: the box, the count, Previous, Next and Close. A table tab's Structure view has none.
- The search runs through the core over every row the result holds, its pending edits included, 150 ms after typing stops; a newer search cancels the one before. A typed search goes to the first match at or below the focused row, as on Linux, and selects its cell while the keyboard stays in the box.
- Enter or F3 goes to the next match and Shift with either to the previous, wrapping; F3 also works with the grid focused. Escape closes the bar and puts the keyboard on the grid at the last match.
- The count reads "2 of 37", "No results", or "1 of 1,000,000+" past the core's limit, from the editor bar's strings. Rows arriving, an edit, a sort, a column moved or hidden, and another result set search again, keeping the match it was on.
- Every match draws a yellow wash and the current one orange, as a browser's find does; in high contrast each gets an outline in the system's hot track or highlight color instead. A match's UIA ItemStatus says "Match" or "Current match".

### Highlight rules

- The grid's cell menu has Highlight: Rows where *column* = *value* and Cells where *column* = *value* (or is NULL), each a submenu of the seven colors with the rule's color checked, Remove highlight when such a rule exists, and Highlight rules..., as macOS offers it. Query > Highlight rules... opens the same editor.
- The editor is a ContentDialog with one Expander per rule in the order they apply: Enabled, Column (a repeated name numbered, a missing one marked unavailable), Condition (the filter bar's operators), its value boxes (From and To for between, a comma list for one of), Color, Apply to Row or Cell, Match case, Move up, Move down and Remove rule. Each change shows on the grid at once, and the header says what a rule does or why it colors nothing.
- The grid draws a rule's color as a light wash of the Windows palette's color under the text, a pending edit's wash over it and a find's over both; high contrast draws no rule color. A cell's UIA ItemStatus says "Highlighted red" and so on, after any pending mark.
- A table tab keeps its rules per connection, database, schema and table in `highlight-rules.json`, the core's file, and drops them with the table, schema, database or deleted connection, as its filter. A query tab keeps its rules until it closes. The rules stay on this PC (core 0094).

## Rationale

- The core reads every row and the pending edits, so the count and the colors are the whole result's, never the rows drawn.
- WinUI's own controls: TextBox, Button, MenuFlyoutSubItem, RadioMenuFlyoutItem, ContentDialog, Expander, ComboBox, RadioButtons, ToggleSwitch and CheckBox. The grid draws the washes itself, as it draws its pending marks (0003).

## Consequences

- The grid takes an `IGridTints` from its host; `ResultTints` reads the core a block of 64 rows at a time and is cleared by each change.
- The macOS find's options and replace are not offered; the core's find is the Linux one (core 0094).
