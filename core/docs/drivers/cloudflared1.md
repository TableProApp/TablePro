# Cloudflare D1

Driver id `cloudflared1`, crate `core/crates/drivers/cloudflared1`. D1 is SQLite behind the Cloudflare REST API, reached on the hyper client the libSQL and ClickHouse drivers use too (`tablepro_net::http`). The contract it implements is in [adding-drivers.md](../adding-drivers.md).

The server runs SQLite, so its catalog reads, its DDL and its dump are SQLite's, shared with the [SQLite](sqlite.md) and [libSQL](libsql.md) drivers in `core/crates/sqlite-dialect`. The dialect is `SqliteDialect::d1`, which refuses `VACUUM`, `ANALYZE`, `ATTACH` and table rebuilds.

## Connecting

There is no local D1 server: a connection names a database on Cloudflare.

| Field | Holds |
|---|---|
| Host | `api.cloudflare.com`, or a gateway that forwards to it |
| User name | the Cloudflare account id |
| Password | a Cloudflare API token with D1 edit rights, sent as `Authorization: Bearer` |
| Database | the D1 database id, a UUID. D1 refuses its name, and the error then carries a hint |

Each call is one `POST` to `/client/v4/accounts/<account>/d1/database/<database>/raw`, with one statement and its `?` parameters. `/raw` gives columns and rows as arrays, which keeps the column order and tells apart two columns of one name. The connect sends `SELECT 1`, so a refused token fails there as `Auth`.

## No session between requests

D1 keeps nothing between two requests: no transaction, no baton, no cursor, no temporary table, no `PRAGMA` that lasts. This shapes the whole driver.

- A catalog read makes several queries, each its own request, so they are not one snapshot: a schema change between two of them can be seen by the later one.
- D1 keeps tables named `_cf_...` among the user's and refuses a whole statement that asks for their columns, keys or rows, so every catalog read leaves them out. It also refuses `sqlite_version()` and `pragma_database_list`, so the app shows no version and knows `main` only. `wrangler d1 execute --local` runs the same engine and refuses the same.
- An export reads a whole result set in one answer, bounded by D1's own response cap. There is no cursor to page a large table (see Limits).

## Values

A value travels as one of JSON's own kinds: a number for an integer or a real, a string for text, an array of byte numbers for a blob, null for NULL.

- JSON cannot tell an integer-valued real (`2.0`) from the integer `2`, so such a real reads back as an integer.
- D1 binds every JSON number as a real. An untyped column would store `5.0` for 5, and an integer past 2^53 would lose its low digits, so the dialect's marker for an integer is `+CAST(? AS INTEGER)`. Past 2^53 the parameter itself is the digits as text.
- D1 rounds an integer past 2^53 in an answer too. A read the app builds asks for such a one as text marked `tablepro:int64:` (`SqliteDialect::projection`), and the driver turns it back into the integer.
- SQL the user wrote goes as it is, so a whole number past 2^53 in its result can be a real or a rounded integer. It reads as unreadable rather than as a wrong number, and a notice says that D1 rounded it and that `CAST(x AS TEXT)` shows it whole.
- An infinity has no JSON number, so the driver refuses to write one. A NaN is written as NULL, as SQLite stores it.

## Saves

`WriteAtomicity::StatementByStatement` for rows and for DDL. The REST API runs one request against one implicit transaction and exposes no `BEGIN`/`COMMIT` across requests, so a save is a sequence of statements that each land on their own and nothing takes back.

1. Every probe runs first, so a row that moved stops the save before any write is sent.
2. A step's probe runs again right before its own statement once an earlier one has landed, since that write can change what the probe counts.
3. `AffectedExactly` is checked from the statement's `changes()`, which goes in the same request. The count D1 sends with a statement adds the rows its triggers and cascades changed. The statement has already run by then: a count of zero means its `WHERE` matched nothing, so nothing changed and the guard reports a clean mismatch; a count larger than expected means rows changed that cannot be put back.

A lost link leaves what already landed. D1 keeps no record to ask about a statement whose answer never arrived (`CommitResolutionSupport::Unavailable`). Foreign-key suspension is refused: the REST API cannot hold `PRAGMA foreign_keys = OFF` across the requests a table rebuild needs, so a structure change that needs a rebuild is refused.

## Read-only

`ReadOnlyEnforcement::ClientGuard`. D1 has no read-only connection and the REST API has no describe, so the driver decides from a statement's first word. The test is strict: only `SELECT`, `VALUES` and `EXPLAIN` pass, so no write slips through. A `WITH`-led read or a read `PRAGMA` is refused on a read-only connection, since either word can also lead a write.

## Stops and timeouts

`StatementStop::Abandon`. The REST API carries no cancel, so a stop drops the request and stops waiting; the server runs the statement to its own limit. An editor run past its deadline ends `TimedOut { server_cancelled: false }`: the driver cannot know the server stopped, because it did not. D1 runs one statement at a time, so anything asked of the database waits for the one the driver gave up on. The check after a timeout therefore asks the API for the account's list of databases, one a page; if the API does not answer, the link is lost.

## Editor sessions

- One statement at a time, up to the first that fails. The REST API takes no scripts, so the editor splits them.
- Each run is a request of its own. The session holds no connection, and the transaction state is always idle: a `BEGIN`/`COMMIT` a user types is refused by D1.
- A refused statement leaves the session usable, since nothing on the server held its state.
- D1 sends a whole result set in one answer, so the byte limit is applied by the driver rather than by stopping the server.
- A result's cells are read-only: `/raw` does not say which table a column comes from.

## TLS

`Require` and `VerifyFull` on rustls, with a CA file. The API is HTTPS only, so there is no cleartext mode and no default but `VerifyFull`. The token is the credential, so there is no client certificate.

## Limits

- A statement takes 100 parameters, returns 100 columns and is 100 KB of SQL at most. `insert_batch_limits` keeps an import within the first.
- A `LIKE` pattern is 50 bytes at most, its wildcards included. A longer text in a Contains, Starts with or Ends with filter is found with `instr` or `substr` on both sides lowered, which gives the same rows (`SqliteDialect::long_text_search`), except that it also finds a text after a NUL character. A pattern the user wrote is refused by D1, and the error says so.
- A statement past D1's CPU limit ends with the status 429 and the message "D1 DB exceeded its CPU time limit and was reset."
- An integer-valued real loses its form, and a large integer in SQL the user wrote is unreadable (see Values).
- A large table's export is bounded by D1's response cap, since the REST API has no cursor. Keyset paging would lift this.
- There is no local D1 server, so there is no Docker conformance fixture.
- Errors keep SQLite's message without D1's `D1_ERROR: ` or `: SQLITE_ERROR` around it, and without a typed code, until a `ServerCode` of D1's own is added.

## Live tests

The integration target reaches a real database and is ignored otherwise. It makes and drops tables named `tablepro-throwaway-...`, so give it a database of its own.

```sh
TABLEPRO_D1_ACCOUNT=... TABLEPRO_D1_DATABASE=<uuid> TABLEPRO_D1_TOKEN=... \
  cargo test -p tablepro-driver-cloudflared1 --test integration -- --ignored
```
