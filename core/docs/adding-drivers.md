# Adding a database driver

Each database is one crate in `core/crates/drivers/`, built into the apps. There are no plugins ([Linux ADR 0001](../../linux/docs/decisions/0001-no-plugin-system.md)). This page is the contract a driver meets and the order to build it in. [Linux ADR 0016](../../linux/docs/decisions/0016-driver-contract-v2.md) says why it has this shape.

The quickest way to learn it is to read a driver that works. PostgreSQL is the most complete, and `docs/drivers/` has a page for each engine. For a database without SQL, read [Engines without SQL](#engines-without-sql) first.

1. Choose the client library.
2. Create the crate.
3. Implement `DatabaseDriver`.
4. Implement `Connection`.
5. Record saves in a `WriteLedger`.
6. Implement `EditorSession`.
7. Implement `SqlDialect`, and `DdlDialect` if the app edits the engine's structure.
8. Register the driver.
9. Add the tests.
10. Write the engine's page in `docs/drivers/`.

## 1. The client library

Open an issue first and say which library you want to use and why. It has to:

- be on crates.io and maintained. We use no forks and no git sources ([Linux ADR 0005](../../linux/docs/decisions/0005-supply-chain-policy.md));
- use rustls with aws-lc-rs, or have no TLS of its own ([Linux ADR 0009](../../linux/docs/decisions/0009-crypto-provider-and-sources.md));
- take a stream you give it, or connect to a TCP address and a Unix socket path by itself. SSH arrives as a Unix socket or as a channel with no address, so a library that can't do this needs a relay ([Transports](../ARCHITECTURE.md#transports));
- have a way to stop a statement that's already running. If the protocol has none, as with Cassandra, set `StatementStop::Abandon`;
- leave no state on the server's connection that the next caller would meet.

## 2. The crate

Create `core/crates/drivers/<engine>/`:

```toml
[package]
name = "tablepro-driver-<engine>"
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish.workspace = true

[dependencies]
tablepro-core.workspace = true
tablepro-net.workspace = true
async-trait.workspace = true
secrecy.workspace = true
tokio = { workspace = true, features = ["rt"] }
tokio-util.workspace = true
tracing.workspace = true

[dev-dependencies]
tablepro-test-fixtures.workspace = true
tablepro-test-support.workspace = true
tokio = { workspace = true, features = ["test-util"] }

[lints]
workspace = true
```

Add it to `members` and `[workspace.dependencies]` in the top `Cargo.toml`. A driver uses `tablepro-core`, and `tablepro-net` for TCP or TLS. It never uses GTK, `tablepro-session`, `tablepro-ssh` or another driver.

## 3. `DatabaseDriver` and capabilities

```rust
#[async_trait]
pub trait DatabaseDriver: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn capabilities(&self) -> &'static DriverCapabilities;
    async fn connect(
        &self,
        options: ConnectOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn Connection>, DriverError>;
}
```

`id()` is written into saved connections, so it can never change after a release.

### Capabilities

`DriverCapabilities` is a `static` that says what the engine can do before anything connects. The connection form, the sidebar and the tests read it, so it has to match what the engine really does.

| Field | Meaning |
|---|---|
| `data_model` | `Relational`, `KeyValue` or `Document`. Decides what the sidebar lists and what an object opens in |
| `endpoint` | `Network` with a default port, or `File` with the bytes and extensions that identify the engine's files. No two engines may claim the same ones |
| `auth_modes` | The ways to sign in. List `Kerberos` only if `connect` really does an integrated login |
| `username_required` | Whether a password sign-in needs a username |
| `tls` | The TLS modes, and whether a CA file, a client certificate and another server name work. `None` without TLS |
| `read_only` | Who enforces a read-only connection: the engine (`EngineEnforced`), a session setting that a statement can undo (`SessionDefault`), the login's own rights (`LoginPrivileges`), or the driver by refusing commands (`ClientGuard`) |
| `dml_writes`, `ddl_writes` | Whether row changes and structure changes run in a transaction (`Transactional`) or one by one (`StatementByStatement`). Where a product behind the same driver differs, its dialect says so through `DdlDialect::ddl_writes` |
| `commit_resolution` | How to find out what became of a commit that got no answer |
| `statement_stop` | `Server` if a stop reaches the server, `Abandon` if it can't |
| `database_required` | Whether a database name is needed to connect |
| `network_options` | Extra options in the connection form, such as a DNS seed list or a replica set |
| `script_execution`, `row_count_estimate`, `object_kinds` | Not read by the app yet. Set them to what the engine does |

**File engines have one more rule.** On Unix, closing any descriptor of a file drops every lock the process holds on it. So hold `tablepro_core::opening_file` while you open a file, claim it with `claim_file`, and refuse one that `claimed_by_another` or `held_by_this_process` reports. Without this a database can be damaged by a second writer.

### Connecting

`connect` gets the server or the file, the workspace settings, the time limits and the app's version in `ConnectOptions`. For a server:

1. Check the TLS settings with `TlsConfig::validate` and the options with `NetworkOptions::validate`. Refuse a sign-in method you don't support.
2. Build TLS, and check the certificate against `NetworkTarget::tls_server_name()`. Never check it against the socket's address, which is wrong behind SSH.
3. Open streams with `transport.open()`, or give `transport.route()` to a library that connects by itself.
4. Sign in within `liveness.login_timeout`, with `APPLICATION_NAME` as the client name.
5. Open the first connection of the pool before you return, so a wrong password fails here. Stop when `cancel` fires.
6. Read `ServerInfo` and build the dialect for that version.

Pass a `ConnectionLost` from the sign-in through `Transport::explain_closed_stream`, which knows whether SSH was the cause.

## 4. `Connection`

A `Connection` serves the sidebar, the grid and saves. Every call takes `CallOptions`, which has a deadline and a cancel token. The doc comments on the trait describe each method. These need more care:

| Method | What to get right |
|---|---|
| `lost` | Resolves only when the server is really gone. One dead connection in the pool isn't enough |
| `probe` | Never waits for a free connection. If all are busy, it opens another |
| `fetch_table_definition` | Reads columns, keys and dependents in one call, so they match each other |
| `fetch_outbound_foreign_keys`, `fetch_inbound_foreign_keys` | Sets `parent_compares_alike` or `child_compares_alike` to false when the two sides differ in type or collation, since a value could then find other rows |
| `query_bound` | Keeps at most `limit` rows, and reads one more to know whether the result was cut |
| `stream_read` | Reads every row on a read-only connection of its own |
| `backup_to_file` | Copies the whole database into a file, for a driver whose `FileFormat` sets `backs_up_to_file` |
| `restore_from_file` | Puts such a copy back into the open database, for the same drivers |
| `write_batch` | Refuses before it sends anything if the connection is read-only |
| `resolve_commit` | Says what became of a commit that got no answer |
| `close` | Stops every call. Can be called twice, and never closes an editor session |

A file engine's catalog read stays within a `CatalogBudget` ([ADR 0029](decisions/0029-a-catalog-read-keeps-a-byte-budget.md)).

### `OwnedCalls`

Dropping a Rust future doesn't stop the server. So every call runs on a task that the connection owns, through `run_read` or `run_write`:

```rust
self.calls
    .run_read(options, PgCall::new(), stop.clone(), move |mut call, request| async move {
        if let Err(error) = call.acquire(&pool, &timeouts, &request, &work_stop).await {
            return (call, Err(error));
        }
        let result = flight(&call, &begin, op).await;
        (call, result)
    })
    .await
```

- The work gets a `CallResource`, which holds its connection, and gives it back with the result.
- A cancel, the deadline, `close` or a dropped caller asks the work to stop. It then has 5 seconds (`cancel_grace`) before the call is abandoned.
- Take the connection inside the work, so the deadline covers the wait for the pool. Once you have it, check `StopRequest::is_requested` again, because a stop may have come while you waited.
- `run_read` turns the engine's "cancelled" error into `Cancelled` or `Timeout`. In `run_write` you do that yourself, as `acknowledged_stop` does in the PostgreSQL driver.

### `EngineStop` and `StopDelivery`

`EngineStop` is how the engine stops a statement. `delivery()` says what the stop can hit:

- `OutOfBand(StopScope::Statement)` names the statement, so it can't stop anything else.
- `OutOfBand(StopScope::Connection)` names the connection, so a late one could stop the next statement there.
- `InBand` goes through the running request itself.

| Engine | Stop | Delivery |
|---|---|---|
| PostgreSQL | Cancel request over a new stream from the transport (`CancelToken::cancel_query_raw`) | `OutOfBand(Connection)` |
| MySQL | `KILL QUERY <connection id>` on a control connection over the same route | `OutOfBand(Connection)` |
| SQLite | The call's flag, read by a progress handler every 1,000 VM instructions | `OutOfBand(Statement)` |
| DuckDB | `duckdb_interrupt` on the call's connection, sent every 10 ms until the work returns or holds stops off, since DuckDB clears it as each statement starts | `OutOfBand(Connection)` |
| SQL Server | TDS attention on the request's own connection (`Client::cancel_query`) | `InBand` |
| Oracle | A break marker the relay writes on the connection in use, so no second login ([oracle.md](drivers/oracle.md#stops-and-timeouts)) | `OutOfBand(Connection)` |
| ClickHouse | `KILL QUERY WHERE query_id = ? ASYNC` on a sessionless client | `OutOfBand(Statement)` |
| libSQL | The call closes its HTTP connection, and the server stops the statement and rolls back its transaction | `InBand` |
| Cassandra, ScyllaDB | None in the protocol: the call drops its request, and the server runs it to its own timeout | `InBand` |
| Redis | A workspace read stops between its bounded commands; an editor command gets `CLIENT UNBLOCK <id> ERROR`, then `CLIENT KILL ID <id>` past the grace, from a link of its own ([redis.md](drivers/redis.md#stops-and-timeouts)) | `InBand` |
| MongoDB | `killSessions` for the call's own logical session, from the same client; where it is refused, `killOp` for each operation `currentOp` lists in that session ([mongodb.md](drivers/mongodb.md#stops-and-timeouts)) | `OutOfBand(Statement)` |

### `CallResource` release rules

| Stop delivery | The call was stopped | Released to the pool when | Otherwise |
|---|---|---|---|
| `OutOfBand(Connection)` | yes | the engine acknowledged the stop and the stop itself settled | discarded |
| any | no, or not connection-scoped | the result is not `ConnectionLost` | discarded |
| any | abandoned past the grace | never | the abandon flag is set and the resource drops out of the pool |

A stop that names the connection keeps it out of the pool until the stop has settled. Otherwise it could cancel someone else's statement. If you can't be sure, throw the connection away.

### Deciding that the link is lost

A timeout can mean that the server is gone, or only that one connection died. In your `settle`:

- if the stop never reached the server, the route is gone;
- if the server answered the stop, it isn't;
- otherwise open a new connection and see whether it answers within the grace.

Mark the `LinkWatch` as lost only after that.

## 5. Writes and the `WriteLedger`

A `WriteBatch` has the statements of one save. Each comes with a `RowGuard` that says how many rows it may change. If the count differs, the row isn't the one the person saw, and the batch stops with `RowGuardFailed`. An engine that can't count changed rows refuses `AffectedExactly` with `GuardUnsupported` before it sends anything.

Row changes run under the statement timeout. Structure changes and `DatabaseChanges` don't. `DatabaseChanges` creates or drops a database, runs outside a transaction, and names the database as the schema of its `TableRef`.

Record each step as it happens:

```rust
ledger.statement_sending(index);
let affected = execute(step).await?;
ledger.statement_confirmed(index);
// after the last step
ledger.commit_sending(Some(token));
```

If the engine has no COMMIT, pass its token with `attach_token` before the first statement.

`WriteLedger::stop_permitted` holds a stop back while it would leave the result unknown: during a COMMIT, or during a statement on an engine without transactions.

After an interruption, `WriteLedger::interrupted` works out what the database holds:

| Atomicity | How far it got | Outcome |
|---|---|---|
| `Transactional` | COMMIT sent | `CommitOutcomeUnknown { token }` |
| `Transactional` | COMMIT not sent, session rolled back or discarded | `RolledBack` at the statement in flight or the next one |
| `Transactional` | COMMIT not sent, rollback incomplete | `PartiallyApplied { applied: executed }` |
| `StatementByStatement` | nothing in flight, nothing confirmed | `RolledBack` at statement 0 |
| `StatementByStatement` | nothing in flight, some confirmed | `PartiallyApplied { applied: confirmed }`, the next statement `Failed` |
| `StatementByStatement` | one in flight, and nothing confirmed or a commit token held | `CommitOutcomeUnknown { token }` |
| `StatementByStatement` | one in flight, some confirmed, no token | `PartiallyApplied { applied: confirmed }`, that statement `Unknown` |

If the server answers a COMMIT with an error, it rolled back. Only a COMMIT without an answer is `CommitOutcomeUnknown`.

### `resolve_commit`

Some engines can say later what happened. Give the ledger a `CommitToken` for that: a transaction ID on PostgreSQL, query IDs on ClickHouse. `resolve_commit` then answers `Applied`, `NotApplied`, `PartiallyApplied`, `StillRunning` or `Unresolvable`. If the engine keeps no record, answer `Unresolvable`, not an error.

## 6. `EditorSession`

Each editor tab has a session of its own, since transactions, temporary tables and settings live on that connection.

- It's never shared or reopened quietly. If the connection dies, the state is `Lost` and the tab opens a new session on the next run.
- One run at a time. A second one fails with `EditorSessionBusy`.
- Run whatever text you get, even a whole script. Never add a `LIMIT` to it.
- A stopped run sends nothing more. `TimedOut { server_cancelled: true }` means that the server confirmed the stop.
- An error from the server ends the run with `RunEnd::Failed`. An `Err` from `run` means that the session itself broke.
- A dropped caller is a cancel. `MysqlEditorSession::run` shows how to do it.
- Report the `TransactionState` after each run. If you don't know, say `Unknown`, and the app warns before it closes the tab.
- `copy_in` is for PostgreSQL's `COPY ... FROM STDIN`. Others keep the default, which refuses.

### `ResultSink` and backpressure

A run sends `ResultEvent`s to a `ResultSink`. For each result set:

1. `ResultSetStarted` with the columns. `ColumnsResolved` replaces them if the types become known only from the rows, as in SQLite.
2. `Rows`, in batches. Push each value straight into its column.
3. `RowLimitReached`, once, if the limit cut the set.
4. `ResultSetFinished`, with how it ended.

A statement without rows sends `CommandCompleted`. `None` means that the server didn't report a count, which isn't the same as zero. Server messages go out as `Notice`, and `NoticeLimitReached` says you kept only some of them.

Wait for `accept` before you read more rows, so a slow grid slows the read down and doesn't fill memory. `SinkFlow::ConsumerGone` means stop, on the server too. A document engine is the exception: it reads up to the row limit first, because a later document can add a column.

## The row-limit rule

- `query_bound` and an editor run keep at most the limit. Reading one more row tells you that the result was cut.
- If you can, stop the rest on the server and finish with `Truncation::ServerStopped`. If not, count the rest without decoding it and finish with `ReadPastLimit`.
- The limit never ends the script, the transaction or a later statement. The conformance suite checks this.
- `stream_read` has no limit.

A run also has a byte limit ([ADR 0020](decisions/0020-a-run-keeps-a-byte-limit-of-rows.md)). `ByteLimitSink` applies it for you. Only a driver that holds a whole set before it sends anything, as MongoDB does, has to stop at it by itself.

## 7. Dialects

`Connection::dialect()` returns the `SqlDialect` for the server's version. It writes quotes, placeholders, literals, pages and filters. Never check for a driver ID in core. Add a method to the dialect.

These methods are easy to get wrong:

| Method | What it says |
|---|---|
| `grammar` | Which rules split and highlight the engine's scripts. A new language adds a `SqlGrammar` variant, and the compiler then shows every place to extend. Start in `sql_syntax/script/script_rules.rs`, and add a case per rule to `core/tests/script_corpus.rs` |
| `history_recording` | Whether a statement may go in the history. List every statement and function that can carry a password in `sql_syntax/engine_credentials.rs`, and test each. A missing one writes a password to disk ([storage.md](storage.md#what-goes-into-the-history)) |
| `capabilities().insert_conflict` | What an INSERT with a key that exists does: `Refused`, `Skipped` or `Replaced`. A save relies on it to avoid overwriting a row |
| `cell_expressions` | SQL a date cell may be set to, such as `NOW()`. List only what you ran against the engine. `check_cell_expressions` does that in a test |
| `table_paging` | `ServerState` if the engine has no order to page by, as in Cassandra |
| `key_order_sorts_the_table` | True if sorting by key sorts the whole table, as in DuckDB. An export then keeps the scan's order |
| `qualify`, `portable_name` | A table's name in our own statements, and in an export or a foreign key |
| `reads_missing_as_null` | True if a read shows NULL for a field that doesn't exist |
| `update_sets_default` | Whether `SET c = DEFAULT` works |
| `ColumnInfo::partition_scoped` | A column with one value per partition, as in Cassandra |

### Structure changes

`DdlDialect` turns changes from the Structure tab into statements. Put it in the driver's `ddl` module and return it from `SqlDialect::ddl()`. Return `None` if the app doesn't edit the engine's structure.

| Method | What to get right |
|---|---|
| `capabilities`, `table_capabilities` | Turn on only what works. The tab offers nothing else |
| `column_capabilities` | Start from `ColumnCapabilities::standard`, which refuses changes that would lose something, then add the engine's own limits. An engine that writes the whole column again, as MySQL does, refuses a column it can't write back as it was |
| `type_suggestions`, `default_column_type` | Every suggestion must pass `parse_type` |
| `plan_create_table` | Start with `draft.check_create(self)?` |
| `plan_alter_table` | Start with `changes.check(self, original)?` and end with `DdlPlan::for_changes`, which refuses a change that produced no statement. After a rename, use the new name. For one rename per statement, take them from `changes.ordered_renames`, which can swap two names |
| `create_table_script` | The server's own CREATE statement, if it keeps one |

Quote every name through the dialect. Use a type someone typed only after `parse_type` accepts it. `tablepro_core::ddl::ddl_sql` has the parts most engines share.

## 8. Registration

Add the crate to `linux/crates/app/Cargo.toml` and to `build_registry` in `linux/crates/app/src/lib.rs`. For the Windows app, add it to `core/crates/ffi`. If you skip this, everything builds and the app doesn't show the engine.

## 9. Tests

- **Unit tests** beside the code, for the dialect, errors and decoding.
- **One integration target** in `tests/integration/`, laid out as in the PostgreSQL driver. A test that needs a server starts its own container and is marked `#[ignore = "requires docker"]`.
- **The conformance suites**, which test this contract: connections, structure changes, large tables, values and TLS. [testing.md](testing.md#conformance) says how to run each on your engine.
- **Tests of your own** for what the suites don't cover: the stop, the error codes and each way a save can end.

Add the package to the Docker test groups and the CI matrix ([testing.md](testing.md#running-the-docker-tests)).

## Engines without SQL

Redis holds keys and MongoDB holds documents. Such an engine implements the same traits and sets `data_model`:

| | `KeyValue` | `Document` |
|---|---|---|
| Sidebar | Keys, from `scan_keys` | Databases and collections, as schemas and tables |
| Opens in | A key tab, from `read_key` | A table tab |
| Catalog and saves | None. They return `Unsupported(Tables)` | All of it, without foreign keys or structure changes |
| Editor | Splits commands by the engine's grammar | The same, with highlighting |

What it needs:

1. **Read-only.** Use `ClientGuard` if the engine has no read-only session. The driver then refuses every command that isn't a read before it sends it. Treat an unknown command as a write.
2. **Keys.** `scan_keys` goes through the keys in small steps, never with one command that blocks the server. It says whether it reached the end. `read_key` returns one part of a value at a time, and `None` for a key that's gone.
3. **A grammar.** Add a `SqlGrammar` variant with its own module in `sql_syntax/`. It splits the text, tells reads from writes, and finds commands that carry a password.
4. **A dialect.** Still needed for the grammar and the history. Everything that would write SQL refuses.
5. **An editor session.** One command at a time, in order, stopping at the first error. Refuse a command that would turn the connection into a stream.
6. **Tests.** `keyspace_conformance_suite!` or `document_conformance_suite!`, and the TLS suite. The SQL suites don't apply.

### Document engines

A collection opens in the table tab, so pages, filters, saves and exports are written as the engine's own calls, with every value bound ([Linux ADR 0026](../../linux/docs/decisions/0026-documents-in-the-table-tab.md)). These live in `tablepro_core::document`.

- `fetch_columns` reads a limited sample of documents and lists their top fields, the key first. A field with mixed or nested values is JSON.
- `row_identity` is the document's key, and `Unordered` for a view.
- A cell's type comes from its own value, not from the column. An edited value goes back with the type it names.
- Statements the app writes and statements a person types go through the same parser and the same read-only check.

## Checklist

- [ ] The library is on crates.io, isn't a fork and uses aws-lc-rs.
- [ ] `capabilities()` matches what the engine does.
- [ ] Every stream comes from the transport, and TLS checks `tls_server_name()`.
- [ ] Every call runs in `OwnedCalls`, and a connection with an unsettled stop never goes back to the pool.
- [ ] `probe` never waits for the pool.
- [ ] Saves record every step in a `WriteLedger`.
- [ ] Each tab has its own session with one run at a time, and the row limit works.
- [ ] Errors map to `DriverError` by the engine's code ([error-handling.md](error-handling.md)).
- [ ] The library's log target is in `SILENCED_LIBRARIES` in `linux/crates/app/src/logging.rs`, so no SQL reaches the log.
- [ ] The history leaves out every statement that carries a password.
- [ ] The driver is registered, and in the workspace and `linux/crates/app/Cargo.toml`.
- [ ] The conformance suites run, and CI has the package.
- [ ] `linux/build-aux/update-third-party-licenses.sh` ran, and `cargo deny check` passes.
- [ ] `docs/drivers/` has a page on timeouts, stops, error codes, read-only, writes, TLS and limits.
- [ ] Clippy passes with and without default features.
