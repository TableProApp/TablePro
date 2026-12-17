# 0135: Maintenance runs as planned statements on an editor of its own

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

The engines offer maintenance operations on what they already hold: PostgreSQL's VACUUM, ANALYZE, REINDEX and CLUSTER, MySQL's and MariaDB's OPTIMIZE TABLE, ANALYZE TABLE, CHECK TABLE and REPAIR TABLE, and SQLite's VACUUM, ANALYZE, REINDEX and integrity check. What an operation names and what it takes differs by engine, several statements refuse a transaction (VACUUM and CLUSTER on PostgreSQL, VACUUM on SQLite), and CHECK TABLE and the integrity pragma answer with rows an app shows as notes. The macOS app builds these statements per driver and runs them one at a time, and its builders are the probed reference for the statement forms and the kinds each operation acts on.

## Decision

Each engine's DDL dialect declares the operations it offers: where one acts (object, object or database, database), the kinds of object it acts on, and the options its statement takes. `plan_maintenance` turns one operation, its options and a target into a `DdlPlan`, refusing an operation the engine does not offer, a target it has no statement form for and an option it does not take, before any statement is built.

The FFI plans a run into a `MaintenancePlan` holding the statements and the Safe Mode gate, as `CatalogChange` does for catalog operations. The run executes on an editor session of its own, one statement at a time in autocommit, never inside a transaction, and collects the note columns (`msg_text`, `integrity_check`, `quick_check`) of the result sets, leaving a value of `ok` out, with the server's notices. Each note carries a level, because a failure can arrive under a success: MySQL's `Msg_type` of `error` and every integrity check row are problems, and PostgreSQL's WARNING, such as a VACUUM that skipped a table it may not touch, is a warning. A statement the server refused ends the run as `Failed`; one that never answered leaves the rest unrun and the outcome `Unknown`.

## Rationale

- One plan, one review, one run: the run re-plans on the session's dialect and refuses where the statements differ (`catalog.not_as_planned`), as a catalog change does.
- An editor session runs statements the way each engine's own client does, which already keeps VACUUM out of a transaction and streams rows. The driver write batch wraps its statements in a transaction and returns only counts, so carrying maintenance through it would need a new write kind and a result channel in every driver.
- Options are checked against the declaration before the statement is built, so a caller outside the app cannot interpolate a value into the SQL.
- A maintenance statement classifies as a write, never as destructive, so Safe Mode's write gate covers it.

## Consequences

- An engine that offers no maintenance lists none, and its planner refuses every operation.
- A database-scope operation names no object in its statements, and stays offered from any row it is reached from.
- A run keeps no result sets beyond the notes it read, so a grid is not offered.
