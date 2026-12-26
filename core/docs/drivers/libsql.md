# libSQL

Driver id `libsql`, crate `core/crates/drivers/libsql`. It speaks Hrana 3 over HTTP, the protocol of the libSQL server (`sqld`) and of Turso, on the hyper client ClickHouse uses too (`tablepro_net::http`). The integration suite runs against libSQL server 0.24.33. Turso's hosted service takes the same requests and was not tested. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

The server runs SQLite, so its catalog reads, its DDL and its dump are SQLite's, shared with the [SQLite driver](sqlite.md) in `core/crates/sqlite-dialect`. A local file is the SQLite driver's, and a replica that syncs into a file is not supported.

The default port is 443. A server started on its own listens on 8080 without TLS, which is the port a `libsql://…?tls=0` URL gets. A server holds one database, picked by its host name, so the Database field is ignored.

## Signing in

The token goes in the password with an empty user name, and is sent as `Authorization: Bearer`. With a user name, the driver sends `Authorization: Basic`, which `sqld --http-auth` takes. An empty password sends no header, for a server that asks for nothing. The connect reads `sqlite_version()`, so a refused token fails there as `Auth`.

## Streams

A Hrana stream is one SQLite connection on the server. Each request is a `POST` of its own, and names its stream by the `baton` of the last answer.

| Endpoint | Used for |
|---|---|
| `/v3/pipeline` | Saves, checks, and the keep-alive. The whole answer comes at once. |
| `/v3/cursor` | Anything that returns rows a user asked for. The rows stream, one JSON line each, and the baton is in the first line. |

- The server stops a statement as soon as the HTTP connection of its request closes.
- After ten seconds without a request, the server lets go of a stream and rolls its transaction back. Hanging up on a cursor does not end the stream sooner, so until then its transaction keeps the write lock. The driver sends a `close` for each cursor it leaves early.
- A cursor on a stream that is sent text the server cannot parse takes that stream down. So the driver has the text parsed through `/v3/pipeline` first whenever the stream holds something, in a step that never runs (`check.rs`).

## Reads

A page, a count or a catalog read opens a stream and closes it with the answer. A catalog read makes several queries, and runs them in one read transaction.

Integers arrive as text and keep all 64 bits. An infinity reads as a value out of range, since JSON has no word for it, and never as NULL. The driver refuses to write one.

The server cannot send a text value that is not valid UTF-8. It hangs up in the middle of the result, and only its own log says why. SQLite takes such values, so files loaded from Latin-1 data have them. When a cursor breaks off, the driver asks the stream for its transaction state. If the stream answers, no connection was lost: the error names this cause, the rows before the value are kept, and an open transaction goes on. A statement that writes has done so by then, even one whose `RETURNING` was cut. `CAST(column AS BLOB)` reads the value.

## Saves

`WriteAtomicity::Transactional` for rows and for DDL. A save is one `BEGIN IMMEDIATE` transaction on one stream:

1. The statements go in requests of up to 500 steps or 1 MiB. Each step runs only if the one before it worked, and the first of a later request only if the transaction is still open.
2. The driver checks each guard's row count. A mismatch closes the stream, and the server rolls back.
3. `COMMIT` goes alone, once everything was checked. A stop is honoured until it is sent.

A lost link before `COMMIT` changes nothing. After it, the outcome is unknown, and the server keeps no record to ask (`CommitResolutionSupport::Unavailable`).

A structure change SQLite has no `ALTER TABLE` for rebuilds the table, as on the SQLite driver. The rebuild runs with `foreign_keys` off on its own stream, and checks the keys before it commits.

The server gives a write lock that has been held for five seconds to another writer that waits for it (`TRANSACTION_TIMEOUT`), and rolls the holder back. The next statement of the save or the tab was written for that transaction, so it goes with a condition that the transaction is open. It is reported as failed and never runs on its own.

## Read-only

`ReadOnlyEnforcement::ClientGuard`. The server has no read-only connection: it takes `BEGIN READONLY` and then writes anyway, and refuses `PRAGMA query_only`. So each statement a user wrote is described by the server before it runs, and one the server does not call read-only is refused.

## Stops and timeouts

`InBand`: the driver closes the request's HTTP connection, and the server stops the statement. The driver then closes the stream, which rolls back its transaction and frees the lock. The summary of an editor run says so.

A statement that reached its timeout is followed by a `SELECT 1`. If the server answers, the session goes on; if not, the link is lost.

## Editor sessions

- One statement at a time, up to the first that fails.
- A tab keeps its stream while it holds an open transaction or a `PRAGMA` it set, and asks for its transaction state every four seconds so the server keeps it too. Without either, each run gets a new stream.
- When that question gets no answer, the session is lost. A run that was waiting for it fails and sends nothing, since its statement was written for the transaction that is gone.
- The driver learns the transaction state from a second step that runs only in autocommit mode.
- Past the row limit the driver stops reading, which stops the statement. When the stream holds a transaction, or the statement may write, it reads to the end instead.
- A result's cells are read-only: Hrana does not say which table a column comes from.

## What the server refuses

`ANALYZE`, `VACUUM`, `ATTACH`, temporary tables and most `PRAGMA`s that change something. `SqliteDialect::libsql_server` leaves the first two out of the maintenance menu. `PRAGMA foreign_keys` works, for the stream that sets it.

## TLS

`Require` and `VerifyFull` on rustls, with a CA file and a client certificate. A new connection starts on `VerifyFull` on port 443 and on `Disable` on any other. With TLS off, a server that drops the connection is asked for a TLS handshake, and `ServerRequiresTls` is reported when it completes one. That handshake sends no token.
