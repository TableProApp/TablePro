# 0038: Export database and Import SQL file

- **Status**: Accepted
- **Date**: 2026-12-11

## Context

The core writes a whole database or schema as one SQL file and runs such a file back in process ([core 0011](../../../core/docs/decisions/0011-sql-dump-and-import-in-process.md)), and the FFI carried both, but nothing in the app reached them. The Linux app has Export Database and Import SQL File in its main menu; the macOS app has Export and Import in its File menu and the sidebar.

## Decision

### Where they are

- Database > Export database... and Import SQL file..., enabled from the core's `DatabaseSession.Transfer`: Export where the engine dumps, Import where it does and neither the connection nor its Safe Mode is read-only. Both are off while the window's bar is busy with an export, an import or a catalog change.
- A schema row's menu has Export database..., with that schema picked; a database row, where the server's databases are the catalog's schemas, has Export database... and Import SQL file... for that database; a file connection's folders have both for the whole file.
- No default keys: the shortcut presets name none for them on Windows.

### Export database

- A ContentDialog with the options the core takes, as the Linux dialog has them: Contents (Whole database, or one schema where the database's schemas are its own), Include rows and Compress with gzip; then the system's save picker with `<database>[-<schema>]-<date>.sql` or `.sql.gz` (`DumpPlan`).
- Where the server's databases are the catalog's schemas, the dump reads the database the window shows by name (`DumpScope.Schema`), since a window can be in another database than its connection.
- It runs in the bar table exports use: the tables written out of all and the rows, with Cancel, which leaves no file. The bar says what it wrote; what the file could not carry (values written as NULL, objects left out or carried in part, tables whose keys point at each other) opens in a dialog, a sentence each, worded from the report's lists.

### Import SQL file

- The system's open picker for `.sql` and `.gz`, then one ContentDialog for the three stages, as on Linux: the file, where it runs and the options (Stop at first error; Run as one transaction where the engine's DDL rolls back, only with Stop); the bytes read and the statements run and failed, with Stop; then the outcome, a sentence per fact, the first 100 failures by line, and Copy details with every failure the core kept and its statement. The dialog cannot close while the file runs.
- Safe Mode: where Confirm writes asks, the dialog says so and Import is the answer for the whole file, as on Linux. The core holds the file back until told it was answered and refuses it on a read-only connection (`ImportSqlFileAsync(confirmed:)`), so the gate does not rest on the menu's state. Safe Mode is read when the file starts, as an editor run's is: a level saved as it starts refuses it before the first statement, and one saved while it runs applies to the next import.
- Copy details carries each failed statement as the file holds it, as on Linux: the file is the user's own, and nothing is copied until they ask.
- The file runs in the database the window shows, opened there or moved there. Once something may have run, the tree and every table tab read the catalog again. A tab with edits comes forward and asks about them first.

### Back up and restore a SQLite database

- Database > Back up database... and Restore database..., and the same two in the menu of a file connection's folders, where the engine copies its file (`DatabaseEngine.BacksUpToFile`). Restore is off on a read-only connection and under Safe Mode's Read-only, which the core refuses too.
- The save picker offers the database's own name with the date. The open picker takes any file, since a backup can have any suffix and the core checks what it holds before it writes.
- One question before a restore, at every Safe Mode level. It names the connection, the path of the file that is replaced and the backup, says when unsaved changes to tables or waiting Truncate and Drop changes are discarded, and Enter cancels.
- The backup is written into the open file, so every tab and window stays on it. What waited for the old database never reaches the restored one: once the restore worked, this window's row edits, structure drafts and waiting Truncate and Drop changes are dropped without another question (`WorkspaceTabs.RestoreAsync`), and the tree and every table tab read again. A query's text and a new table's draft stay. A restore that stopped or failed left the old data, so everything waiting stays too.

## Rationale

- The core decides what each engine offers, the gate and every count; the app words and lays them out ([core 0122](../../../core/docs/decisions/0122-a-screen-s-states-counts-and-codes-live-in-the-core-and-each-app-words-them.md)).
- Stock WinUI controls: MenuFlyout, ContentDialog, CheckBox, ComboBox, ProgressBar, InfoBar and the Windows App SDK pickers.

## Consequences

- The import's options are the core's two; macOS's encoding choice does not apply, since the core reads UTF-8 and gzip only.
- macOS's Back Up Database, which runs the engines' own tools, has a Windows counterpart for SQLite only (core 0011).
