# 0137: Server processes are listed and ended through the FFI

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

PostgreSQL, MySQL, MariaDB and SQL Server each list their own sessions, and an administrator needs to see what runs and to stop a statement or end a session. The macOS app reads those lists in a Swift provider per engine. The core already owns each engine's dialect and the write gate, so Windows and Linux can share one list and one way to act on it.

Four facts make an action less simple than the statement it sends:

- A session id is reused. By the time a listed row is acted on, its id can belong to another session.
- A session runs one statement after another, and two of them can have the same text. A cancel meant for the first must not stop the second.
- PostgreSQL answers `pg_terminate_backend` and `pg_cancel_backend` with `false` and a warning when the session has ended, not with an error.
- PostgreSQL hides most of another role's row, its `backend_type` included, from a role without `pg_read_all_stats`. MySQL and SQL Server leave out the sessions a login may not see.

## Decision

`SqlDialect::activity()` gives an engine's `ActivityDialect`, and `None` where the engine has no list. The dialect answers the statement that lists the sessions, under the aliases `ProcessColumn` names, the actions the engine takes, the statement that runs one on a session, what a session's state means, and whether the server's reply or its error says the session was already gone. `ProcessList::read` maps every engine's rows by those aliases. An absent column is left out of the list, so an app shows only what the engine says. A state is the server's own word: SQL Server calls a session `sleeping` whether or not it left a transaction open, so its count of open transactions is a column beside it.

Each session carries a `session_key`, which tells it from a later one under the same id: the backend's start time on PostgreSQL, the client's host and port with the server's own name, port and starting second on MySQL and MariaDB, the connection id on SQL Server. A restarted MySQL server numbers its sessions from the start again, and every client on its own socket has the host `localhost`; `UNIX_TIMESTAMP()` less `Uptime` is that second exactly, since one statement reads both from one clock. The name and port tell apart two servers started in the same second, one standing in for the other. A replication thread has no host, so no key. A `statement_key` tells its statement from the next: the query's start time on PostgreSQL, the query id on MariaDB, and on MySQL the second the statement began, the finest it says. The session also carries the actions it takes now: an idle one, or a thread that runs no statement, has nothing to cancel, and one whose keys the server hides takes none, since nothing could tell it from its successor.

`tablepro_session::processes` reads the list, plans an action and runs it, so every app keeps the same checks. Linux calls it directly. The FFI wraps it for the other apps in three calls on `DatabaseSession`:

- `server_processes` is a pooled metadata read, so a list on a timer opens no connection of its own.
- `server_process_actions` is what the engine takes, empty where it has no list.
- `plan_process_action(action, process)` returns a `ProcessActionPlan` with its statement and its Safe Mode gate. Read-only refuses, and Terminate asks at every level, Silent included, since the server rolls back the session's open transaction.

A plan runs once, on an editor session of its own in autocommit, because `KILL` is refused inside a transaction. It reads the list again on that connection first and sends nothing unless the session is still the one listed, and, for Cancel, still runs the same statement. The outcome is `Done`, `Changed` when the session had ended or moved on, `Failed` when the server refused, or `Unknown` when no answer came.

## Rationale

- Comparing identity on the connection that acts leaves a gap of a few round trips, milliseconds where the question before it can stay open for minutes. MariaDB closes it for a cancel with `KILL QUERY ID`, which names the statement and no later one. Elsewhere `KILL` takes no condition, so MySQL and SQL Server allow nothing smaller, and PostgreSQL goes the same way to keep one path and a statement a person can read.
- A `false` reply counted as done would tell an administrator a session ended that the server never found.
- Reading the list through the pool and acting through an editor session matches what each needs: the read is frequent and may be cancelled, the action must not share a transaction.

## Consequences

- A PostgreSQL role with `pg_signal_backend` but not `pg_read_all_stats` sees other roles' sessions and cannot act on them here.
- A read that crosses a second's edge can date a MySQL statement one second off. The cancel then answers `Changed`, and the next list is right. Two runs of one text on one session that begin within the same second read as one.
- To a PostgreSQL role that cannot read `backend_type`, another role's logical replication or parallel worker looks like a client. It is listed and takes no action.
- An engine with no `ActivityDialect`, such as SQLite, answers `admin.unsupported`.
- SQL Server offers Terminate alone: it has no statement that cancels another session's request.
- Query text stops at 2,000 characters, cut by the server.
- A session's own list never shows the session that reads it.
