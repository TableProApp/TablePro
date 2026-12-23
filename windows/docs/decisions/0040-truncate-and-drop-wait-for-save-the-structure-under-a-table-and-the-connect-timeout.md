# 0040: Truncate and Drop wait for Save, the structure under a table, and the connect timeout

- **Status**: Accepted; supersedes 0012's running a truncate or drop once answered; extended by 0059
- **Date**: 2026-12-11

## Context

[0012](0012-catalog-operations-table-filters-and-export-progress.md) ran a truncate or a drop as soon as its question was answered and offered Drop on tables only, both waiting on the core. The macOS app marks a truncate or drop on its sidebar row, holds it until Save, previews it with Preview SQL, drops it with Discard and runs all of them in one plan. The core now plans the other drops and runs held changes as one write ([core 0092](../../../core/docs/decisions/0092-object-drops-changes-run-together-and-a-connections-connect-timeout.md)). The object tree's table rows had no children, and the connection form had a query timeout but no connect timeout, which the Mac's form has.

## Decision

### Truncate and Drop wait for Save

- The object menu's Truncate... and Drop... ask the same question with the planned statements, then hold the change in the window's `PendingCatalogChanges` (`TablePro.App.Model`), one per object: a drop takes the place of a truncate on the same table, and the other way round. Cancel truncate and Cancel drop take one back.
- Drop is offered on views, materialized views, foreign tables and sequences where `CatalogAbilities.Drops` says the engine has it, with Cascade where `DropObjectCascade` is set.
- A held object's row strikes its name through for a drop and shows a caution glyph with a tooltip; its accessible name ends "truncated on save" or "dropped on save".
- An InfoBar over the tabs counts the changes and names the tables, with Save, Preview SQL and Discard. File > Save changes, Discard changes and Preview SQL act on them when the tab in front has nothing of its own to save, discard or preview.
- Save plans them together (`PlanCatalogChanges`), shows every statement in Safe Mode's review, and runs them through the export bar's Cancel. Landed, the window does what each did when it ran at once (0012): a dropped object's tabs, filter and layout go, every table tab reads again, the tree reads again. A refusal keeps every change waiting. An outcome that may have run in part takes out the changes the core says landed, and the drops of objects the catalog no longer lists, so a second Save never runs one again. While Save runs, Cancel truncate, Cancel drop and Discard are off.
- Closing the window or a detached window's last tab, disconnecting, quitting, signing out and restarting ask Save, Don't save or Cancel after the tabs' own questions. A disconnect drops what was held. Nothing held outlives the window.

### The structure under a table

- A row with columns (`ObjectFolders.HasRows`) opens on its chevron into Columns, Indexes and Foreign keys, read once per expand through `GetStructureAsync`, with their counts. A view shows Columns, and Indexes or Foreign keys only where the engine keeps some on it. A read that fails says why in a row of its own and reads again on the next expand.
- A column shows its type, and "primary key" with a key icon; an index its keys and whether it is unique or the primary key; a foreign key its columns and what they reference.
- Clicking the table's own row opens it and leaves its children closed. A column, index or key opens its table on Structure, and its menu has Show structure and Copy name.

### Connect timeout

- The form's Options have Connect timeout beside Query timeout: seconds, 1 to 600, empty for each step's own bound, refused out of range under the field. It saves to `SavedConnection.ConnectTimeoutSeconds`, where the Mac keeps it, so sync, Duplicate and the connections file carry it, and Test and Connect read it as the core does. A Team Library copy's edit carries it in the copy's details.
- A file engine keeps both timeouts the form shows. It dropped the query timeout before.

## Rationale

- Stock WinUI: MenuFlyout, ContentDialog, InfoBar, TreeView with `HasUnrealizedChildren`, FontIcon and `TextDecorations`.
- The core orders and runs the held changes, so the app holds a list and words it.

## Consequences

- A truncate or drop that waits is not kept across a restart, as the Mac's is not.
- The tree reads a table's structure on expand, a catalog read per table opened that way.
