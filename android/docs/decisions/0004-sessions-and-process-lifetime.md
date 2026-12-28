# 0004: Sessions belong to the process

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

Android makes a screen again when the phone turns, runs several windows of one app at once, and ends the process when it needs the memory. From Android 14 it also [freezes an app](https://source.android.com/docs/core/perf/cached-apps-freezer) about 10 seconds after it goes to the background, and closes its sockets.

A database session holds temporary tables, settings and perhaps an open transaction. It has to outlive a screen, and it can't outlive the process.

## Decision

- **One `SessionStore` for the process holds one session per connection.** A window holds the connections it opened, and one closes shortly after the last window lets go.
- **An idle connection may die in the background.** When the app returns, or the network changes, it calls `check_connection()` on each session. The core tests the connection and dials again only when it is gone.
- **Running work keeps the app alive.** A query, a save, an import or an export runs under one foreground service of type `dataSync`, with a notification that has Stop. A database file on its way to another app has no Stop, because half a file helps nobody.
- **A write whose answer never came is told as that.** The connection may go after the server did the work, so the app says that it isn't known, and shows where to look. It doesn't send the write again by itself.
- **After the process ends, the app shows where people were and runs nothing by itself.** It may read a table's page again. A statement runs again only when the person asks.

## Consequences

- A connection that still answers keeps its open transaction. When one was lost, the app says the server rolled it back, unless its `COMMIT` was already on the way.
- Nothing keeps the phone awake for an idle connection.
- Android stops a `dataSync` service after 6 hours in a day. The core then stops the work and says how far it got.
- Google Play wants a declaration and a video for the service.

## Alternatives considered

- **`reconnect()` on return.** The core has it already. It also drops a connection that works, and the open transaction with it.
- **Telling the core how long the app was away.** The desktop apps do this after sleep. The core ignores up to 30 seconds, and Android closes sockets after 10.
- **A service that keeps idle connections open.** Google advises against one, and it costs battery all day.
- **WorkManager, or a transfer job the user starts.** Google suggests them for transfers. The system may run either one again, and an import that runs twice writes its rows twice.
