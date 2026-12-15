# 0137: Server processes are listed and ended through the FFI

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

PostgreSQL, MySQL/MariaDB and SQL Server each keep a list of their own sessions. An administrator needs to see what runs on the server and stop a runaway statement or end a session. The macOS app reads those lists in its own providers per engine, with the statement forms per engine. The shared core already owns each engine's dialect and the write gate, and Windows and Linux need the same list and the same statements without a second mapper per app.

## Decision

An `ActivityDialect` sits beside the DDL dialect, reached through `SqlDialect::activity()`. It is `None` for an engine with no process list, SQLite for one, so an app offers nothing rather than an error to word. Each engine answers three things: the statement that lists its sessions aliasing the column names the core reads (`process_id`, `user_name`, `database_name`, `client`, `state`, `command`, `seconds`, `query_text`), the actions it takes (`Cancel`, `Terminate`), and the statement that runs one action on one session id. A session id is an integer the server's own list answered, never text, so no action statement interpolates arbitrary SQL. PostgreSQL lists `pg_stat_activity` and omits `backend_type` before version 10; MySQL and MariaDB list `information_schema.PROCESSLIST`; SQL Server lists `sys.dm_exec_sessions` and offers terminate only, since the engine has no per-statement cancel.

The core maps a row of any engine's answer by those column names (`ProcessColumns`, `process_at`): a missing optional column or an empty value reads as absent, and the query text stops at 2000 characters so a large generated statement does not travel through the FFI on every refresh. Each engine's list leaves out the reading session and, on SQL Server, the engine's own sessions.

The FFI exports `server_processes` on `DatabaseSession` as one read on an editor session of its own, so a workspace transaction never sees the query. It also exports `server_process_actions`, the actions the engine takes, and `plan_process_action(action, id)`, which returns a `ProcessActionPlan` carrying the statement and its Safe Mode gate. An action the engine does not take is refused before a plan exists. A plan runs once through the write gate: Read-only refuses, Confirm asks, and Silent runs without a question. The run re-plans the statement on the connection's dialect and refuses where it differs (`admin.not_as_planned`), as a maintenance run does, then sends it on an editor session of its own in autocommit so a `KILL` never lands inside a transaction. A statement the server refused ends `Failed`; one that never answered ends `Unknown`, since only the server can say whether the session is still there.

## Rationale

- One reader for every engine: the aliases let the core map all engines' rows with one reader, and Linux reads the same rows without a second mapper.
- The dialect owns the statement: version differences and the engine's own vocabulary stay where the engine knows its server.
- Plan, gate, run once mirrors maintenance and catalog changes: the statement shown is the one sent, and the write gate applies at the same levels.
- An editor session runs each engine's own statement the way its client does. The driver write batch wraps statements in a transaction and returns only counts, so it cannot carry a `KILL`.

## Consequences

- An engine with no activity dialect offers no process list, and its FFI calls answer `admin.unsupported`.
- Query text is cut at a character boundary, and a row without a readable id is skipped since no action could name it.
- SQL Server offers terminate alone until the engine has a cancel statement the app can send.
