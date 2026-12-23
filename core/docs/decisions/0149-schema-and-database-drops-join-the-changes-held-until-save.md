# 0149: Schema and database drops join the changes held until Save

- **Status**: Accepted; supersedes 0092's refusal of a held schema or database drop
- **Date**: 2026-12-24

## Context

[0092](0092-object-drops-changes-run-together-and-a-connections-connect-timeout.md) runs the truncates and object drops an app held until Save as one write, and refuses a schema or database change among them. An app that holds every drop until Save, as Windows now does, needs the core to order those too. PostgreSQL and SQL Server refuse to drop a database inside a transaction, so one write cannot hold them all.

## Decision

- `DatabaseSession::plan_catalog_changes` takes `DropSchema` and `DropDatabase`. Schemas run after every truncate and object drop, in the same write. Databases run last.
- A `CatalogChange` runs as one or more writes, in order. Plans of one `WriteKind` that follow each other share a write, so a transactional engine still lands every truncate, object and schema drop or none of them. The database drops are a write of `WriteKind::DatabaseChanges`, which runs statement by statement.
- A write starts only once the one before it landed. Safe Mode's level and the plans are checked again on each write's lease.
- When a later write is refused, fails or is cancelled, the outcome is `Unknown` with `landed` counting the operations of the writes before it. `Failed` still means nothing changed.
- Creating a schema or database is still refused among held changes (`catalog.not_batchable`).

## Consequences

- A refused database drop does not undo the truncates and drops saved with it. The app takes out what landed and keeps the rest waiting.
- Where a database is a schema, as on MySQL, a held table of a held database is dropped first, then the database.
- An object elsewhere that something in a held schema uses, such as a sequence in another schema, drops before that schema and can be refused. On a transactional engine nothing lands, and Cascade or a second Save gets there.
