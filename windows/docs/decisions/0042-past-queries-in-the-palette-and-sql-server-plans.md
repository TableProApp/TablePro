# 0042: Past queries in the palette, and SQL Server's plans

- **Status**: Accepted
- **Date**: 2026-12-11

## Context

The command palette ranked its rows with a C# port of the macOS quick switcher and never listed a past query: the History kind had only a glyph. Explain threw for a plan the driver fetches, so SQL Server had none. The core now ranks Open Quickly, lists past queries and runs driver plans ([core 0095](../../../core/docs/decisions/0095-open-quickly-ranks-in-the-core-and-sql-server-plans-come-from-the-driver.md)).

## Decision

### Ranking

- The palette hands its rows to a `QuickOpenIndex`, built on the pool once per set of rows, and each keystroke searches it there; the C# scorer and `schema.name` reader are gone. Scopes, the recent picks file and what a row opens stay the app's.

### Past queries

- The palette lists what the core's `PastQueriesAsync` gives for the front connection and every connection of the shown project, the whole library with none: statements typed into an editor or Explain that ran without an error, one row per statement and connection, newest first, at most 200. They rank as History, under Recent queries, and the Queries scope shows them.
- A row shows the statement's first line. Its subtitle is the database it ran in for the front connection, and the connection and database ("Shop / sales") for another. A word past the first line still finds it.
- A row holds the statement's first 4,096 characters, which the search reads; committing it reads the whole statement (`QueryHistory.GetStatementAsync`), and one that left the history since says so. Committing a row of the front connection opens a new query tab with the statement, in the database it ran in where the engine has several. Another connection's row opens there, connecting it first; the person picked it, so the link's question is not asked. A second window hands it to the main window, as a link does.

### SQL Server's plans

- Explain plan offers SQL Server's Estimated plan and Actual plan, worded here, which the core fetches and parses into the same plan view as the other engines.
- Every variant asks Safe Mode first, through `DatabaseSession.GateExplain`: an EXPLAIN as the statement it sends, a plan that runs the statement (EXPLAIN ANALYZE, Actual plan) as that statement, and an estimated plan as a read, unless a SET or USE in it would run while SQL Server plans. Before this, EXPLAIN ANALYZE ran a write with no question.
- A statement the server returns no plan for reads "There's no query plan for this statement on this connection."

## Rationale

- One ranking in the core lists the same row first on every app for the same typing.
- Reading past queries per connection before they are joined keeps one busy connection from hiding the rest, as macOS does.

## Consequences

- A new kind of palette row is a `QuickOpenKind` in the core and a glyph and a section title here.
- Another engine's driver plan needs nothing new in the app.
