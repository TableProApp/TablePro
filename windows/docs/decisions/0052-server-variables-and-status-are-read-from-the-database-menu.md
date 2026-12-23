# 0052: Server variables and status are read from the Database menu

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

PostgreSQL, MySQL and MariaDB, and SQL Server each expose server variables and status counters. Windows needs one place to read them without leaving the workspace. The core owns the statements and the row mapping ([core 0141](../../../core/docs/decisions/0141-server-variables-and-status-are-read-through-the-ffi.md)), and the app words, filters and lays them out.

## Decision

Database adds Server variables..., enabled when the connection's engine can read variables or status and no export runs. It opens a read-only dialog with a `SelectorBar` for Variables and Status. Each section has a filter box, a refresh button and a progress ring of its own, and the dialog reads both lists when it opens. A section's refresh reads its own list again and never runs on a timer.

A failed read is said in its own section, in an `InfoBar` over the list that names the list. Where the section already shows rows, it keeps them and says the time they were read; the next read that answers closes the bar.

A row shows the setting's name, value, category and description, with its unit beside the value and the full text in a tooltip. The selected row's value shows in full in a read-only `TextBox` under the list, and Ctrl+C or Copy value in the row's menu copies it as shown. A category or description the core hands as a key is worded from `ServerSettingCategory_<key>` or `ServerSettingDescription_<key>`, a dot read as an underscore, as an error code is. A value the core marks as a total since the server started says so (`ServerSettingsValueTotal`), so a SQL Server counter named per second never reads as a rate. The list is virtualized and keeps the server's order. An engine that supports one list shows one section; an engine that supports neither leaves the menu item disabled.

The dialog takes the window's width up to 960 DIP of content, and the list's height up to 320, and follows the window as it is resized. Its four columns share the row in fixed proportions, so a narrow window narrows every column and trims its text.

## Rationale

- `SelectorBar` is the app's fixed-section switcher, including inside dialogs. It fits two read-only sections without the document semantics of `TabView`.
- The core's support record keeps an empty section off the screen, and the filter runs over the rows the last read returned.
- Each list is its own read, so each says its own failure and keeps its own rows; one bar for both could not say which rows were old.
- An explicit button keeps the server's counters from being polled.
- `ContentDialog`'s template turns off horizontal scrolling, so content wider than the window is cut off rather than scrolled. The window can be 720 DIP wide.

## Consequences

- SQLite and other engines with no settings dialect do not enable the menu item.
- A read-only connection reads the same lists; no setting changes here.
- A counter that needs two readings shows its total; no rate is computed.
- A key the core adds needs its string here, or its cell is empty.
- A low-privilege login sees what the server shows it, and a refused read is worded in its section.
