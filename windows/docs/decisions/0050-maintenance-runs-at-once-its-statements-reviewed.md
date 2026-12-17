# 0050: Maintenance runs at once, its statements reviewed

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

The engines offer maintenance operations on what they already hold: VACUUM, ANALYZE, REINDEX and CLUSTER on PostgreSQL, OPTIMIZE TABLE, ANALYZE TABLE, CHECK TABLE and REPAIR TABLE on MySQL and MariaDB, and VACUUM, ANALYZE, REINDEX and the integrity check on SQLite. They differ from Truncate and Drop ([0040](0040-truncate-and-drop-wait-for-save-the-structure-under-a-table-and-the-connect-timeout.md)), which wait for Save: a maintenance act has no row edits to hold with, and several of its statements refuse a transaction, so one held until Save would land inside a write that cannot carry it ([core 0135](../../../core/docs/decisions/0135-maintenance-runs-as-planned-statements-on-an-editor-of-its-own.md)).

## Decision

A table's context menu carries a Maintenance submenu with one item per operation the engine offers on that kind of object. Each item opens a dialog in the shape the catalog dialogs use: the operation's options, the statements planned again as they change, and a Run button the Safe Mode gate enables. The plan's gate is the question: at every level but Read-only the dialog's Run click is the confirmation, and where Safe Mode refuses, the dialog refuses before the server sees anything. The run goes out under the window's export bar, with the same progress and Stop, and the dialog shows what the server answered: MySQL's `Msg_text` and SQLite's integrity check rows, a value of `ok` left out, and PostgreSQL's notices. A note the core marks a warning or a problem titles the dialog The server reported problems, never Maintenance completed.

## Rationale

- Running at once keeps the statements out of the pending write that Save sends, so an operation the engine refuses to wrap cannot land inside one.
- The dialog plans through the core, so the preview is the run: the statements shown are the ones the run re-plans and checks.

## Consequences

- A database-scope operation, such as SQLite's whole-file VACUUM and integrity check, is offered from any row and names no object in its statements. It keeps the row's schema, which on SQLite names the attached file the row lives in.
- An operation the engine has no statement form for is not offered: the planner refuses, and a dialog's Run stays disabled.
