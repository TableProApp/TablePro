# 0094: Find in the grid and highlight rules live in the core

- **Status**: Accepted; amends 0091; a date's match amended by 0128
- **Date**: 2026-12-11

## Context

The Linux app finds text in a grid (`services/grid/find_matches.rs`) and colors rows and cells by highlight rules (`services/grid/highlight.rs`, kept by `persistence/highlight_rules_*.rs`), all in its own crate. The macOS app has both in Swift. The Windows app has neither, and its grid reads a result one window of text at a time from the core's `ResultStore` ([0003](0003-result-windows-for-native-grids.md)), so it cannot search or color past the rows on screen by itself. [0063](0063-the-macos-app-holds-its-results-in-the-core-before-its-engines-move.md) settled that find is a store call. ROADMAP C-12 moves both.

## Decision

### Find

- `tablepro_core::grid::find`: a cell matches when its whole value holds the query, folded as `str::to_lowercase` folds it. A value with no text of its own, NULL, a blob or an unreadable value, never matches. Matches come row by row, then along the columns in the order the grid shows them; a hidden column is not searched. `find_matches` reads rows of `Value`s with their pending values laid over, as Linux holds them.
- The FFI's `ResultSet::find(query, columns, overlay, cancel)` searches every row the set holds, in a sort's order, off the caller's thread and cancellable. `columns` are the set's columns in the order shown; `overlay` is the pending edits the grid draws (`GridOverlay`), read in place of the stored values, with new rows after the data rows. The text searched is the text the window shows for the cell, whole.
- It returns a `GridFind` the app keeps: the count, the match at an index, the first match at or below a row (wrapping to the first), a cell's index and the matches in a range of rows, which is how a grid draws them. A search stops at 1,000,000 matches and says so (`is_cut`).

### Highlight rules

- `tablepro_core::grid::highlight` holds the rule (`HighlightRule`: column by name and occurrence, a filter operator and its value, case, color, row or cell), its validity and its evaluation, moved from Linux unchanged: the first rule that holds sets a row's color, a cell rule wins over a row rule, numbers compare as numbers in a numeric column, LIKE runs without backtracking, and the operands are read once per compile.
- The FFI's `ResultSet::highlighter(rules)` compiles them against the set's columns. `GridHighlighter::rows(first, count)` gives the rows a rule colors, read from the stored values with the pending edits `set_overlay` gave in their place; DEFAULT and an unreadable value are no value, so they meet no rule, and a blob meets only IS NOT NULL.
- The stored form is Linux's `highlight-rules` document, version 1, now `tablepro_storage::highlight_rules::HighlightRulesDocument`: a scope (the app's key for a connection and database), then a schema and a table, then the rules in order. Linux keeps its file and its keys. The FFI's `HighlightRuleStore` opens one such file, writes it whole on each change, and forgets a scope by prefix, a schema, or the tables a drop left out. A file a newer build wrote is never written over (`load_document_blocking`, moved from Linux's state file).

### Sync

Highlight rules stay on the device on every platform, as the Mac keeps them: its settings catalog (`settings/macos.rs`) has no category for them and its `HighlightRuleStorage` writes a file per connection beside the app. 0091's Consequences line for column layouts and table filters now holds for highlight rules too; a category for them comes with its own ADR.

## Rationale

- One rule for every app: a cell that holds the text, or a row a rule colors, is the same cell on Linux and Windows, and the Mac can take the same calls when its results move into the store (0063).
- The store holds every row, so a find or a rule reads the whole result off the UI thread, never only the rows a window drew.
- Keeping the matches in the core bounds what crosses the FFI to what a grid draws.

## Consequences

- Linux's find no longer matches a blob's or an unreadable value's placeholder text, which the app words; it found "bytes" in every blob cell before. Everything else Linux searched and colored is unchanged, and its stored rules read back as they were.
- The Mac's own find (match case, whole word, regular expression, column scope, replace) and its rules' extra operators stay Swift until its results move; the core's find is the Linux one.
