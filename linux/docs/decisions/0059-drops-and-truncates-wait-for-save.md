# 0059: Drops and truncates wait for Save

- **Status**: Accepted; amends 0034
- **Date**: 2026-12-24

## Context

Truncate Table and the drops of a table, a schema and a database ran as soon as their alert was answered. On the Mac they wait for Save with the rows, so one wrong click there costs a Discard, and on Linux it cost the table.

## Decision

Every drop and truncate chosen in the sidebar waits for Save, a database's and a keyspace's included.

- **One list per session.** A table is emptied or dropped, not both, so the later choice takes the place of the earlier. Choosing the same command again takes it back, as Cancel in the row's menu does, and Discard takes back all of them. The rows of the tables and schemas are marked while they wait.
- **A bar over the tabs** names the connection and each change, with Preview SQL, Discard and Save, and Stop Saving while they run. Every session of the window has its own there, since a database's drop belongs to its connection's session, which can be behind another. Ctrl+S runs them when the tab in front has nothing to save.
- **The tables run first, in one write** that the core plans ([ADR 0092](../../../core/docs/decisions/0092-object-drops-changes-run-together-and-a-connections-connect-timeout.md)): on an engine with transactional DDL all of them land or none. Then each schema and database runs on its own, in the order chosen, and only if everything before it landed. PostgreSQL and SQL Server refuse a database's drop in a transaction, and the window has to close the database first.
- **What lands leaves the list,** and a schema or database that lands takes the changes inside it off too. What fails, or was stopped, waits again with everything after it.
- **An outcome nobody knows locks Save.** A second truncate could take rows added since, so only Discard is left, and it reads the sidebar again.
- **Closing asks once.** What waits is one more entry of Save Changes, after the tabs. Save there runs the rows first, and a row save that fails leaves the drops waiting. Nothing of them is kept once the session is gone.
- **Safe Mode asks at Save,** with every statement, not when the change is chosen.

What 0034 does between the alert and the DROP now happens at Save: the window closes the database's own session through its prompts, then the connection's session drops it. A prompt answered Cancel leaves the drop waiting. When Save came from a close prompt, that prompt already covers the database's session, so no second one is asked: it would wait for the first.

## Rationale

- **The same command means the same on both apps.** A user who learned on the Mac that nothing runs before Save would lose a table here.
- **A save per change would lose the order.** Dropping a table and then its schema works in one order only.

## Consequences

- Creating a schema or a database still runs at once, as it does on the Mac: there is nothing to undo.
- The drops hold the process while they run, as every save does, so a quit waits for them.
