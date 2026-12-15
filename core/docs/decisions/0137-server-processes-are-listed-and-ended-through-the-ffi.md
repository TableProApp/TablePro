# 0137: Server processes are listed and ended through the FFI

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

PostgreSQL, MySQL, MariaDB and SQL Server each list their own sessions, and an administrator needs to see what runs and to stop a statement or end a session. The macOS app reads those lists in a Swift provider per engine. The core already owns each engine's dialect and the write gate, so Windows and Linux can share one list and one way to act on it.

Three facts make an action less simple than the statement it sends:

- A session id is reused. By the time a listed row is acted on, its id can belong to another session.
- PostgreSQL answers `pg_terminate_backend` and `pg_cancel_backend` with `false` and a warning when the session has ended, not with an error.
- PostgreSQL hides most of another role's row, its `backend_type` included, from a role without `pg_read_all_stats`. MySQL and SQL Server leave out the sessions a login may not see.

## Decision

`SqlDialect::activity()` gives an engine's `ActivityDialect`, and `None` where the engine has no list. The dialect answers the statement that lists the sessions, under the aliases `ProcessColumn` names, the actions the engine takes, the statement that runs one on an id, what a session's state means, and whether the server's reply says the session was reached. `ProcessList::read` maps every engine's rows by those aliases. An absent column is left out of the list, so an app shows only what the engine says.

Each session carries a `session_key`, which tells it from a later one under the same id: the backend's start time and role on PostgreSQL, the client's host and port on MySQL and MariaDB, the connection id on SQL Server. It also carries the actions it takes now: an idle session has no statement to cancel.

The FFI exports three calls on `DatabaseSession`:

- `server_processes` is a pooled metadata read, so a list on a timer opens no connection of its own.
- `server_process_actions` is what the engine takes, empty where it has no list.
- `plan_process_action(action, process)` returns a `ProcessActionPlan` with its statement and its Safe Mode gate. Read-only refuses, and Terminate asks at every level, Silent included, since the server rolls back the session's open transaction.

A plan runs once, on an editor session of its own in autocommit, because `KILL` is refused inside a transaction. It reads the list again on that connection first and sends nothing unless the session is still the one listed, and, for Cancel, still runs the same statement. The outcome is `Done`, `Changed` when the session had ended or moved on, `Failed` when the server refused, or `Unknown` when no answer came.

## Rationale

- Comparing identity on the connection that acts leaves a gap of one round trip, the smallest one these engines allow: none of them takes a condition on a kill.
- A `false` reply counted as done would tell an administrator a session ended that the server never found.
- Reading the list through the pool and acting through an editor session matches what each needs: the read is frequent and may be cancelled, the action must not share a transaction.

## Consequences

- An engine with no `ActivityDialect`, such as SQLite, answers `admin.unsupported`.
- SQL Server offers Terminate alone: it has no statement that cancels another session's request.
- Query text stops at 2,000 characters, cut by the server.
- A session's own list never shows the session that reads it.
