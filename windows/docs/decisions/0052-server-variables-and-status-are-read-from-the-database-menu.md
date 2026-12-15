# 0052: Server variables and status are read from the Database menu

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

PostgreSQL, MySQL and MariaDB, and SQL Server each expose server variables and status counters. Windows needs one place to read them without leaving the workspace. The core owns the statements and the row mapping ([core 0140](../../../core/docs/decisions/0140-server-variables-and-status-are-read-through-the-ffi.md)), and the app words, filters and lays them out.

## Decision

Database adds Server variables..., enabled when the connection's engine can read variables or status and no export runs. It opens a read-only dialog with a `SelectorBar` for Variables and Status. Each section has a filter box and a refresh button, and the dialog reads both lists when it opens. A refresh reads them again, keeps the rows already shown when it fails, and never runs on a timer.

A row shows the setting's name, value, category and description, with its unit beside the value and the full text in a tooltip. The list is virtualized and keeps the server's order. An engine that supports one list shows one section; an engine that supports neither leaves the menu item disabled.

## Rationale

- `SelectorBar` is the app's fixed-section switcher, including inside dialogs. It fits two read-only sections without the document semantics of `TabView`.
- The core's support record keeps an empty section off the screen, and the filter runs over the rows the last read returned.
- A refresh keeps good rows on failure, as the app's other reads do, and an explicit button keeps the server's counters from being polled.
- Errors stay in the dialog's `InfoBar`, so a failed read does not open another `ContentDialog`.

## Consequences

- SQLite and other engines with no settings dialect do not enable the menu item.
- A read-only connection reads the same lists; no setting changes here.
- A raw counter is shown as the server reports it. A rate or ratio is not computed without the samples it needs.
- A low-privilege login sees what the server shows it, and a refused read is worded in the dialog.