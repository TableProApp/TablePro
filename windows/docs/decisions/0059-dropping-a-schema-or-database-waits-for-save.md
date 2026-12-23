# 0059: Dropping a schema or database waits for Save

- **Status**: Accepted; extends 0040
- **Date**: 2026-12-24

## Context

[0040](0040-truncate-and-drop-wait-for-save-the-structure-under-a-table-and-the-connect-timeout.md) holds a truncate or an object's drop until Save. Drop schema, Drop database and Drop keyspace still ran once answered, so the same word in the same menu did two things.

## Decision

- All three ask their question, then join the window's `PendingCatalogChanges`, as a table's drop does. Preview SQL, Save, Discard and the question before the window closes cover them with no rule of their own.
- A held schema's row is struck through and marked. A database has a row only where databases are schemas, so the bar also says "schema", "database" or "keyspace" before the name.
- The row's menu and the database menu offer to cancel a drop, by name.
- Save runs them in the core's order: schemas after the objects, databases last and each by itself (core [0149](../../../core/docs/decisions/0149-schema-and-database-drops-join-the-changes-held-until-save.md)). A save that stops part way keeps waiting only the schemas and databases the server still lists.

## Consequences

- A window can move into a database whose drop it holds. Saving then drops that database, and the window goes back to the connection's own.
- New schema and New database still run once answered.
