# 0151: libSQL shares SQLite's SQL and ClickHouse's HTTP client

- **Status**: Accepted
- **Date**: 2026-12-26

## Context

A libSQL server, Turso's included, is SQLite behind HTTP. Its driver needs the catalog queries, the DDL plans with their table rebuild, and the dump of the SQLite driver. It also needs the HTTP client of the ClickHouse driver, which dials through the session's transport. A driver crate may not use another driver.

The official `libsql` crate has a remote client. It opens its own sockets, so a connection could not go through an SSH tunnel or a relay, and it brings its own TLS setup.

## Decision

- **The SQL lives in `core/crates/sqlite-dialect`.** It holds the dialect, the DDL, the dump and the catalog reads. Each driver gives it a `CatalogReader` that runs a query and hands back rows, through sqlx for a file and over Hrana for a server.
- **What a server cannot do is a constructor.** `SqliteDialect::libsql_server` leaves out `VACUUM` and `ANALYZE`, which the server refuses.
- **The HTTP client lives in `tablepro_net::http`.** It holds the connector over a `Transport`, the TLS stream and the reading of a network failure.
- **The driver writes Hrana itself**, as JSON structs in `hrana.rs`. The protocol is small and versioned (`/v3`).

## Consequences

- A fix to a rebuild or a catalog query reaches both engines, and the integration suites of both run it.
- `sqlite-dialect` depends on `core` alone, so it links no SQLite.
- The next engine over HTTP starts from `tablepro_net::http`.

## Alternatives considered

- **One driver for files and servers**: their connections, stops and transactions share nothing.
- **The `libsql` crate**: as above.
- **A copy of the SQL**: SQLite's table rebuild is long, and two copies would drift.
