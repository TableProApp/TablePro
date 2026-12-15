# 0051: Server processes are listed and acted on from the Database menu

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

An administrator watches what runs on a server, then stops a statement or ends a session. The macOS app does that in its Server Dashboard. Windows has no server view, and the core now lists the sessions and plans the two actions ([core 0137](../../../core/docs/decisions/0137-server-processes-are-listed-and-ended-through-the-ffi.md)).

## Decision

Database > Server processes opens a tab of the workspace, one per window, and is enabled where the engine takes an action. The tab holds a command bar, the sessions in the app's own data grid, and the selected session's whole statement under it.

- **The list refreshes by itself.** Every 5 seconds by default, or every 2, 10 or 30, or not at all. The timer runs only while the tab is the one shown and the window is not minimized, and no read starts while another is under way. A read keeps the scroll position, the sort order and the selected session, found again by its id and its session key.
- **The grid shows the columns the engine answers.** Their order on screen is the server's until a header is sorted, and a duration sorts by its seconds.
- **Cancel query and Terminate session** are in the command bar and the row's menu, on one selected session, enabled where that session takes them. Terminate always asks, with the session, the statement and the connection named and Cancel as the default button. Cancel query asks where Safe Mode does. A read-only connection lists and changes nothing.
- **The outcome shows in an InfoBar** above the grid, and a failed read in one of its own, so a lost connection never takes away what was said about an action. After Terminate the list is read again up to four times at once, then on the timer, and the session is said to be over only once a list comes back without it: a server can answer long before it has rolled a transaction back.

The tab is left out of the saved session, as a terminal tab is, and comes back after a reconnect.

## Rationale

- A list that is watched belongs in a tab: a modal dialog blocks the query the administrator compares it with, and it cannot stay open while a session is ended.
- The app's grid brings sorting, copying, column sizing and its accessibility tree, which a list built for this view would have to repeat.
- A failure on the timer is announced once. Said on every read, a screen reader would repeat it every few seconds.

## Consequences

- SQL Server shows no Cancel query button, since the engine takes no such action.
- The list holds what the login may see, and the empty text says so.
