# PostgreSQL

Driver id `postgres`, crate `core/crates/drivers/postgres`. It runs on tokio-postgres 0.7.18 with postgres-types and postgres-protocol, deadpool-postgres 0.14.2 for the pool and tokio-postgres-rustls 0.14 for TLS, all from crates.io ([Linux ADR 0016](../../../linux/docs/decisions/0016-driver-contract-v2.md)). The integration suite runs against PostgreSQL 17 and CockroachDB 26.4, and CI runs it again on PostgreSQL 14, 15 and 18 and CockroachDB 25.4; every catalogue read and a row save are also checked on 10 to 13, and a server before 10 is refused when it connects (`UnsupportedFeature::MinimumVersion`) ([supported servers](../../../linux/README.md#supported-servers)). A catalogue read writes a column a later release added as a placeholder that `CatalogRelease` renders for the server it runs on. What CockroachDB does its own way is [a section of its own](#cockroachdb); the rest of this page is PostgreSQL. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

## Connections

| Connection | Used for | Opened |
|---|---|---|
| Workspace pool, 4 connections (`WORKSPACE_POOL_MAX_SIZE`) | The sidebar, the grid, counts, saves | The first at connect, the rest on demand |
| One connection per call | `stream_read` (exports), and `probe` when every pool slot is busy | For that call, closed after it |
| One connection per editor tab | `EditorSession` | When the tab first runs SQL |
| One stream per stop | The cancel request | For that request |

Every connection logs in with `Config::connect_raw` over a stream from the transport, so a direct route, an SSH forward and a local socket behave the same. The startup message carries the user, the database and `application_name = TablePro`, plus the `client_encoding = UTF8` that tokio-postgres always adds. The password goes in the authentication exchange, with channel binding set to prefer. The login runs under the 15 s login timeout. Startup options are never used: a transaction pooler refuses parameters it does not track.

## Local socket

A host that is an absolute path is the folder of a server on this computer, as libpq reads one: the transport opens `<folder>/.s.PGSQL.<port>` (`NetworkOption::LocalSocket`, Unix only). Peer and trust logins work there, since the server then asks for no password. The server answers an SSLRequest on a socket with `N`, so a socket takes no TLS (`ConfigError::TlsOverLocalSocket`) and no SSH tunnel (`ConfigError::LocalSocketOverSsh`). The connect dialog starts on the first of `/run/postgresql`, `/var/run/postgresql` and `/tmp` that holds the port's socket.

## TLS

- A new connection starts on `Prefer`, as libpq's `sslmode=prefer` does ([core ADR 0014](../decisions/0014-tls-mode-of-a-new-connection.md)).
- `Disable` sends no SSLRequest. `Prefer` sends it, goes on in plaintext when the server answers `N`, and checks no certificate (tokio-postgres's `SslMode::Prefer`). Unlike libpq, it does not retry in plaintext after a handshake that fails. `Require` and `VerifyFull` both send it and refuse to continue in plaintext; they differ only in the certificate check.
- `VerifyFull` trusts the system store plus the connection's CA file ([Trust](../../ARCHITECTURE.md#trust)), and checks the name from `NetworkTarget::tls_server_name()`.
- A client certificate is offered when one is set, for `cert` authentication in `pg_hba.conf`.
- Under `Require` or `VerifyFull`, a server that answers the SSLRequest with `N` is reported as `ServerRefusedTls`, never as a certificate problem: the TLS connector records whether the handshake started.
- SCRAM channel binding (`tls-server-end-point`) is preferred, never required. It is used when the server's certificate is signed with RSA (SHA-1 to SHA-512) or ECDSA with SHA-256 or SHA-384. With any other signature, such as Ed25519 or ECDSA with SHA-512, tokio-postgres-rustls has no hash to bind with, and the login goes ahead without binding.

## Workspace calls

Each read is one pipelined flight on a pool connection: the transaction, the work and the COMMIT go out together and the answers come back in one round trip.

```sql
START TRANSACTION READ ONLY; SET LOCAL statement_timeout = <ms>; SET LOCAL lock_timeout = 10000
-- the call's statement
COMMIT
```

- Reads always run in a `READ ONLY` transaction, also on a read-write connection.
- `statement_timeout` is the nearer of the call's deadline and the workspace's 60 s. `lock_timeout` is 10 s, so a blocked edit reports the lock instead of a generic timeout.
- `SET LOCAL` ends with the transaction, so nothing is left on a server connection a pooler shares.
- A catalog read's transaction also runs `SELECT pg_catalog.set_config('search_path', ..., true)`, which puts `pg_catalog` ahead of the session's own search_path until the COMMIT. The default schema is captured before the path changes. A table name resolves to its OID on the session's original path in the same transaction, before metadata reads use the protected path. Empty paths remain valid. Every function is written `pg_catalog.<name>`, and every operator compares two values of one built-in type, cast where they differ (`attrelid = $1::text::regclass::oid`), or is written `OPERATOR(pg_catalog.<op>)`. A lookalike another user creates on the path can then only tie with the built-in, and `pg_catalog` wins the tie even when the session's path names it after another schema. `bare_calls` in `metadata/mod.rs` checks every catalog statement for an unqualified call. Grid reads and counts keep the session's path, as the user's own SQL does.
- The sidebar lists functions, procedures, sequences and user triggers in their schema's section, a trigger with the table it fires on beside it. Two triggers of one name on different tables are both kept, and a partition's clone of its parent's trigger is left out: `tgparentid` is set on it from 13 on, and before 13 it is internal. A definition comes from `pg_get_functiondef` (every overload), `pg_get_triggerdef` without pretty printing, which names the table with its schema, or for a sequence a `CREATE SEQUENCE` built from `pg_sequences` with every clause the statement takes: `UNLOGGED` or `TEMPORARY` from `relpersistence`, and `OWNED BY` the column a `pg_depend` row of type `a` names. An identity column's sequence (type `i`) is made with its table, so its text does not open in the editor.
- Generated SQL runs on the unnamed statement (`query_typed_raw`, `execute_typed`) with typed parameters. Nothing is prepared under a name.
- A connection whose flight did not end with an acknowledged COMMIT or ROLLBACK is taken out of the pool, because deadpool's recycle check (`RecyclingMethod::Verified`) passes inside a half-finished transaction.
- A read that returns no rows still has its columns: the statement runs once more as a subquery right-joined to one row on a false condition, in a read-only transaction of its own.
- A column of a type tokio-postgres does not know (an enum, `citext`, a domain) would make it prepare a type lookup under a name. Pages project such columns as text, so a read never does.
- chrono ends at 262143 AD, and the server keeps dates to 5874897 AD and timestamps to 294276 AD. A value past chrono's end reads as the text the server would print for it, so the cell shows it rather than saying it cannot. A cell edit or a CSV import takes such text back, and it binds as text cast to the column's type.
- An array is written as the server's own text, `{a,"b,c",NULL}`, and binds as text cast to the column's type (`codec/array_text.rs`). An array whose first index is not 1, and an `int2vector` or `oidvector`, reads as the text the server prints for it.
- An edited array goes to the server as it was typed. The app only checks that the text is one whole array, and refuses an element the server would round (`numeric(5,2)[]`, `timestamp(0)[]`). The cast names the array type without a length, and for a domain over an array the array under it: a cast to a type with a length cuts `varchar(3)[]` text without an error, where the assignment to the column refuses it.
- A `"char"` reads as the server prints it from release 15 on: nothing for a zero byte, `\351` for one past ASCII. Releases up to 14 read `\351` back as a backslash, so such a byte is written as a number cast to `"char"`.
- `citext` is a text column that binds with a cast to its own type. A cast to `text`, which LIKE needs on types such as `hstore` and ranges, would make it compare case.

`probe` takes a pool slot without waiting; when every slot is busy it opens a connection of its own and runs `SELECT 1`. `stream_read` opens a connection of its own, runs `START TRANSACTION READ ONLY` with no statement timeout, and refuses user SQL that would end that transaction (transaction control, `CALL`, `DO`) before sending anything. User SQL is first parsed with the extended protocol, whose Parse refuses a text that holds more than one statement, and then runs as a simple query, which splits text with the same parser and keeps every value as the server's text, so nothing can follow the read inside its transaction. The Parse prepares under a name, which is safe because the connection is the call's own.

## Stops and timeouts

A stop is PostgreSQL's cancel request (`CancelToken::cancel_query_raw`) over a new stream from the transport, so it goes through the SSH forward too. It names the backend, not the statement: `StopDelivery::OutOfBand(StopScope::Connection)`. The connection it chases goes back to the pool only when the server answered with SQLSTATE 57014 and the cancel request itself finished; otherwise the connection is closed, because a late cancel request would stop the next caller's statement.

| Server answer | Reported as |
|---|---|
| 57014 after our cancel request | `Cancelled`, or `Timeout { server_cancelled: true }` when the deadline asked for it |
| 57014 that no cancel request of ours caused, once the call's statement bound has passed | `Timeout { phase: Statement, server_cancelled: true }` |
| 55P03 | `Timeout { phase: LockWait }` |
| 25006 | `ReadOnly(ServerRejected)` |
| 28P01 | `Auth` |
| 28000, as when pg_hba.conf has no entry for the login | `LoginRefused` |
| 53300 | `Busy(NoFreeConnection)` |
| 57P01, 57P02, 57P03 | `ConnectionLost` |

The server translates its message through `lc_messages`, so the driver tells its own statement timeout from another session's cancel by the time that passed, not by the text.

A call that timed out or lost its connection is checked before the link is declared lost, as [adding-drivers.md](../adding-drivers.md#deciding-that-the-link-is-lost) describes, with the cancel request as the stop.

## Read-only

`ReadOnlyEnforcement::SessionDefault`. Read-only is a property of each transaction the driver opens, never a session setting:

- Workspace reads run in `READ ONLY` transactions, and saves are refused before anything is sent (`ReadOnly(ClientGuard)`).
- In the editor, a statement run outside a transaction is wrapped in `START TRANSACTION READ ONLY` and `COMMIT`. After the user's own `BEGIN`, the driver sends `SET TRANSACTION READ ONLY`.
- A statement that cannot run inside a transaction block, such as `VACUUM`, fails inside the wrapper with 25001 and is reported as refused by read-only mode. `PREPARE TRANSACTION`, `COMMIT PREPARED` and `ROLLBACK PREPARED` are refused before sending.
- A statement that makes a transaction or the session read-write is refused before sending: `SET TRANSACTION READ WRITE`, `BEGIN READ WRITE`, `SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE`, and any `SET` or `RESET` of `transaction_read_only` or `default_transaction_read_only` (`tablepro_core::sql_syntax::turns_read_write`). Before its first query a transaction can still be made writable, so the `SET TRANSACTION READ ONLY` after the user's `BEGIN` alone does not hold it. An isolation level still runs.
- A session default turned off another way, such as `set_config`, does not escape, because each transaction is opened read-only explicitly, and a function cannot make a transaction writable once a query has run in it.

## Writes

`WriteAtomicity::Transactional` for row and schema changes. A save is one transaction:

1. `START TRANSACTION READ WRITE` with `SET LOCAL lock_timeout` of 10 s and `SET LOCAL statement_timeout` of 60 s for row changes, 0 (none) for schema changes. A schema change stays bounded by the call's deadline and cancel.
2. Each step: its probe, if any; then the statement with `execute_typed`; then the affected-row check.
3. The transaction id, `pg_current_xact_id()` (or `txid_current()` before PostgreSQL 13), read before COMMIT.
4. `COMMIT`.

A database change (`WriteKind::DatabaseChanges`) runs outside any transaction, because CREATE and DROP DATABASE refuse one. It is `StatementByStatement`: each statement goes out alone as a simple query, with no parameters, row guards or `SET LOCAL` bounds, and the call's deadline and cancel still stop it.

A COMMIT the server answers with an error (a deferred constraint, a serialization failure) rolled back. A COMMIT that gets no answer is `CommitOutcomeUnknown` with `CommitToken::PostgresXid`, and `resolve_commit` asks `pg_xact_status` (or `txid_status`):

| Status | `CommitResolution` |
|---|---|
| `committed` | `Applied` |
| `aborted` | `NotApplied` |
| `in progress` | `StillRunning` |
| NULL, the record aged out of the commit log | `Unresolvable` |

PostgreSQL cannot suspend foreign keys, so a batch that asks for it is refused before anything is sent.

### Row identity

The grid names a row by, in order: the primary key; a valid unique index with no predicate and no expressions over `NOT NULL` columns; or, for a table or a materialised view with neither, the row's physical address. The address is `ctid` with `xmin`, plus `tableoid` for a partitioned table, where a `ctid` is unique only within one partition. `xmin` is bound as `$n::xid`: after `VACUUM` a freed `ctid` can hold a new row, and `xmin` makes a save against the old row match nothing instead of the new one. Anything else is read-only in the grid.

## Editor sessions

An editor tab runs SQL the way psql does:

- The script is split on the client with the PostgreSQL grammar and sent one statement per message, stopping at the first failure. When a statement changes `standard_conforming_strings`, the rest of the script is split again with the new rule.
- No session-level `SET` is ever sent. The run's deadline and the session's statement timeout are enforced with cancel requests, and nothing new goes to the server until an outstanding cancel request has finished. A statement that has not ended by the end of the cancel grace ends the session.
- Notices (`RAISE NOTICE`, warnings) arrive as `ResultEvent::Notice` with the statement that raised them, those of the cursor's `DECLARE` and its closing `COMMIT` or `RELEASE` included. Those of the driver's own statements, such as its `BEGIN`, `ROLLBACK` and the transaction probe, are dropped. A run keeps 10,000; past that the connection drops the rest and the run sends `NoticeLimitReached` once.
- `COPY FROM STDIN` and `COPY TO STDOUT` are refused with `Unsupported`.
- `copy_in` runs an imported `COPY ... FROM STDIN` with its rows through tokio-postgres's copy-in, in the session's transaction, or in one of its own when none is open so a transaction pooler keeps the prepared statement and its Bind on one server connection. A read-only session starts its own transaction READ ONLY, so the server refuses the COPY. A COPY the server refuses before the copy starts fails like any statement; the driver relies on the patched tokio-postgres for that (`core/docs/decisions/0024-copy-rows-through-copy-in.md`).
- Result columns are text: the simple protocol gives a column no type, so every value arrives as `Value::Text`. Typed columns wait on rust-postgres #1358.

### The row limit

A statement that returns rows (`SELECT`, `VALUES`, `TABLE`, `WITH`, or one that opens with a parenthesis) is read through a cursor, so a result larger than the limit stops on the server:

```sql
BEGIN                                -- or START TRANSACTION READ ONLY, or SAVEPOINT tablepro_cursor_savepoint in the user's transaction
DECLARE tablepro_cursor NO SCROLL CURSOR FOR
<the statement>
FETCH FORWARD <limit + 1> FROM tablepro_cursor
CLOSE tablepro_cursor
COMMIT                               -- or RELEASE SAVEPOINT tablepro_cursor_savepoint
```

- One row past the limit tells a full result from a cut one. A cut result has `total_rows: None` and `Truncation::ServerStopped`: the server ran the statement only as far as the fetch needed, so a function it calls per row, such as `SELECT archive_order(id) FROM orders`, ran for the rows fetched, the one past the limit included, and the driver's `COMMIT` keeps what they did. A plan that reads every row before it returns one, such as a sort on the function's result, ran the function for every row. The result says so rather than read the rest: `MOVE FORWARD ALL` would run the whole statement for every plain `SELECT` too, which is what the limit is there to avoid.
- This is how PostgreSQL runs a statement under a row limit. A cursor is a portal ([DECLARE](https://www.postgresql.org/docs/current/sql-declare.html), Notes). An Execute with a row count runs a portal only that far and suspends it, and the Sync after it commits the implicit transaction when nothing failed ([protocol](https://www.postgresql.org/docs/current/protocol-flow.html), Extended Query). libpq offers no other stop: a cancel request ends the statement with an error and rolls its implicit transaction back, rows already shown included, and otherwise every row is read ([libpq](https://www.postgresql.org/docs/current/libpq-async.html)). The Linux result summary and the Windows status line both say the server stopped the statement, a set the byte limit also cut included.
- Each step goes as its own message, so a trailing `--` comment in the statement cannot swallow the `FETCH`.
- A `DECLARE` the server refuses because the statement cannot be a cursor (a data-modifying `WITH`: 0A000; `SELECT INTO`: 42601) is rolled back to the savepoint or out of the driver's transaction, and the statement runs again as a plain statement. Inside the user's transaction any other failure aborts their transaction, as it would without the limit.
- Error positions are corrected for the `DECLARE` prefix, so they count from the start of the user's statement.
- A cursor plans for its first rows (`cursor_tuple_fraction`, 0.1 by default) and never uses a parallel plan, so a statement can run with a different plan than in psql.

### Transaction state

tokio-postgres drops the transaction status the server sends with every ReadyForQuery, so the driver follows it from what each statement was and whether it succeeded, under PostgreSQL's own rules. Where the rules leave it open (`CALL` and `DO`, which can commit inside, `COMMIT AND CHAIN`, a failed `COMMIT`, and after any stop) it asks the server:

```sql
SAVEPOINT tablepro_probe          -- succeeds inside a transaction, then RELEASE SAVEPOINT tablepro_probe
                                  -- 25P01 outside a transaction, 25P02 in an aborted one
```

Outside a transaction this probe fails by design, and the server logs it as an ERROR line (25P01). `RunSummary::transaction_state` is never `Unknown` on PostgreSQL.

## Connection poolers

The driver works behind PgBouncer in transaction pooling with `max_prepared_statements = 0`: it prepares nothing under a name and sets nothing on the session. The integration suite runs against `edoburu/pgbouncer` in all three modes (`tests/integration/pgbouncer.rs`).

| PgBouncer `pool_mode` | Workspace | Editor |
|---|---|---|
| `session` | Works | Works, including the user's own `SET`, temporary tables and prepared statements across runs |
| `transaction` | Works | Each statement and each transaction works. A `SET`, a temporary table or a `PREPARE` lasts only until the user's transaction ends: the next statement may reach another server connection, and a session-level `SET` stays behind for whoever gets that one next. Use session pooling for those. |
| `statement` | Unsupported: reads and saves run in transaction blocks, which the pooler refuses, and a save fails with the pooler's message | Unsupported: the cursor flight is a transaction block |

Cancel requests go to the pooler like any other connection, and PgBouncer forwards them to the server connection the client is using.

CockroachDB behind PgBouncer works the same way with `transaction` pooling, which `CockroachPoolerFixture` tests.

## CockroachDB

CockroachDB speaks the same protocol and comes in under the PostgreSQL driver id. `server_info` reads `version()` at connect, and `ServerProduct` tells the two apart from then on. The connection carries CockroachDB's own name and version. `server_version_num` is not used for it: 25.4 says 130000 and 26.4 says 180000, while both have the catalog that `CatalogRelease::COCKROACH` names.

| | PostgreSQL | CockroachDB |
|---|---|---|
| Row changes | One transaction with a transaction id | One transaction, with no id to ask about |
| Schema changes | One transaction | `StatementByStatement` |
| A lost COMMIT answer | `resolve_commit` asks | Stays `CommitOutcomeUnknown` |
| Row estimate | `reltuples` | The newest full `SHOW STATISTICS`, which `ANALYZE` refreshes |
| Statement that makes a table, an index or a trigger | Built from the catalog, `pg_get_indexdef`, `pg_get_triggerdef` | `SHOW CREATE` |
| Table sizes, server status | Read | Not offered: the catalog has no such figures |
| Server sessions | `pg_stat_activity`, `pg_cancel_backend`, `pg_terminate_backend` | `crdb_internal.cluster_sessions`, `CANCEL QUERY`, `CANCEL SESSION`. No lock waits and no uptime |
| Maintenance | VACUUM, ANALYZE, REINDEX, CLUSTER | ANALYZE of one table |
| SQL dump | Written and run | Run only: the dump's catalog reads need XML functions |

**Schema changes.** `autocommit_before_ddl` is on by default: the server commits the open transaction before a schema change, and the change then stands whatever happens to the rest. Turning the setting off does not help. Tables are `schema_locked` by default in 26.4, and inside a transaction the server refuses most changes to one (57000). Schema changes also run after the COMMIT, which can keep one and drop another. So `DdlDialect::ddl_writes` answers `StatementByStatement`, and a plan that fails says which statements were kept. A new type and a new primary key each go in a statement of their own, since the server combines neither with another change.

**Outcomes nobody knows.** Three answers are reported as unknown, never as rolled back: 40003 (the server cannot say), XXA00 (the rows are in, a schema change is not) and, for a schema change, 57014. The statement only waits for a job. A `statement_timeout` on the login's role, or a cancel from the server's console, ends the wait, and the job goes on in the background. The driver sets no timeout of its own there and leaves the role's in place, since `SET LOCAL` needs a transaction.

**Read-only.** READ ONLY alone does not hold a transaction. A schema change sent in it commits it and runs in one of its own, and `set_config('transaction_read_only', 'off', true)` makes it writable at any time. So the driver also turns `autocommit_before_ddl` off for each read-only transaction it opens, and sets both again before each statement in the user's own transaction (`read_only.rs`). Everything is `SET LOCAL`, so a pooler can hand the connection on.

**Stops.** A cursor's query runs in a session of its own, and a cancel request does not reach it while the DECLARE waits for the first row. A stop therefore also runs `CANCEL QUERIES`, from a connection of its own. It names the query by the node and the goroutine it shares with the session that declared the cursor. The client address would not do: every session on a Unix socket has the same one. The session's id is read in the message that opens the cursor's transaction (`CursorSession`), because a pooler can give the next one another session.

**Transaction state.** `SAVEPOINT` succeeds outside a transaction with only a warning, so the probe is `SHOW TRANSACTION STATUS`, which answers in an aborted transaction too. It also runs after any statement in the user's transaction that returns no rows and is not a row change, because a schema change ends that transaction.
