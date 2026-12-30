# Snowflake

Driver id `snowflake`, crate `core/crates/drivers/snowflake`. It speaks the Snowflake SQL API v2 over HTTP, on the hyper client libSQL and ClickHouse use too (`tablepro_net::http`), so every request goes through the target's transport. There is no maintained Rust client that meets the supply-chain and transport rules, so the wire is hand-rolled from the public API. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

This is a first pass. What it does not do yet is in [What is not done yet](#what-is-not-done-yet).

The default port is 443; the service answers only over TLS. The host is the account URL, `<account>.snowflakecomputing.com`. The Database field names the database each statement runs in; the warehouse, schema and role are the login's own defaults until the connection form carries them.

## Signing in

The password is a bearer token: an OAuth access token or a programmatic access token (PAT). It is sent as `Authorization: Bearer` with `X-Snowflake-Authorization-Token-Type: OAUTH`, which covers both. The user name names nothing to the REST API. The connect reads `CURRENT_VERSION()`, so a refused token fails there as `Auth`.

Keypair-JWT, the auth most Snowflake accounts use, is not built yet.

## Statements

Each statement is a `POST /api/v2/statements` of its own, in autocommit. The body names the SQL, the database and a server-side timeout in whole seconds.

- A short statement answers `200` with its result inline.
- A long one answers `202` with a handle; the driver polls `GET /api/v2/statements/{handle}` once a second until it is `200`.
- A large result comes in partitions. Partition 0 is in the first answer; the driver fetches the rest with `GET /api/v2/statements/{handle}?partition=N`, up to the row limit.

## Reads

A page, a count or a catalog read runs one statement and keeps its rows. Reading one row past the limit is how a cut result is known. The catalog reads come from `INFORMATION_SCHEMA` in the connection's database: `SCHEMATA` for schemas, `TABLES` for objects and estimates, `COLUMNS` for columns.

Every cell arrives as JSON text, read by the logical type the result-set metadata names: `FIXED` scale 0 that fits is an integer, `REAL` a float, `BOOLEAN` a bool, `BINARY` the bytes of its hex, everything else text. A number too wide or scaled keeps its exact text rather than rounding.

Snowflake enforces no keys, indexes or foreign keys, so those lists are empty and a row has no engine address (`RowIdentity::Unordered`). The table estimate is `ROW_COUNT` from `INFORMATION_SCHEMA.TABLES`, reported as approximate.

## Saves

`WriteAtomicity::StatementByStatement`: the REST API has no transaction to wrap a save in. Every probe runs first, so a row that moved stops the save before any statement is sent. Each statement then runs in its own autocommit request, in order. A statement the server refused ran nothing and is reported rolled back; one in flight when a stop or a lost link came leaves the save's outcome unknown.

The dialect reports `exact_row_counts: false`, so a save proves each change with a `SELECT COUNT` probe rather than trusting the affected count, since Snowflake's count is not proof the row the person saw is the row that is there.

There is no commit to resolve later (`CommitResolutionSupport::Unavailable`).

## Read-only

`ReadOnlyEnforcement::ClientGuard`. The REST API has no read-only session to set, so a read-only connection's editor refuses anything but a single plain read, checked by the shared statement classifier.

## Stops and timeouts

`statement_stop: Server`. Dropping the request stops the client reading; the run loop also posts `POST /api/v2/statements/{handle}/cancel` so the server stops the statement too. A stop is noticed between polls, so a statement already in a single request runs until that request returns.

The workspace statement timeout is a deadline the driver keeps, and goes to the server as the request timeout as well. A call that times out is followed by a `SELECT 1`: if the server answers, the error stands; if not, the link is lost.

## Editor sessions

- One statement at a time, up to the first that fails. A script of several statements is not split yet; the first pass runs one.
- Each run is an independent autocommit request, so the session holds no server state between runs and the transaction state is always idle.
- Past the row limit the result is cut and `RowLimitReached` is sent.

## TLS

`Require` and `VerifyFull` on rustls with aws-lc-rs, with a CA file. A new connection starts on `VerifyFull`. There is no client-certificate auth.

## What is not done yet

- Keypair-JWT auth (needs RSA signing and a public-key fingerprint).
- Warehouse, role and schema fields in the connection form (needs `NetworkOptions` variants in core).
- A Snowflake grammar: the editor lexes and highlights as PostgreSQL until a `SqlGrammar::Snowflake` variant is added in core.
- Structure changes (`DdlDialect`), object definitions and SQL dumps.
- Unbounded `stream_read` for exports, which has to walk every partition.
- Multi-statement editor scripts (`MULTI_STATEMENT_COUNT`).
- The integration and conformance suites, and the Docker test group.
