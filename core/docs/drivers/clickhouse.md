# ClickHouse

Driver id `clickhouse`, crate `core/crates/drivers/clickhouse`. It speaks ClickHouse's HTTP interface through the official `clickhouse` crate 0.15 with its default features off, on a hyper-util client whose connector dials through the transport and whose TLS is hyper-rustls with the driver's own rustls config. The integration suite runs against ClickHouse 26.8, and CI runs it again on 26.3 ([supported servers](../../../linux/README.md#supported-servers)). The contract it implements is in [adding-drivers.md](../adding-drivers.md).

The default port is 8123, the plain HTTP port. With TLS on, use the server's HTTPS port (8443 by default); a TLS connect to the HTTP port fails.

## Requests and connections

HTTP has no login and no long-lived session, so there is no pool of logins:

- hyper keeps idle HTTP connections for 2 s, shorter than the server's keep-alive (3 s before 23.11, 10 s after), so a reused connection is never one the server is about to close.
- Every connection is a stream from `Transport::open`. The URL names only the service, for the `Host` header and the TLS name, so an SSH forward never needs a DNS lookup of a name only the far side can resolve.
- The connect is the first request, within the connect and login timeouts together. It carries no setting and asks for `version()`, `currentDatabase()`, the login's own `readonly` and `mutations_sync`, and which of the driver's settings `system.settings` lets this login change (`readonly = 0` there). A refused password or a failed handshake shows up there.
- `probe` is one more request, `SELECT 1`, on the control client.

Three clients share that connection pool:

| Client | Used for | Settings beyond the common ones |
|---|---|---|
| Workspace | Catalogue reads, pages, counts, exports, write probes, editor sessions | `readonly=1` and `allow_ddl=0` on a read-only connection |
| Writes | The statements of a save | `wait_end_of_query=1`, and `max_execution_time=0` where the login may change it |
| Control | `KILL QUERY`, `SYSTEM FLUSH LOGS`, commit resolution | None. It is not held read-only, because a `KILL` is not a read, and it runs only SQL the driver wrote. |

Every request carries these settings, each only where the login may change it:

| Setting | Why |
|---|---|
| `output_format_decimal_trailing_zeros=1` | A Decimal keeps the scale it was stored with. |
| `date_time_output_format=simple` | A DateTime reads in its own time zone, so a save keyed on it finds its row even when a profile or session set `iso`. |
| `http_write_exception_in_output_format=0` | An error after the first rows arrives as exception text, not as one more row. |
| `output_format_json_quote_denormals=1` | NaN and infinity arrive as words instead of null. |
| `output_format_json_validate_utf8=0` | A String that is not UTF-8 arrives byte for byte. |
| `mutations_sync=1` | A save waits for its mutation, so the grid refetches what the save wrote. |
| `cancel_http_readonly_queries_on_client_close=1` | A read whose HTTP connection the app dropped stops on the server even when no `KILL` got through. |

The server refuses a whole request that changes a setting the login may not change: any setting at `readonly=1` that the profile does not mark `changeable_in_readonly` (error 164), or one a profile constraint holds `const` (452). So a request carries only the settings the connect found changeable. An unchanged value is never checked, so a setting whose server default is already the driver's value (`date_time_output_format`, `http_write_exception_in_output_format`, `output_format_json_validate_utf8` on 26.x) holds either way. Without the others:

- A Decimal is padded to its column's scale as it is read, so it reads the same as with `output_format_decimal_trailing_zeros`, except inside a Map, Tuple, Variant, Dynamic or JSON value, which keeps the server's text.
- The server writes NaN and infinity as null. In a Float column that is not Nullable, the cell reads as a value out of range, never as NULL. In a Nullable one it reads as NULL, since the server writes NULL the same way.
- A save with a mutation still carries `mutations_sync=1` when the login's own value is 0. The server then refuses the whole save (452, or 164 at `readonly=1`) before any of it runs. Without the setting, the server answers a mutation as soon as it is queued, and the save would read as done even if the mutation then failed. A login whose own value is 1 or 2 already waits, and an `INSERT` never needs to.
- A dropped read runs on until it ends or is killed; a stop still sends `KILL`.

The client names itself to the server as TablePro with the app's version (`with_product_info`).

Results stream as `JSONCompactEachRowWithNamesAndTypes`, and each cell is read by the type the server named for it. Values go to the server as typed `{pN:Type}` parameters, never spliced into the SQL. SQL the user typed goes through `query_raw`, so a `?` in it stays a `?`.

## TLS

- A new connection starts on `Disable`, as clickhouse-client does, and on `VerifyFull` while the port is 8443 or 443, which serve only HTTPS ([core ADR 0014](../decisions/0014-tls-mode-of-a-new-connection.md)).
- `VerifyFull` trusts the system store plus the connection's CA file ([Trust](../../ARCHITECTURE.md#trust)) and checks the name from `NetworkTarget::tls_server_name()`. `Require` encrypts without checking the certificate.
- With a client certificate set, the driver sends `X-ClickHouse-SSL-Certificate-Auth: on` and no password, and the server logs the user in by the certificate's common name (`ssl_certificates` in the user's configuration).
- The crate's own TLS features stay off, so there is one TLS stack.
- With TLS off, a login the server drops, as the HTTPS port drops plain HTTP, is checked with a TLS handshake of its own, which sends no credential, and is reported as `TlsFailure::ServerRequiresTls` when the server completes it.

## Read-only

`ReadOnlyEnforcement::EngineEnforced`. A read-only connection sends `readonly=1` and `allow_ddl=0` with every workspace and editor request, and the server refuses a write whatever the SQL says (error 164, or 392 for DDL). `readonly=2` is not enough: it still lets `INSERT INTO FUNCTION file(...)` write a file on the server (measured on 26.8). Under `readonly=1` a `SET`, a `SETTINGS` clause or a temporary table is refused too; the settings the driver sends with a request still apply. A read of user SQL, such as an MCP read or an export of a query, carries `readonly=1` on any connection; the app's own reads carry `readonly=2`. A login whose profile sets `readonly=2` refuses any change of it, so such a login keeps its own level and no `readonly` is sent. A login at 1 gets `readonly=1` anyway: the server takes an unchanged value as no change, and the value puts back a session that ran `SET readonly = 0`, which a profile marking `readonly` `changeable_in_readonly` allows. It gets no `allow_ddl`, a change that level refuses and whose DDL `readonly=1` refuses already. A `SETTINGS readonly = 0` clause in user SQL is outside the driver's reach on such a profile. Saves on a read-only connection are refused before anything is sent.

## Stops and timeouts

A read carries `max_execution_time` (the nearer of the call's deadline and the workspace's 60 s, in whole seconds rounded up) with `timeout_overflow_mode=throw`, so the server stops it on time on its own (error 159). A login that may not change both gets neither, since a bound with a profile's `timeout_overflow_mode=break` would end a read early with partial rows; the workspace's bound then becomes the call's deadline, which stops the read with a `KILL`.

A stop is `KILL QUERY WHERE query_id = ? ASYNC` on the control client. Each query the driver sends carries a query id of its own, and the id is bound by the client, never written into the SQL. The `KILL` names that one query, so a late one cannot hit the next: `StopDelivery::OutOfBand(StopScope::Statement)`. The server answers the stopped query with error 394, which reads as `Cancelled`, or as `Timeout { server_cancelled: true }` when the deadline asked for it.

| Server answer | Reported as |
|---|---|
| 394 after our `KILL` | `Cancelled` |
| 159 | `Timeout { phase: Statement, server_cancelled: true }` |
| 164, 392 | `ReadOnly(ServerRejected)` |
| 192, 193, 194, 516; 497 on the first request | `Auth` |
| 202, 203 | `Busy(NoFreeConnection)` |
| 373 on an editor run | `EditorSessionBusy` |
| 372 on an editor run | `ConnectionLost`: the server let the session expire |

## Writes

ClickHouse has no transactions: `WriteAtomicity::StatementByStatement` for row and schema changes. A row change is an `INSERT` or a mutation (`ALTER TABLE ... UPDATE` or `DELETE`), and a mutation is neither atomic nor reversible.

1. Every probe runs first, so a row that moved stops the save before any mutation is sent.
2. Then each statement runs to its end on the writes client, under a query id of its own. `mutations_sync=1` makes it wait for the mutation, and `max_execution_time=0` means no server-side limit, because a mutation the server stops waiting for keeps running anyway.
3. A statement in flight is never killed: a `KILL` would not undo what the mutation already changed, only hide it. A stop is honoured between statements.

The grid names a ClickHouse row by its sorting key (`RowIdentity::SortingKey`), which may match several rows. So a save proves its row with a probe before the mutation, and a batch with an exact affected-row guard is refused with `GuardUnsupported`: a mutation reports no row count. An `INSERT` reports its written rows; a mutation reports none, which is "not known", not zero. A table with no sorting key is read-only in the grid. The row-count estimate is `system.tables.total_rows`, which MergeTree keeps exact.

A `DateTime` or `DateTime64` key column names its row by its instant. The server writes the column as wall-clock text, which reads the same twice in the hour a clock change repeats, and it reads that text back as the first of the two. So a page selects the instant beside the cell, as `toInt64(ts)` or `toDecimal128(ts, 3)` (`SqlDialect::exact_key`), and a save compares `ts = toDateTime({p1:Int64})`, which the sorting key still narrows. UTC text would not do: a `DateTime64` holds dates the server writes only in some zones. A row of a query's own result has only the text, so its condition compares `concat(toString(ts), '')` and matches both rows, and the probe refuses the save. The `concat` matters: up to 26.3 the server takes a bare `toString` of a `DateTime` key for ascending, and in that hour it skips granules that hold a match. An unambiguous time still finds its row, bounded to a day on either side so the sorting key narrows that read too.

A failed statement is sorted by whether it can have landed. A server error that refused it (a syntax error, an unknown column) did not apply. A cancel, a timeout, an unfinished mutation wait (341), a network error, or a body with no error code may have applied, so the outcome comes from the `WriteLedger`, with a `CommitToken::ClickHouseQuery` of every statement's query id.

A Map, Tuple, Variant, Dynamic, JSON or geo value reads as the JSON the server writes for it, which a string of it does not cast back from. `JSONExtract('<json>', '<type>')` parses it, but not exactly (measured on 25.8): a Decimal goes through a Float64, a 128-bit or 256-bit integer becomes 0, and a Map takes only String keys. So a Map, a Tuple or a geo value is rewritten to the server's own text form (`nested_text.rs`) and goes out as `CAST('[<text>]', 'Array(<type>)')[1]`, both in a save and in a SQL INSERT export. The array is there because the server casts no string to a Map. A tuple or a geo value that holds nothing but floats goes out as JSON through `JSONExtract` instead, which reads those exactly.

The server takes a day past the end of a date or time type and stores that end, or wraps around: `1960-01-01` in a `Date` is 1970-01-01. So a cell edit, a paste and a CSV import refuse one (`SqlDialect::refuse_misfit`), and a filter may still compare with it. A `DateTime64` holds the years 1900 to 2299 before 26.7, and a `Date32` before 26.8. Later releases hold 0000 to 9999 in a `Date32` and 0001 to 9999 in a `DateTime64`, where the year 0 is stored as 1970 or as this year. A `DateTime` holds the seconds since 1970 that fit 32 bits, so its ends depend on the column's zone: 1969-12-31 19:00:00 is the first in New York, 1970-01-01 09:00:00 in Tokyo. The check compares the instant when the type names the zone. Without one the server's zone applies, which the driver does not know, so 1969-12-31 to 2106-02-07 pass and a few hours at each end can still be moved. A `DateTime64` goes by the day as written in every zone (measured on 26.3). Its nanoseconds run from 1677-09-21 00:12:44 to 2262-04-11 23:47:16 UTC, and a time past them is not checked here, because the server refuses it (407, measured on 26.3 and 26.8).

West of UTC, the last hours of a `DateTime64`'s range are in the next UTC year, and the server reads a whole second there as 1970: 26.3 on 2299-12-31, 26.8 on 9999-12-31 in a typed parameter. With a fraction it stores the time as written, so the driver sends `23:59:59.0` (`with_fraction`).

An array goes out as `CAST({p1:String}, 'Array(<type>)')`, over the text the server prints for one, `['a', 'b,c', NULL]` (`array_text.rs`). A float, or an array of floats, goes out as JSON through `JSONExtract`, because before 26.7 a cast, a literal and a `Float64` parameter read about one short decimal in a hundred as the float next to it: `1.66` as `1.6600000000000001` (measured on 26.3). A SQL export does the same only for a server before 26.7, since such a file is twice as large and loads slower. An array is one `JSONExtract` over all its elements: one call for each made an embedding column four times as large. A file exported from 26.7 or later and loaded into an older server is still rounded there, and so are floats in a Map or beside other types in a Tuple. `JSONExtract` does not read a `BFloat16`, so that one stays a parameter. The grid edits an array as that text, with control characters as escapes. Typed text is read into values first and written from them, because the cast stores what a cell of one value refuses (measured on 26.8): `[300]` in an `Array(UInt8)` as 44, `['2024-02-30']` in an `Array(Date)` as March 1, a NULL in an `Array(String)` as `''`. An array of Map, Tuple, Variant, Dynamic, JSON or geo values is read-only, as a cell of one is, and so is an array holding a string that is not UTF-8. A `DateTime` element has only its text, so saving an array that holds the second of two repeated hours writes the first.

A JSON value still goes through `JSONExtract`. The JSON of a Variant or a Dynamic does not say which type it held, so a save refuses one, and Windows refuses to copy its row. An export writes it with `JSONExtract`, which may pick another type.

A column made non-nullable in the structure tab is written as `MODIFY COLUMN name T DEFAULT <default>`: from 25.12 the server refuses the change without a DEFAULT to put in the column's NULLs. The draft's default fills them; with none, `defaultValueOfTypeName` does, as older servers did on their own, and a `REMOVE DEFAULT` after it leaves the column with no default.

### Resolving an unknown outcome

`CommitResolutionSupport::QueryLog`. `resolve_commit` asks about the first statement the save could not confirm:

1. Whether `system.processes` lists that query id. It is read before the flush: the server queues a query's last log entry before it takes the query off the list, so a query that ends between the two reads is still listed or has its end in the flushed log. A login refused `system.processes` (the stock config's `select_from_system_db_requires_grant` refuses it without a grant) learns nothing here, and a query still running reads as `Unresolvable` for it.
2. `SYSTEM FLUSH LOGS`, so the log has the latest entries. A login without the privilege skips it, and then a query that ended within the server's `query_log` flush interval (7.5 s by default) reads as `Unresolvable`.
3. That query id in `system.query_log` from today and yesterday:

| What the log says | `CommitResolution` |
|---|---|
| `QueryFinish` | `Applied` |
| `ExceptionBeforeStart`, unless an `ALTER` as in the mutation row | `NotApplied` |
| `ExceptionWhileProcessing`, not an `ALTER` | `Unresolvable`: an `INSERT` may have written some blocks |
| An `ALTER` that failed while processing, or whose wait ended with 394, 159, 341, 209 or 210 (cancelled, timed out, the wait gave up, a network error) | The mutation, below |
| No end, or no entry at all | `StillRunning` if step 1 found it listed, else `Unresolvable` |
| No `system.query_log`, or no access to it | `Unresolvable` |

4. For a mutation: `system.mutations` has no column that links a mutation to its `ALTER`, so the driver looks for mutations on the table the log names, or the token's table when the log names none, created between the `ALTER`'s start and end. One that is done is `Applied`; one still running is `StillRunning`. None, because someone ran `KILL MUTATION` (which removes the row and keeps the parts already changed), or more than one, is `Unresolvable`.
5. The batch's answer: statements confirmed before the unconfirmed one, or not yet sent after it, turn a whole answer into `PartiallyApplied`.

The query log and the process list are each node's own, and the driver asks the node its connection reaches; it does not query the cluster. Behind a load balancer that sends the next request to another node, that node's log has no entry for the statement and the answer is `Unresolvable`.

## Editor sessions

- An editor session is the workspace client with a `session_id` of its own and `session_timeout=3600`, so the server keeps the session's settings and temporary tables between runs. Opening it asks `SELECT 1` in the session. Once a run leaves something on the session (`clickhouse_session_holds`), every run after it sends `session_check=1`, so a session the server let expire fails with 372 instead of starting an empty one. Until then the session holds nothing, and a new one under the same id is as good.
- What a statement leaves on the session, from the server's writes to its session context in 26.8: `SET`, `SET ROLE`, `EXECUTE AS <user>` with no statement after it, `CREATE TEMPORARY`, `CREATE HYPOTHETICAL INDEX`, `BEGIN TRANSACTION`, and any of them after `PARALLEL WITH`. `USE` is the client's to keep: every request names its database.
- The server runs one query at a time per session, so a second run is `EditorSessionBusy`.
- One statement per run (`ScriptExecution::SingleStatement`), each with a new query id.
- The run's deadline, or the session's statement timeout, goes to the server as `max_execution_time` with `timeout_overflow_mode=throw` where the login may change both; the run stops itself at it either way. A stop sends `KILL QUERY` and keeps reading, because the server answers the `KILL` by ending the response; a server that has not answered within the cancel grace is cut off.
- Past the row limit the driver sends `KILL QUERY` for the rest of the result rather than reading it.
- The server keeps a session locked until a query it was told to stop has ended, which can be after the run gave up its response, and refuses the session's next query with 373 until then. So when a stopped run gave up its response before the end, as one cut off at the cancel grace, past the row limit or at a row it could not read does, the next run first sends `KILL QUERY ... SYNC` for that query, which answers once it is gone, and waits under its own cancel and deadline, or for the cancel grace at most when it has neither a deadline nor a statement timeout. A stop the server answered by ending the response leaves nothing to wait for. A 373 that still comes is `EditorSessionBusy`, and the session stays ready.
- `BEGIN TRANSACTION` needs a server with `allow_experimental_transactions`. The transaction state is always `Idle`, so the apps don't show one, but a tab that began one is told when its session expires.
