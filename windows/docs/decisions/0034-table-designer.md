# 0034: The table designer

- **Status**: Accepted; amends the Structure part of [0007](0007-browsing-a-connection.md)
- **Date**: 2026-11-29

## Context

[0007](0007-browsing-a-connection.md) gave a table tab a Structure view that only reads: the columns, indexes and foreign keys in the data grid and the CREATE script. The core has the editable designer through the FFI (`TableDesigner`, core [0013](../../../core/docs/decisions/0013-catalog-operations.md)), and [core 0127](../../../core/docs/decisions/0127-the-designer-says-what-a-draft-may-change.md) adds what each part of a draft may change and why not. The Linux structure tab and the macOS structure editor are the references. The data grid edits a result set's cells only, so it cannot hold a draft of a structure.

## Decision

- **The Structure view of a table edits it** when the connection is not read only; a view, any other object with rows and a read-only connection keep the read-only grid. The core opens the designer when Structure first shows. One the core refuses keeps the read-only grid with the reason on the bar.
- **Columns are rows of WinUI controls in a `ListView`**: a TextBox for the name, an AutoSuggestBox for the type with the engine's suggestions, CheckBoxes for Nullable, Primary key and Auto increment, TextBoxes for the default and the comment, and ComboBoxes for the character set and collation where the engine picks them from the server's list. Each row keeps its controls across edits, so a field being typed in keeps its caret. Indexes and foreign keys are list rows added in a ContentDialog, as Linux adds them in a dialog. One the draft added opens its dialog again; one the table has is removed and a new one added, as on Linux, since a drop and add from the record would lose what it does not carry, such as an index's method, INCLUDE columns and storage or a key's deferral. The index dialog offers expression keys and a condition where the engine takes them, and checks each with the core as it is typed.
- **Every edit asks the core again.** `TableDesigner.Abilities` turns each control on only where the engine takes its change, with the core's reason as the tooltip and UIA help text; `Plan` gives the pending count and the statements. A typed type or default the parser refuses is marked on its field, and Save shows the core's blocker.
- **Pending changes are marked** with a strip at the start of the row, as the data grid marks rows: added, changed or removed, also read out as the item's status. A removed column, index or key stays in its list, dimmed, with Restore, until Save or Discard. One the draft added goes at once.
- **Reorder only where the server gets the order**: a new table's columns move with Move up and Move down, or Alt+Up and Alt+Down, where the engine keeps the declared order. The core has no statement that moves an existing column, so an existing table's columns do not move; that is its own change (ROADMAP S-25).
- **Save goes through the core's gate.** Where Safe Mode asks, something is lost, or the engine runs statement by statement, the review dialog lists what is lost and the statements, with Cancel as the default. A save the gate runs goes straight through, as a row save does. Every field is off while a save runs and while the table is read again after it, and a save that lands refreshes the tab's rows. One whose outcome is unknown, or whose table could not be read again, holds the next save until Discard reads the table again. A guard that found the table changed since it was read says so, and Discard then reads it again. Pending row edits on the same tab are saved or dropped first, as the change reads the rows again. The tab reads its rows again once a change lands or may have, whichever command saved it, after any page read in flight, without the sort, whose column's place may have moved, and with the filter following a renamed column and dropping a dropped one's rules; the rows take no edit while the change runs, and a refresh of the rows reads a clean design again when Structure shows, while a draft keeps its edits until Discard reads the table.
- **Save, Discard and Preview SQL follow the view shown.** While Structure shows a designer, the window's Save changes, Discard changes and Preview SQL, and Ctrl+S, act on the draft, as on macOS. The view's footer has the same three with the pending count. A close waits for a save in flight, then asks about a draft as about row edits, and Save there saves both. Refresh asks the same about the draft, and reads the table again only once it is saved or dropped.
- **New Table... opens a tab of its own** on an empty draft, from the Database menu, a table's menu and a schema's menu in the tree. From the Database menu it goes in the database picked in the window where databases are schemas. Its sections are Columns, Indexes, Foreign Keys and SQL, the CREATE statement as planned. Once the save lands, the tree reads again and the table's own tab takes its place, on Structure. A new table tab is not written to the session file, so an older build never reads its kind; Reopen Closed Tab brings back an empty one in the same schema.
- **The table's options** show as an Options section where the engine changes them: the character set and collation, Convert columns, and the next auto increment, which the core reads against the numbered column.

## Consequences

- `ITabSession` gains `OpenTableDesignerAsync` and `GetObjectsAsync`; `TableDesign` in the app model holds the draft, its marks and the save flow over `ITableDesigner`, tested without the core.
- The browse UI test reads the Structure view's columns from the designer's fields, not the read-only grid.
- A structure draft is not kept across a relaunch, as on Linux.

## Alternatives considered

- **Edit columns in the data grid.** Its editing works over a result set's cells and the core's row editor; a draft of a structure is neither, and checkboxes, a type picker and per-field refusals would be new grid features.
- **A column editor dialog per column, as for indexes.** Every change would take a dialog; Linux and macOS edit a column's fields where they show.
- **Rename an existing table in the designer.** The tab follows its table by name, and Linux offers the name field only for a new table; a rename stays a later change.
- **Edit an index or key the table has in its dialog.** Saving it drops and adds it from the record, which keeps no index method, INCLUDE columns, storage or key deferral, so the change would lose them without a word.
