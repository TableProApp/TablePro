# 0069: Compare schemas writes a script and runs nothing

- **Status**: Accepted
- **Date**: 2027-01-01

## Context

The core compares the tables of two schemas and plans what makes one like the other (`schema_diff`). A plan can drop tables, and each of its steps is a write of its own, so a failure halfway leaves part of it applied. The macOS app has Compare & Sync as a paid feature, and what is paid there is paid here (ROADMAP D-02).

## Decision

Database > Compare schemas... asks for the plan that holds `compare_sync`, then opens a tab of the workspace.

- **This connection is always the target.** The source is another open connection to the same product, or another schema of this one. The script then opens in an editor of the connection and the database it is for, never in the source's.
- **Open script is the only way out.** It puts the script in a new editor tab. Running it goes through the editor, with Safe Mode's question and the history like any other script.
- **The whole script or nothing.** A table shows its statements to be read, without a button to run them. On SQLite the script turns foreign keys off around a table that is made again. One of its statements alone would delete the rows that point to that table.
- **The script's tab stops at the first error**, whatever the setting for scripts says, also after a relaunch. On SQL Server, and on SQLite where a table is made again or dropped, the script undoes itself in any tool. D1 and a libSQL server promise neither a transaction nor foreign keys off between statements. So every DROP TABLE is a comment there, as is everything after a change the person has to make by hand, with counts in front of it that say whether it is safe. If a script stops with the foreign keys off, the tab rolls back and puts the connection's settings back, and says so when that fails. That would take along a transaction the person had open, so the tab refuses such a script until it is committed or rolled back.
- **Nothing is dropped or created on a guess.** A name that is a view or another object on the other side stays, and so does every table that looks gone when the source's login may not see them all. A table the target's login may miss isn't created, and one that either login sees only in part is left alone. Small queries per engine answer that, and only a compare asks them.
- **What is lost is said twice**: above the list for the whole script, and at each table, a dropped table included.
- **A changed choice clears the result**, so the script on offer is always the one for the choices shown.
- **The limits stand on the screen**, before and after a compare: only tables are compared, and a CHECK constraint can be missed. The script fits the target as it was at the compare, and nothing checks that again. Both servers' versions stand next to their names.

The tab is left out of the saved session, as a diagram tab is, and comes back empty after a reconnect.

## Consequences

- Running a sync from this screen needs the plan's foreign key mode and its precondition, which the FFI doesn't carry. It stays open in ROADMAP A-01.
- A PostgreSQL or SQL Server connection compares the database it opened. Another one needs a connection of its own.
