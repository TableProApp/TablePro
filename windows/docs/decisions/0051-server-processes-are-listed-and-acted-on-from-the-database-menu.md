# 0051: Server processes are listed and acted on from the Database menu

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

PostgreSQL, MySQL and MariaDB, and SQL Server keep a list of their sessions, and an administrator needs to see what runs on the server and stop a runaway statement or end a session. The macOS app shows that list in its Server Dashboard. Windows has no server view yet. The core already owns each engine's dialect and the write gate, so the list, the row mapping and the action statements come from the shared core ([core 0137](../../../core/docs/decisions/0137-server-processes-are-listed-and-ended-through-the-ffi.md)), as maintenance does ([0050](0050-maintenance-runs-at-once-its-statements-reviewed.md)).

## Decision

Database adds Server processes..., enabled when the connection's engine offers an action the app can send and no export runs. It opens a dialog in the shape the maintenance dialog uses: the server's sessions read on opening and again on Refresh, each row showing ID, user, database, state, duration and query text, with the full query in a tooltip. Selecting a session enables an action choice holding only the actions that engine takes: Cancel query and Terminate session on PostgreSQL and MySQL, Terminate session alone on SQL Server. The planned statement shows in monospace below the choice, and Run stays disabled while nothing is selected or the connection's Safe Mode refuses the write.

Run closes the list and hands the plan to the workspace. At Safe Mode's Confirm level the workspace asks the same question a planned save asks, with the statement and the connection's name; Read-only never enabled Run and Silent runs without a question. The plan runs once under the window's export bar with its Stop, and the outcome is shown: a finished action opens the list again, read anew, so the session's new state shows; a refused statement or one that never answered opens a note worded as a failed maintenance run is, the unknown outcome saying only the server can tell whether it ran.

## Rationale

- The statement is planned through the core and shown before Run, so what the user reads is what the run sends, re-checked against the connection on the way out.
- Safe Mode's question keeps one shape: a Confirm action shows the planned statement as a save does, and Read-only refuses before anything is sent.
- Reopening the refreshed list after a finished action closes the loop; there is no timer the server is asked to answer on every tick.
- A failed refresh keeps the rows already shown, so a timeout does not empty the view.

## Consequences

- A connection whose engine offers no process list, such as SQLite, does not enable the menu item.
- A read-only connection still lists the sessions and disables Run, with the reason written in place of the action hint.
- SQL Server offers terminate only, since the engine has no per-statement cancel the app sends.
- The dialog holds one action at a time and does not change the session's tab or transaction: the list and the action each use an editor session of their own.
