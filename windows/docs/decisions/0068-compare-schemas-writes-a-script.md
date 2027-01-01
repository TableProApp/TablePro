# 0068: Compare schemas writes a script and runs nothing

- **Status**: Accepted
- **Date**: 2027-01-01

## Context

The core compares the tables of two schemas and plans what makes one like the other (`schema_diff`). A plan can drop tables, and each of its steps is a write of its own, so a failure halfway leaves part of it applied. The macOS app has Compare & Sync as a paid feature, and what is paid there is paid here (ROADMAP D-02).

## Decision

Database > Compare schemas... asks for the plan that holds `compare_sync`, then opens a tab of the workspace.

- **This connection is always the target.** The source is another open connection to the same product, or another schema of this one. The script then opens in an editor of the connection and the database it is for, never in the source's.
- **Open script is the only way out.** It puts the script in a new editor tab. Running it goes through the editor, with Safe Mode's question and the history like any other script.
- **The whole script or nothing.** A table shows its statements to be read, without a button to run them. On SQLite the script turns foreign keys off around a table that is made again. One of its statements alone would delete the rows that point to that table.
- **What is lost is said twice**: above the list for the whole script, and at each table, a dropped table included.
- **A changed choice clears the result**, so the script on offer is always the one for the choices shown.
- **The limits stand on the screen**, before and after a compare: only tables are compared, and a CHECK constraint can be missed. Both servers' versions stand next to their names.

The tab is left out of the saved session, as a diagram tab is, and comes back empty after a reconnect.

## Consequences

- Running a sync from this screen needs the plan's foreign key mode and its precondition, which the FFI doesn't carry. It stays open in ROADMAP A-01.
- A PostgreSQL or SQL Server connection compares the database it opened. Another one needs a connection of its own.
