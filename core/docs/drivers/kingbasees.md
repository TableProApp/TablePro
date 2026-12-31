# KingbaseES

Driver id `kingbasees`, in the PostgreSQL crate `core/crates/drivers/postgres`. KingbaseES speaks the PostgreSQL wire protocol and reads the same system catalog, so it runs on the same tokio-postgres stack and the same `PgConnection`, `PgDialect` and `CatalogRelease` as [PostgreSQL](postgresql.md). It is a saved connection type of its own, `KingbaseDriver`, because a person picks it by name and it ships on another port. The contract both implement is in [adding-drivers.md](../adding-drivers.md).

Everything on the [PostgreSQL page](postgresql.md) applies here: connections, local socket, TLS, workspace calls, stops and timeouts, error codes, read-only, writes, editor sessions and the row limit. This page records only what differs.

## Connecting

- A new connection starts on port 54321, where KingbaseES listens.
- `server_info` reads `version()` at connect. KingbaseES puts the PostgreSQL release it is built on in `server_version` and its own build string in `version()`, such as `KingbaseES V008R006C008B0014 on x86_64-pc-linux-gnu, ...`. `ServerProduct` tells it apart from PostgreSQL from then on. The connection carries the name `KingbaseES` and the build string as its release, over the PostgreSQL major and minor that every catalog read and version gate is written against.

## Compatibility modes

A KingbaseES cluster is initialized in one of two modes, PostgreSQL or Oracle, fixed for the life of the cluster and reported by `current_setting('database_mode', true)`. In PostgreSQL mode the server behaves as this driver expects. Oracle mode changes the lexer (alternative quoting, PL/SQL blocks, `/` terminators, `$` and `#` in identifiers) and reads `''` as NULL in some catalog expressions, as the macOS driver handles. The core driver does not yet detect the mode or adjust the grammar and catalog reads for Oracle mode; see the gaps below.

## Differences from PostgreSQL

| | PostgreSQL | KingbaseES |
|---|---|---|
| Default port | 5432 | 54321 |
| Product and version | PostgreSQL, from `server_version` | KingbaseES, with the build string from `version()` over the PostgreSQL release it is built on |
| Compatibility modes | one | PostgreSQL or Oracle, fixed at cluster init |

Row changes, schema changes, commit resolution (`pg_xact_status`/`txid_status`), read-only transactions, stops and the editor session all work as they do on PostgreSQL in PostgreSQL mode.

## Gaps

- The compatibility mode is not read at connect, so an Oracle-mode server is treated as PostgreSQL. Oracle-mode lexing needs a new `SqlGrammar` variant in `tablepro-core`, and some catalog expressions need the `'' IS NULL` handling. Both are follow-ups outside this crate.
- The driver has not been measured against a real KingbaseES server. The local-socket file prefix and default directories are taken from PostgreSQL and are unverified.
- The integration and conformance suites do not yet run against a KingbaseES container.
