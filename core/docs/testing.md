# Testing

Three layers, three tools. Each crate's test policy follows from its position in the dependency graph.

| Crate | Layer | Tools | Required for merge? |
|---|---|---|---|
| `core` | Pure traits + types | Unit tests in `core/crates/core/src/`, table-driven for type mappers | Yes |
| `storage` | Filesystem, the Secret Service through `oo7`, GSettings | Unit tests + integration tests with `tempfile` | Yes |
| `net` | TLS setup | Unit tests, a TLS handshake test against a local server | Yes |
| `ssh` | OpenSSH transport | Unit tests, `testcontainers-rs` tests against an OpenSSH server | Yes |
| `test-fixtures` | Containers for the other crates' tests | `testcontainers-rs` tests of the fixtures themselves | Yes |
| `account` | Sign-in, tokens, device, entitlement, gate | Unit tests, among them tablepro-cloud's entitlement vectors and the loopback listener over real sockets, plus tests against a local tablepro-cloud through a headless browser | Yes, the unit tests |
| `keys` | Encryption for sync and live editing | Unit tests, and vectors in `core/crates/keys/vectors` that other clients can read ([Key vectors](#key-vectors)) | Yes |
| `live-text` | The merge of a shared query | A simulated server and network, and a second, slow version of the merge that has to agree ([The merge](#the-merge)) | Yes |
| `session` | Sessions, connect, health | Unit tests over the fakes in `tablepro-test-support` and `tablepro_session::fakes`, plus `testcontainers-rs` tests | Yes |
| `drivers/<engine>` | Real engines | Unit tests, the conformance suites, `testcontainers-rs` integration tests | Yes |
| `app` | GTK 4 widgets | `#[gtk4::test]` widget tests; pure logic is unit-tested | Yes |

## Integration tests

Each crate keeps its integration tests in `crates/<crate>/tests/`. A driver has one target, `core/crates/drivers/<engine>/tests/integration/main.rs`, with one module per topic.

For `storage`, integration tests build `StoragePaths::under(root, ..)` over a `tempfile::TempDir`, so every file lands under that root.

For network drivers, integration tests use [`testcontainers`](https://docs.rs/testcontainers/latest/testcontainers/) through the fixtures in `tablepro-test-fixtures`. Each network driver's `core/crates/drivers/<engine>/tests/integration/support.rs` turns a fixture into `ConnectOptions` and a connected `Connection`; SQLite's and DuckDB's open a file endpoint instead:

```rust
use tablepro_core::meta::{ObjectKind, ObjectScope};

use crate::support::{CALL, connect, setup, start, within};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_created_table_is_listed() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE plain (id int)"]).await;

    let objects = connection
        .list_objects(&ObjectScope::DefaultSchema, within(CALL))
        .await
        .expect("the objects");

    assert!(objects.iter().any(|object| object.name == "plain" && object.kind == ObjectKind::Table));
}
```

Keep the fixture alive for the whole test: dropping it stops the container.

### Container fixtures

`core/crates/test-fixtures` (`tablepro-test-fixtures`) holds the containers that need more than a default image: a generated PKI, TLS turned on in the engine's own config format, and OpenSSH servers with a chosen auth method. It is a dev-dependency only and depends on no other TablePro crate.

`TestPki::generate()` writes `ca.pem`, `unrelated-ca.pem`, `server.pem`, `server.key`, `client.pem` and `client.key` to a `TempDir`, private keys at 0600. The server certificate carries SANs `localhost` and `db.tablepro.test` and no IP SAN, so verifying against `127.0.0.1` is a name mismatch. The client certificate's CN is `tablepro_client`, which PostgreSQL `cert` auth matches against the role name. `TestPki::generate_self_signed()` signs the server certificate with its own key instead and marks it as an authority, as `openssl req -x509` does; `generate_self_signed_leaf()` leaves the mark out, which `MysqlFixture::start_self_signed_leaf` serves; the CA still issues the client certificate, and `ca.pem` holds the CA followed by the server certificate, so a server that checks peers against it, as a MongoDB replica set member does, trusts itself. Every TLS fixture starts on one through its self-signed constructor (`PostgresFixture::start_self_signed`, `MysqlFixture::start_self_signed`, `MssqlFixture::start_self_signed`, `OracleFixture::start_tls_self_signed`, `ClickHouseFixture::start_self_signed`, `RedisFixture::start_tls_self_signed`, `MongoFixture::start_tls_self_signed`, `LibsqlFixture::start_tls_self_signed`, `CassandraFixture::start_self_signed`). `MssqlFixture::start_force_strict` sets `network.forcestrict`, so the server takes only strict (TDS 8.0) logins; mssql-conf has it from SQL Server 2025.

Every TLS fixture has two principals:

- `password_credentials()`: user `tablepro`, which the server forces onto TLS (`ALTER USER ... REQUIRE SSL`, `hostssl ... scram-sha-256`, `require_secure_transport=ON`).
- `certificate_credentials()`: user `tablepro_client`, which authenticates with the client certificate (`REQUIRE X509`, pg_hba `cert`, ClickHouse `ssl_certificates`).

libSQL knows no user, so `LibsqlFixture` signs a token with a key it makes at start (`token()`), and the server refuses a request without one. The server has no TLS for its clients: `LibsqlFixture::start_tls` runs two TLS proxies in the test process in front of it, `tls_port()`, where a client certificate is optional, and `certificate_port()`, where it is required.

`OracleFixture` makes three logins: the owner `TABLEPRO`, `TABLEPRO_LIMITED`, which may only connect, and `SYSTEM`. The image turns off the breaks Stop needs, so a start script turns them back on. `OracleFixture::start_tls` puts the same two TLS proxies in front of the server. The images of 11.2, 18 and 21 are x86-64 only, so those releases run in CI.

SQL Server has only the `sa` principal, because its TLS contract carries no client identity. Redis maps no certificate to a user, so `RedisFixture::start_tls` runs two servers in one container: the TLS-only one on 6379, where the ACL user `tablepro` logs in with its password, and one on 6380 with `tls-auth-clients yes`, which takes only a client with the CA's certificate, as its `default` user. `RedisFixture::start` is the plain server, with the same password on `default` and on `tablepro`. `MongoFixture::start` is a one-member replica set, `rs0`, with access control on and the root user `tablepro` in `admin`; its start script initiates the set and makes the user before the fixture is ready, so starting one runs no `docker exec`, whose result a `Send` future cannot await. `MongoFixture::start_tls` requires TLS on that member, with a client certificate optional, and runs a standalone server on 27018 with no login that takes only a client with the CA's certificate.

`CassandraFixture` runs Apache Cassandra or ScyllaDB (`CassandraFlavour`) with password authentication, a `tablepro` keyspace, a `tablepro_limited` role that may only read it, user-defined functions and materialized views. `CassandraTls` picks what its port takes: `Off`, `Required`, or `ClientCertificate`, which asks every client for a certificate, since neither server can ask one role and not another; the certificate role still logs in with its password. The fixture writes its settings into the image's own configuration file before the server starts, in the spelling the release reads, gives Cassandra 4.1 and later its TLS key as PEM and builds Cassandra 4.0 a PKCS12 keystore with the JRE's JavaScript engine. `CassandraFixture::cql` runs statements through the node's own cqlsh as the image's superuser.

`HbaMode` picks what the PostgreSQL fixture accepts: `Password` (the image defaults, no TLS), `HostSslOnly`, or `ClientCertificate`. Docker maps a published port anew each time a container starts, so a test that restarts the server starts it with `PostgresFixture::start_restartable`, which picks the host port itself; `stop` and `start_again` then bring it back where the session's connection points, with its data. `OpenSshFixture` takes an `SshAuthVariant`: `Password`, `PublicKey`, `UserCertificateAuthority` (only certificates that key signed log in), `KeyboardInteractive` or `HostCertificate`. `OpenSshFixture::start_with` also takes `OpenSshOptions`, which picks the release and sets sshd's `KexAlgorithms`, `MaxAuthTries` and `PubkeyAcceptedAlgorithms`. `SshKeyPair::generate_with` makes an Ed25519, RSA or ECDSA P-256 key, with a passphrase when given one, and `SshAgent` runs a private `ssh-agent` and loads a key with its passphrase. `HostKeyRevocation` builds a KRL from the running server's host key, and `ScriptedAskpass` writes a 0700 script for `SSH_ASKPASS`.

### Conformance

Every driver runs the same contract tests against its real server. `tablepro_test_support::connection_conformance_suite!` emits them from an engine adapter the driver's `core/crates/drivers/<engine>/tests/integration/conformance_engine.rs` implements (`ConformanceEngine`: how to start the server, connect, and spell a scratch table, a statement that never ends and a row source):

```rust
tablepro_test_support::connection_conformance_suite! {
    engine: PgEngine,
    docker: true,
    endpoint: network,
    server_stop: true,
    pool: pooled,
    editor_transactions: true,
    unsupported_types: true,
    bounded_ddl: true,
}
```

The cases every engine runs: a created table is listed with its key, one operation's calls share one `CallOptions`, a query bound times out within its deadline, a cancelled editor run reports it and leaves the session ready, a read-only connection refuses writes (beside a writable one, unless the adapter's `READ_ONLY_BESIDE_WRITER` says the engine opens a database one way at a time, as DuckDB does), a write batch commits every step and a failed one ends as the driver's atomicity says, a row guard mismatch applies nothing, `close` is idempotent, a commit the engine keeps no record of resolves as `Unresolvable`, and `stream_read` streams every row in bounded batches.

Each flag adds cases and needs its engine trait:

| Flag | Adds | Needs |
|---|---|---|
| `endpoint: network` | a lost transport reports `ConnectionLost` | `NetworkConformanceEngine` |
| `server_stop: true` with `endpoint: network` | a dropped `query_bound` caller or editor run stops the server's statement, and the editor session then runs again or reports `Lost` | `StatementListEngine`, whose SQL counts the statements carrying a marker the server still runs, or `ServerStopEngine` itself for a server that lists none (libSQL, whose processor time tells) |
| `server_stop: false` with `endpoint: network` | a dropped caller ends at once and the connection serves the next call, and a dropped editor run frees the session: the protocol carries no stop (CQL) | `NetworkConformanceEngine` |
| `endpoint: file` | a dropped editor run stops, and the session takes the next run within the cancel grace | `ConformanceEngine` |
| `pool: pooled` | a probe succeeds while every pool slot is busy | `PooledConformanceEngine` |
| `pool: unbounded` | nothing: the engine has no slot limit (ClickHouse, libSQL) | `ConformanceEngine` |
| `editor_transactions: true` | the row limit keeps the transaction and the statements after it | `EditorTransactionEngine` |
| `unsupported_types: true` | an unsupported type never decodes as NULL | `TypedConformanceEngine` |
| `bounded_ddl: true` | a schema-change batch is not cut off by the statement timeout | `BoundedDdlEngine` |

A flag that is off emits no test. `suite_flags_match_driver_capabilities` is always emitted and never ignored: it fails when `endpoint`, `server_stop` or `editor_transactions` disagrees with the driver's `DriverCapabilities` (`statement_stop` for `server_stop`), so those cases cannot be skipped by declaring less. `pool`, `unsupported_types` and `bounded_ddl` have no capability behind them: they describe the server, and MySQL and MariaDB differ on `bounded_ddl` under one driver, so the adapter states them and review checks them. `docker: true` marks every other case `#[ignore = "requires docker"]`; SQLite and DuckDB pass `docker: false` and `endpoint: file`, so their suites run in the cargo suite.

Each case starts its own engine, then has two minutes (`CASE_LIMIT`) to finish, four for the large-table case (`LARGE_TABLE_CASE_LIMIT`). A driver that ignores a deadline or a cancel fails the case with its name instead of holding the test run.

### DDL conformance

`ddl_conformance_suite!` runs the structure tab's own plans against the server. The same `conformance_engine.rs` implements `ConformanceDdlEngine` on top of `ConformanceEngine` and invokes it: the engine's integer, text and timestamp types, its current-timestamp expression, and, for an engine whose `DdlDialect` creates no tables (ClickHouse), a CREATE TABLE of its own.

```rust
tablepro_test_support::ddl_conformance_suite! {
    engine: PgEngine,
    docker: true,
}
```

Every case but the last plans through `connection.dialect().ddl()` and runs the plan with `write_batch`:

- `ddl_plans_apply_and_read_back` creates a table with a quoted literal default and an expression default, then adds, renames and drops a column, changes its nullability and default, adds an index and a foreign key, renames the table, which has to stay listed in its own schema, and drops the tables. After each step `fetch_table_definition` has to match the draft. A step the dialect refuses has to be refused by its plan as well, with a reason, so no step is skipped without a check. Once the foreign key exists, the referenced primary key has to read as held by it.
- `failed_ddl_batch_outcome_matches_ddl_atomicity` sends two plans whose second statement the server rejects, and checks the outcome against the connected server's `DdlDialect::ddl_writes`: `RolledBack` and nothing applied, or `PartiallyApplied` and the first plan applied.
- `create_table_script_recreates_the_table` drops a table and runs its `create_table_script`, which has to bring back the same column definitions and index keys.
- `structure_changes_keep_rows_and_indexes` fills an indexed table, then changes a default and a nullability. The rows and the index have to come through, which on SQLite means through the table rebuild.
- `index_statement_recreates_the_index` drops an index and runs the CREATE INDEX statement it was read with, which has to make the same index again.
- `a_schema_sync_undoes_drift` reads a schema, changes it, and runs the plan that `plan_schema_sync` makes to change it back. A second comparison has to find nothing.
- `truncate_empties_the_table_and_keeps_it` fills a table and truncates it with no options: no rows are left and the columns stay.
- `created_schema_is_listed_until_dropped` and `created_database_is_listed_until_dropped` create a schema or database, which `list_schemas` or `list_databases` has to list, then drop it, after which it is gone. A keyspace gets SimpleStrategy with a factor of 1 and, on ScyllaDB, tablets off. An engine that needs a first collection (MongoDB) is left to its own tests.
- Each of these three runs only what `ddl::catalog_capabilities` offers. What it leaves out has to be refused by its plan.
- `builtin_snippets_run_as_written` takes the SQL editor's built-in snippets for the connection's grammar, fills their table, index, column and value stops, with the row's `id` too on CQL, which finds a row only by its key, and keeps the rest as written (`tablepro_test_support::expand_snippet`), and runs each one through an editor session as the editor splits it: one statement each, all completing.

The PostgreSQL, MySQL, SQL Server, Oracle, ClickHouse, libSQL, Cassandra, SQLite and DuckDB targets run it, the PostgreSQL target on CockroachDB as well, the MySQL target on MariaDB and the Cassandra target on ScyllaDB. SQLite and DuckDB pass `docker: false`, so their cases run in the cargo suite.

### Large-table conformance

`large_table_conformance_suite!` runs `a_million_row_table_pages_to_its_end_and_exports` through `LargeTableEngine`, whose statements fill the scratch table with 1,000,000 rows, about 100 MB:

- It counts the table, then pages from the first page to the end by the browse tab's default page size, each page read past the edge row's key, by offset where the engine pages that way, or resumed from the server's paging state, as `BrowsePager` moves on. The last page is then read from the end, or by offset where the server pages. Every row is checked, in id order or, where the server pages a scan in its own order, once each.
- It exports the table through the statement `build_export` writes, streamed by `stream_read` with no deadline into a CSV file in 64 KiB chunks, as the export dialog's Entire Table does. Every line of the file is checked.
- The walk, each page and the export have time bounds, and where pages seek, the last pages may not take much longer than the first. Where the server pages, the last page is reached only by reading every row before it, so it may take up to twice as long as the export, which reads them all at the same speed. Neither the walk nor the export may raise the process's resident peak (`VmHWM`, reset through `/proc/self/clear_refs`) past a memory bound. The bounds are constants in `core/crates/test-support/src/conformance/cases/large_table.rs`.

The peak is the whole process's, so the case needs a process to itself. The PostgreSQL, MySQL, MariaDB, SQL Server, Oracle, ClickHouse, libSQL, Cassandra and ScyllaDB targets pass `docker: true` and run under cargo-nextest, which gives each test a process of its own. The `ci` nextest profile prints its times and memory for a passing run, so the job log keeps what the bounds are set from.

SQLite and DuckDB pass `docker: false`, so the case runs in the cargo suite, where `cargo test`, the package builders' runner, runs the tests of one binary in one process. It is a test target of its own, as `core/crates/drivers/sqlite/tests/large_table.rs`, which holds nothing else and includes the adapter from `tests/integration/sqlite_engine.rs`. A passing run there prints nothing; `cargo test -p tablepro-driver-sqlite --test large_table -- --nocapture` shows the numbers.

### Value corpus

`value_corpus_suite!` checks that real values read back as the grid shows them. Each driver's `core/crates/drivers/<engine>/tests/integration/value_corpus.rs` implements `ValueCorpusEngine` and invokes it:

```rust
tablepro_test_support::value_corpus_suite! {
    engine: PgEngine,
    docker: true,
}
```

The corpus is a list of `CorpusColumn`s: a column clause, values of it written as SQL, and the text each one shows, or NULL. It covers the engine's dates and times at their extremes and in other zones, high-precision and negative decimals at their scale, JSON, UUIDs, Unicode text, binary values and the engine's other common types. `value_corpus_reads_as_the_grid_shows` adds each column to a scratch table, inserts its values, and reads them back three times: through `read_page`, as a table tab reads a page, through `build_export` and `stream_read` behind a `DeclaredPrecisionSink`, as Export All reads one, and through an editor run of a plain SELECT. The export has to show what the page shows. Each value's text is `value_text` on the type of the column it came back in, the text the grid draws, `<unreadable type>` for a value the driver could not read, and every value that differs is listed in one failure, with a column the server refused. Where the two paths differ on purpose, the value says what each shows (`CorpusColumn::shows_apart`): a MySQL TIMESTAMP is an instant in a table tab and the server's wall time in the editor, and a PostgreSQL run shows the server's own text, as psql does. A value that shows the wrong text is a decoder bug: fix the decoder, never the corpus.

Every target runs it, the MySQL target on MariaDB as well, and SQLite's and DuckDB's run in the cargo suite.

### Export round trip

`round_trip_suite!` checks that a file the export writes, and rows the grid copies, load back with the same rows. Each driver's `core/crates/drivers/<engine>/tests/integration/round_trip.rs` invokes it with an engine that implements `ValueCorpusEngine` and `LargeTableEngine`:

```rust
tablepro_test_support::round_trip_suite! {
    engine: PgEngine,
    docker: true,
    near_limit: true,
}
```

- `csv_export_imports_back_as_the_same_rows` loads each corpus column into a table, exports it as CSV and imports the file into an empty copy, through `import_csv`, which runs the plan the import dialog runs. It does this under four pairings of export and import options that are meant to lose nothing: every delimiter, quoting always or where needed, LF, CRLF and CR line breaks, NULL written and read as `NULL`, and formulas left as they are. Row count and the text of every row have to match. A column of a kind `read_only_reason` names (bytes, arrays, spatial, variant and composite values) and a value `edit_text` gives no text for, such as a blob in a SQLite column typed by its values, have no CSV text the import reads back, so the SQL case covers them.
- `sql_insert_export_runs_back_as_the_same_rows` exports each corpus column as SQL INSERT into an empty copy and runs the file as the editor runs one: split by the engine's grammar and sent a batch at a time. Every value has to come back with the same text and of the same kind.
- `tsv_copy_pastes_back_as_the_same_rows` writes each corpus column's rows as the grid's Copy does, as tab-separated text and as the cells it offers beside the text (`CellsEncoder`), reads each as a paste does (`PastedTable`) and saves the rows into an empty copy as a table tab saves new ones (`plan_save`). Rows are compared in `id` order without the `id`, since a paste leaves an id the server numbers, such as SQLite's row id, to the server: by text for the text, and by text and kind for the cells, which keep how each value was stored. The columns and values the CSV case skips are skipped here too.
- `csv_export_near_the_import_limit_imports_back`, with `near_limit: true`, fills a table through `LargeTableEngine` so its CSV under the export defaults lands within 1 MiB under `MAX_CSV_FILE_BYTES`, imports it into an empty copy, and compares a hash of every row. ClickHouse passes `false`: its import sends values in the request URL, 8 KiB a statement, so such a file takes some 8,000 statements and longer than a case may run.

Each case has four minutes (`ROUND_TRIP_CASE_LIMIT`). Every target runs the suite, the MySQL target on MariaDB as well, and SQLite's and DuckDB's run in the cargo suite.

### Keyspace conformance

A key-value engine runs `keyspace_conformance_suite!` in place of the SQL suites, through `KeyspaceEngine`: how to start the server and connect, a route the case can drop (`FaultTransport`), the engine's commands that fill a key of each type, wait on a key, write a key and read a whole key, and how many commands the server holds waiting on a key. Redis's adapter is `core/crates/drivers/redis/tests/integration/conformance_engine.rs`:

```rust
tablepro_test_support::keyspace_conformance_suite! {
    engine: RedisEngine,
}
```

The cases: keys are listed with their types; a pattern is matched on the server; a listing stops at its limit and says so; every type reads in windows to its end with every entry; a missing key reads as none; a stopped command ends as cancelled within the cancel grace, the server lets it go, and the session runs again; a dropped run stops the command on the server; a statement timeout ends a waiting command as one the server stopped; a read-only connection refuses a write in the editor and in `stream_read` before it reaches the server; `stream_read` streams every row; a probe answers while a command waits; `close` is idempotent; and a dropped route reports `ConnectionLost` within the deadline plus the cancel grace. `keyspace_suite_matches_driver_capabilities` is never ignored and fails when the driver's `data_model` is not `KeyValue`. The engine also runs the TLS suite.

### Document conformance

A document engine runs `document_conformance_suite!` in place of the SQL suites, through `DocumentEngine`: how to start the server and connect, a route the case can drop, the engine's statements that fill a collection, never end, and read while writing, and how many operations the server is running under a marker. MongoDB's adapter is `core/crates/drivers/mongodb/tests/integration/conformance_engine.rs`:

```rust
tablepro_test_support::document_conformance_suite! {
    engine: MongoEngine,
}
```

The cases: collections are listed in their database; fields become columns with the key first; pages read every document in order; a filter and a sort are read on the server; a field edit saves and reads back; a save on a document that is gone changes nothing; a save that fails at its second step keeps the first, reported as partly applied; an insert and a delete land; a read-only connection refuses a save, an editor write, a read that writes and an export that writes before sending; a stopped statement ends and the session runs again; a stopped workspace read ends, the server lets it go and the connection reads again; a dropped run stops the statement; a timed-out statement is stopped by the server; an editor result keeps the row limit; `stream_read` streams every document; a probe answers while a statement runs; `close` is idempotent; and a dropped route reports `ConnectionLost`. `document_suite_matches_driver_capabilities` is never ignored and fails when the driver's `data_model` is not `Document`. MongoDB runs the suite twice, on a direct route and on a forward, where the driver's relay carries every page and save, and also runs the TLS suite.

### TLS conformance

Every network driver's `core/crates/drivers/<engine>/tests/integration/tls.rs` also runs `tls_conformance_suite!` against a TLS-only server built from `TestPki`:

```rust
tablepro_test_support::tls_conformance_suite! {
    engine: PgTlsEngine,
    client_identity: true,
}
```

The adapter (`TlsConformanceEngine`) gives the issuing and the unrelated CA file, the name on the server certificate and the error category a plaintext connect gets. The cases: Verify full with the issuing CA connects; with an unrelated CA it reports `UnknownIssuer`; with the wrong server name it reports `NameMismatch`; Require connects without a CA, and a CA file with Require is refused as a `ConfigError::CaFileUnsupported` before anything is sent; Disable against the TLS-only server is refused, as `ServerRequiresTls` where the engine reports it as a TLS failure; against the same server started with a self-signed certificate (`start_self_signed`), Verify full on the system store alone reports `UnknownIssuer`, and trusting the server's own certificate (`server_certificate_file`) as the CA file connects. `client_identity: true` adds a case where the server requires the client certificate, through `ClientIdentityEngine`; SQL Server passes `false`. An engine whose server asks every client for a certificate or none names a second engine for that case with `identity_engine:`, as the Cassandra driver does, so the other cases run against a server that asks for none. MongoDB runs the suite twice, on a direct route, where the driver's relay does TLS with a CA file and the client library without one, and on a forward, where the relay always does. SQL Server adds its strict (TDS 8.0) cases in `tests/integration/strict.rs`: Strict reaches TDS 8.0 on 2025 and is refused as `ServerRefusedStrict` by 2017, 2019 and 2022, which on Linux closes a strict login, it checks the issuer, the name and a self-signed certificate as Verify full does, and against a 2025 server that requires it a TDS 7.4 login is `ServerRequiresStrict`. Every case needs Docker, and `tls_suite_flags_match_driver_capabilities` checks the flag against the driver's TLS capabilities without it.

### Ignore reasons

Three reasons are allowed:

- `#[ignore = "requires docker"]` for testcontainers suites.
- `#[ignore = "requires a Secret Service"]` for tests that talk to a keyring.
- `#[ignore = "requires a SQL Server on this Windows machine"]` for the SQL Server driver's integrated login through SSPI (`tests/integration/windows_server.rs`). SQL Server installs on x64 Windows only, so `core.yml`'s `sql-server-windows` job runs them on `windows-2025`: `tests/windows/sql-server.ps1 -Install` sets up SQL Server 2022 Express with a self-signed certificate, the `sspi` tests sign in over TDS 7.4 and strict TLS, `-ForceStrict` turns on Force Strict Encryption, and the `force_strict` test checks that a TDS 7.4 login is refused and a strict one gets in. `-NamedInstance` adds a second server, `.\TABLEPRO`, and SQL Server Browser for the `named_instance` tests. The runner is in no domain, so SSPI signs in with NTLM.
- `#[ignore = "requires a tablepro-cloud stack"]` for the account's tests against a running backend ([below](#tablepro-cloud-stack)). They live in a `cloud_stack` test binary or module, which nextest's default filter in `.config/nextest.toml` leaves out, so the Docker jobs' `--run-ignored only` never picks them up.

The workspace denies `clippy::ignore_without_reason`, so a bare `#[ignore]` fails the build.

### Running the docker tests

CI runs one job per package with docker tests:

```bash
cargo nextest run --locked --profile ci -p tablepro-driver-mssql --run-ignored only
```

`.config/nextest.toml` puts each package that has Docker tests in a test group with one thread, and for the app only its integration targets and the large-catalog case, so the tests of one suite never compete for a container. Its default filter leaves out three SQL Server tests that need tiberius#459 ([sql-server.md](drivers/sql-server.md#stops-and-timeouts)). The `ci` profile writes a JUnit report to `target/nextest/ci/junit.xml` and kills a test that runs past five minutes, so a hang fails with the test's name.

A new package with Docker tests gets a test group and an override in `.config/nextest.toml`, and an entry in the `integration` matrix of `.github/workflows/build-linux.yml`.

Locally, with [cargo-nextest](https://nexte.st/) installed:

```bash
cargo nextest run -p tablepro-driver-postgres --run-ignored only
```

meson and distro builds use cargo test, which works too:

```bash
cargo test -p tablepro-driver-postgres -- --ignored --test-threads=1
```

The MongoDB seed-list and replica-set tests also need public DNS and host port 27017 free: they reach the MongoDB driver specification's records under `test.build.10gen.cc`, which point at `localhost:27017`.

### Files from tablepro-cloud

The core keeps copies of three tablepro-cloud files: `core/crates/cloud-api/openapi/v2.openapi-3.0.json`, the `/v2` document its `build.rs` generates the client from, and `core/crates/account/tests/data/entitlement_vectors.json` and `license_vectors.json`, the vectors the entitlement and license checks run against. tablepro-cloud is private and CI cannot reach it, so they are copies, never links. From the repository root, refresh them from a tablepro-cloud checkout:

```bash
core/scripts/update-cloud-api.sh ~/src/tablepro-cloud   # without an argument, the checkout beside this repository
```

It prints the tablepro-cloud commit, for the commit message. Then build and run the tests of `tablepro-cloud-api` and `tablepro-account`, and the stack tests below against a stack of that commit.

### tablepro-cloud stack

Two test binaries run against a running tablepro-cloud, such as the stack its `make e2e-stack PRODUCT=tablepro` starts: `core/crates/account/tests/cloud_stack.rs`, the account, and `core/crates/sync/tests/cloud_stack/`, a team whose library is encrypted ([below](#encrypted-team-rehearsal)). Both sign in through the real OAuth flow and share `core/crates/account/tests/way_in/`, which holds a machine, a person and their browser. The browser steps, `core/crates/account/tests/browser/portal.cjs`, are Puppeteer driving a headless Chrome: it signs in to the portal with the code from the stack's fake mail server, then does one step:

- `approve`: gives the account a Pro license (tier `starter`) the way the e2e seed does when asked, and licensed devices of its own with `TABLEPRO_CLOUD_SEED_DEVICES`, the first with an offline file valid 30 days; then approves the app's sign-in on the confirmation screen. The redirect reaches the account's loopback listener as from a desktop browser, or, with `TABLEPRO_CLOUD_CALLBACK_FILE`, is written to that file for the test to send itself.
- `remove-device`: removes the machine from the portal's Devices page.
- `offline-file`: makes an offline file for `TABLEPRO_CLOUD_MACHINE_ID` through the portal's API, as its Devices page does, into `TABLEPRO_CLOUD_OUTPUT`.
- `remove-member`, `member-role`, `transfer-team`: removes `TABLEPRO_CLOUD_MEMBER_EMAIL` from the team `TABLEPRO_CLOUD_TEAM`, gives them the role `TABLEPRO_CLOUD_MEMBER_ROLE`, or makes them its owner, through the portal's API.
- `call`: sends each `METHOD path` line of `TABLEPRO_CLOUD_CALLS` from the signed-in portal and writes what each answered to `TABLEPRO_CLOUD_OUTPUT`.

The tests also change the stack's database through `core/crates/account/tests/browser/seed.cjs`, which needs no browser and writes what tablepro-cloud's `web/e2e` seed writes. Each step takes `TABLEPRO_CLOUD_EMAIL`, which the test sets:

- `unverify`: clears the account's email verification.
- `team`: makes a team the account owns, with the account and each `address [role]` line of `TABLEPRO_CLOUD_MEMBER_EMAIL` seated on a Team license of 5 seats.
- `end-plan`: ends that team's license.
- `team-links-off`: turns public links off for the team the account owns, as `PUT /api/teams/{team_id}/sharing` does.

The cases cover a licensed sign-in with a restart, a refresh and a sign-out whose token the server then refuses; a free account without a keyring; a fourth machine told `device_limit_reached` with the three that hold the license; a machine over the limit that removes a holder in place and gets the license, while the holder with an offline file, which `device_limit_reached` names with its `offline_until`, is refused with `offline_file_active`; a second sign-in, which revokes the first one's token; a device removed in the portal, which signs the account out at its next refresh; and the profile and devices of an account, with an offline file the portal made unlocking a machine that never signed in, without opening its keyring.

The share link cases cover a Free account that holds five links and is refused a sixth and every Pro option; an account whose email is not verified, which is told so and shares nothing; a Pro link behind a password, which opens with it, keeps every digit of its numbers and takes a report, while a report without a Turnstile token is refused; and a seated team member's team link, which counts outside the member's own limit until the team turns public links off.

The Free account's share case lists each link's URL, which the server builds only with a `share-token` key. `make e2e-stack` makes none: run `openssl rand -base64 32 > web/e2e/.stack/tablepro/keys/share-token.1` in the clone, then restart the server with `server.mjs stop` and `server.mjs start`.

Both test binaries refuse to start when the account page, the API, the mail server or the database is not on this machine, and they and the scripts refuse a database whose name does not start with `tablepro_cloud_e2e_`, which is the name the stack gives it: a localhost address can be a tunnel.

They read the stack from the environment:

| Variable | Value |
|---|---|
| `TABLEPRO_CLOUD_ACCOUNT_URL`, `TABLEPRO_CLOUD_API_URL` | The issuer and the `/v2` base, such as `http://account.localhost:5284` and `http://api.localhost:5284/v2` |
| `TABLEPRO_CLOUD_ENTITLEMENT_KEY` | The `x` of the stack's entitlement signing key, base64url |
| `TABLEPRO_CLOUD_EMAIL_DOMAIN` | The domain of the accounts the tests make, so runs never share one |
| `TABLEPRO_CLOUD_MAIL_URL` | The fake mail server that keeps the sign-in emails |
| `TABLEPRO_CLOUD_DATABASE_URL` | The stack's database, for the license grant, the seeded devices and `seed.cjs` |
| `TABLEPRO_CLOUD_REPORT_TOKEN` | A Turnstile token the stack's siteverify passes for the `share_report` action, for the report case |
| `TABLEPRO_CLOUD_CHROME` | A Chrome or chrome-headless-shell binary |
| `NODE_PATH` | Where `puppeteer` and `pg` are installed |
| `TABLEPRO_CLOUD_REPO` | The tablepro-cloud clone whose stack runs, for the rehearsal, which kills and starts its server |
| `E2E_PORT`, `E2E_DATABASE_URL` | For the rehearsal, as the stack was started with them, when it was |
| `TABLEPRO_CLOUD_SERVER_ROLE` | The database role the rehearsal's server signs in as; the stack's own when unset |
| `TABLEPRO_CLOUD_PG_DUMP` | A `pg_dump` at least as new as the stack's Postgres, with its `pg_restore` beside it, for the rehearsal; those on the path when unset |

```bash
cargo test -p tablepro-account --test cloud_stack -- --ignored --test-threads=1
cargo test -p tablepro-sync --test cloud_stack -- --ignored --test-threads=1
```

The app has one case of its own, in `linux/crates/app/src/ui/preferences_dialog/account_page.rs`: Sign In on Preferences > Account, through the page's own code, against the same stack, until the page shows the plan and this computer, then Sign Out. It needs the cargo suite's variables and a display, and the browser step hands back the redirect, so Chrome and the app need not share a loopback:

```bash
GSK_RENDERER=cairo GTK_A11Y=test GDK_BACKEND=x11 xvfb-run -a dbus-run-session -- \
  meson devenv -C _build cargo test -p tablepro --lib -- --ignored the_page_signs_in
```

No CI job runs them. They never point at a production host.

#### Encrypted team rehearsal

`core/crates/sync/tests/cloud_stack/` runs three accounts of one team, each with its own folder, account, keys, state file, Team Library store and `ServiceSync`, over the real server and Postgres.

- `story.rs`: a library an old app wrote, encrypted, edited, with a member confirmed and removed and two lost computers, to the end of the plan.
- `faults.rs`: the start, the conversion and two key changes cut off, with their answers lost or the app gone, and the server killed between two requests.
- `restored.rs`: a server that says the encryption is off, then one restored from a `pg_dump` of before it with a new sync epoch, and turning it on again. The server names one team in `SEALED_LIBRARY_TEAMS`.
  - A computer that saw the team encrypted sends nothing until the encryption is on again. That holds for one that signed in after the backup and has to sign in again.
  - A computer signed in after the restore, and an old app, know nothing of the encryption and sync in the clear until the owner turns it on again. The test shows this as it is ([0152](decisions/0152-team-library-items-go-up-sealed-under-the-team-key.md)). The owner is then asked to keep or remove what they wrote.
- `restored_approvals.rs`: computers of one person after a restore. One waited for approval through two restores, and one was approved after the backup. Each gets in by asking or with the recovery key, and an edit that waited there goes up. A restart of the app in between sends nothing. When the backup is older than the keys a waiting computer read, the computer that has them puts them back, or signing out and in on the waiting one is the way in.
- `recovered.rs`: the owner uses the recovery key with no restore in it. Teammates go on reading an encrypted library, or the shared passwords of one that is not encrypted. The team's key changes, and the owner's new computer sends what is sealed with it, only once everyone is confirmed there again.
  - A second recovery during that wait, or another computer approved in it, takes the confirmations over. The one approved sends the key change again when its push was cut.
  - A computer the owner had before confirms nobody there. It changes the key by hand, or follows the one that used the recovery key.
  - The server goes back to a backup during the wait, or just before the recovery. What the recovery made is put back, and the team's key still changes once.
  - The backup is older than the sign-in on the new computer too: the owner signs in there again and uses the recovery key a second time. Nobody stops, everyone reads everything, and what waited goes up.
  - The backup loses two key changes the teammates saw: they stop. Replacing the recovery key brings them back, and the owner saves the items and passwords again. A teammate's edit of one, made before that, becomes a question.
- `off_meanwhile.rs`: a computer of the owner's that is off while the account's keys change twice. One that was kept takes the new keys. One left out says so and gets in when it is approved again.
- `out_of_the_team.rs`: the computer the owner recovered on is lost before a pass gave the team's key to the new account keys, so a second recovery opens nothing of the team ([0108](decisions/0108-a-device-new-to-a-team-joins-at-the-version-its-account-holds-now.md)). A member made admin, or a new recovery key, lets the owner back in, and what waited goes up. On a computer that is kept, a later pass makes a failed first one good.
- `conversion.rs`: what blocks the start, a pause, Keep and Remove, the team changing owner during it so the new owner's app converts the rest, and a teammate's edit against a push on its way.
- `people.rs`: an editor nobody confirmed, a role taken and given back, an owner's second computer, and a member who leaves while only an editor is there to change the key.

After each step `team.rs` checks:

- Everyone who should read the library sees every item with its whole `fields`, and so do the server's rows, opened with that person's account keys.
- Someone who should not sees nothing. Their account keys open none of the rows sealed since, through any wrap or ring the server holds, and no wrap of a later team key names them. `in_hand.rs` tries this with the key crate alone, so no rule of the sync engine stands in its way.
- No table of the database and no `pg_dump` of it holds a word of the library, in the clear, in hex or in base64 (`core/crates/account/tests/browser/database.cjs`).

To run it with the server on tablepro-cloud's limited app role, run its `deploy/postgres/split-roles.sql` on the stack's database and set `TABLEPRO_CLOUD_SERVER_ROLE` to `<database>_app`. The stack's database then needs an owner that is no superuser, and `TABLEPRO_CLOUD_DATABASE_URL` a superuser, who restores the backup.

It does not cover:

- a real keychain: `FakeDeviceStore` stands in for it;
- the scheduler and the server's change signal: the test asks for each pass;
- any screen of an app, and a real old build: `old_app.rs` sends that build's requests;
- a killed app process: the test drops the engine and opens its files again;
- the server killed inside a request or a transaction;
- a server that lies about members or keys: `core/crates/sync/tests/team_keys/hostile.rs` and `core/crates/sync/tests/account_keys/hostile.rs` have most of those, and `core/crates/sync/tests/core_engine/` the rest;
- a connection's change refused: every approval is accepted;
- comparing the words when a member is confirmed: the test confirms by account;
- resetting an account and restarting a team key;
- a search for keys: only words of the library and its secrets are searched for;
- an SSL key passphrase and a driver's own secret fields. The database password, the SSH password and the SSH code's secret are covered, and an SSH key passphrase that must never go up;
- a conversion blocked by a stopped device or an owner without the key;
- the WAL, dead rows and the server's logs.

`core/crates/account/tests/browser/server.mjs` starts the server again on its own, so stopping the stack leaves that one running. Stop it with `node core/crates/account/tests/browser/server.mjs stop`, which checks that the listener is that stack's server.

### Server releases

A fixture starts its engine's default release unless the engine's variable names another:

| Variable | Releases | Default |
|---|---|---|
| `TABLEPRO_TEST_POSTGRES` | 10, 11, 12, 13, 14, 15, 17, 18 | 17 |
| `TABLEPRO_TEST_COCKROACH` | 25.4, 26.4 | 26.4 |
| `TABLEPRO_TEST_MYSQL` | 8.0, 8.4, 9.7 | 8.4 |
| `TABLEPRO_TEST_MARIADB` | 10.11, 11.4, 12.3 | 11.4 |
| `TABLEPRO_TEST_MSSQL` | 2017, 2019, 2022, 2025 | 2022 |
| `TABLEPRO_TEST_ORACLE` | 11, 18, 21, 23 | 23 |
| `TABLEPRO_TEST_CLICKHOUSE` | 26.3, 26.8 | 26.8 |
| `TABLEPRO_TEST_LIBSQL` | 0.24 | 0.24 |
| `TABLEPRO_TEST_CASSANDRA` | 4.0, 5.0 | 5.0 |
| `TABLEPRO_TEST_SCYLLA` | 2025.1, 2026.1 | 2026.1 |
| `TABLEPRO_TEST_REDIS` | 7.4, 8.10 | 8.10 |
| `TABLEPRO_TEST_MONGO` | 7.0, 8.0 | 8.0 |
| `TABLEPRO_TEST_ETCD` | 3.5, 3.6 | 3.6 |
| `TABLEPRO_TEST_KAFKA` | 3.9, 4.0 | 4.0 |
| `TABLEPRO_TEST_INFLUXDB` | 2.6, 2.7 | 2.7 |
| `TABLEPRO_TEST_TRINO` | 476 | 476 |
| `TABLEPRO_TEST_SURREALDB` | 2.0, 2.7 | 2.7 |
| `TABLEPRO_TEST_QDRANT` | 1.11, 1.12 | 1.12 |
| `TABLEPRO_TEST_MEMCACHED` | 1.6 | 1.6 |
| `TABLEPRO_TEST_OPENSSH` | 9.9, 10.3 | 10.3 |

`core/crates/test-fixtures/src/fixture_image.rs` pins each release's image, and each engine's version type (`PostgresVersion`, `CockroachVersion`, `MysqlVersion`, `MariadbVersion`, `MssqlVersion`, `OracleVersion`, `ClickHouseVersion`, `LibsqlVersion`, `CassandraVersion`, `ScyllaVersion`, `RedisVersion`, `MongoVersion`, `EtcdVersion`, `KafkaVersion`, `InfluxVersion`, `TrinoVersion`, `SurrealVersion`, `QdrantVersion`, `MemcachedVersion`, `OpenSshVersion`) reads its variable through `ServerVersion::selected`. An empty value picks the default; a release the fixtures do not pin fails the fixture with the ones they do. PostgreSQL 10 to 13 are past end of life and stay for `every_read_and_a_save_work_before_14`, which starts each of them, and for the session's connect test on 12.

The `integration` job runs each driver's suite on the defaults on every Linux change. The nightly's `integration-releases` job runs it once more for each other release: PostgreSQL 14 with CockroachDB 25.4, PostgreSQL 15 and 18, MySQL 8.0 with MariaDB 10.11, MySQL 9.7 with MariaDB 12.3, SQL Server 2017, 2019 and 2025, Oracle 11.2, 18 and 21, ClickHouse 26.3, Cassandra 4.0 with ScyllaDB 2025.1, Redis 7.4, MongoDB 7.0, and OpenSSH 9.9 for `tablepro-ssh`. The README's [supported servers](../../linux/README.md#supported-servers) table says why those releases and not others. A test that checks the server's version reads it from the fixture (`PostgresFixture::version`, `CockroachFixture::version`, `MysqlFixture::server_version`, `MssqlFixture::version`, `OracleFixture::version`, `ClickHouseFixture::version`, `LibsqlFixture::version`, `CassandraFixture::server_version`, `RedisFixture::version`, `MongoFixture::version`, `OpenSshFixture::version`), never from a literal, so it holds on every release.

Locally, set the variables for the run:

```bash
TABLEPRO_TEST_MYSQL=8.0 TABLEPRO_TEST_MARIADB=10.11 cargo nextest run -p tablepro-driver-mysql --run-ignored only
```

A new release gets its image in `fixture_image.rs`, a variant in its version type, an `integration-releases` entry in `.github/workflows/build-linux.yml` and a row in the README table. A release past its vendor's end of life loses all four, except PostgreSQL 10 to 13, which keep their image and variant for the old-release test.

### Docker or Podman

Upstream CI uses Docker. Fedora ships Podman instead, and on Debian it is the easier install; either way, point testcontainers at Podman's rootless socket:

```bash
sudo dnf install -y podman   # or: sudo apt install -y podman
systemctl --user enable --now podman.socket
export DOCKER_HOST=unix:///run/user/$(id -u)/podman/podman.sock
cargo nextest run -p tablepro-driver-postgres --run-ignored only
```

Do not bother with `TESTCONTAINERS_RYUK_DISABLED`. That is a testcontainers-java / go setting; the Rust crate has no Ryuk reaper and stops each container when its handle drops.

Every fixture starts its container through `tablepro_test_fixtures::start_container`, which takes a closure that builds the request and, when pulling the image failed, builds and starts it again, up to three times 5 seconds apart. testcontainers pulls once, and Docker Hub sometimes ends a pull early ("bytes remaining on stream"), which failed every test that needed the image. A test that starts a container of its own goes through it too.

`TABLEPRO_TEST_DOCKER_HUB_MIRROR` names a registry that mirrors Docker Hub, as a Docker daemon's `registry-mirrors` does. Before each start, `start_container` pulls a Docker Hub image the machine lacks through it, `postgres:17-alpine` as `<mirror>/library/postgres:17-alpine`, and tags it with its Docker Hub name. When that pull fails, testcontainers pulls from Docker Hub as before. An image from another registry, such as SQL Server's, never goes through it. CI sets `mirror.gcr.io` (`.claude/rules/ci.md`, Writing workflow and lint code).

`curl --unix-socket "${DOCKER_HOST#unix://}" http://localhost/_ping` should print `OK` before you run the suite. `--unix-socket` takes a filesystem path, so the `unix://` prefix has to come off.

A test that panics hard can still leave a container behind. `podman container prune` clears them.

Tests run inside a container reach the fixtures through the bridge gateway, such as `172.17.0.1`, which the test certificate does not name. A Verify full case on a direct route where the driver takes no server name override there (MySQL, MongoDB, and the system trust tests) then fails with `NameMismatch`. CI runs the suites on the runner itself, where the fixtures answer on `localhost`.

## The merge

`core/crates/live-text/tests/merge/` plays 2 to 8 people on a simulated server. Batches come late, get lost or arrive twice, people go offline, crash and join late, and some runs have a broken app in them. In the end every device has to have the text that `slow.rs` builds from the log. That second version shares no merge code with the crate. Devices crash through `State::write` and `State::read`, and in some runs every letter typed is a different one, so a letter that is lost or there twice shows.

`tests/small/` builds the crate's sources again with limits of 9 batches, 3 edits and 200 bytes, and plays the same runs. There batches come back and sending stops all the time, and the server sometimes numbers a batch it should refuse. A new limit goes into both lists.

One seed drives a run. A run that fails prints its seed:

```bash
LIVE_TEXT_SEED=1234 cargo test --locked -p live-text --test merge every_device_ends_with_the_text
LIVE_TEXT_RUNS=1000000 cargo test --locked --release -p live-text --test merge over_many_runs -- --ignored --nocapture
cargo test --locked --release -p live-text measure -- --ignored --nocapture --test-threads=1
```

A seed that failed in `tests/small/` needs `--test small`. The second line plays seeds from 1,000,000 on, or from `LIVE_TEXT_FROM`. The third prints how long a merge, a join and the worst batches take. Fix a seed that failed by adding a small test of its own, since the next change to the simulator gives every seed another run.

What reads a message or a stored state also has fuzz targets, `messages` and `session`:

```bash
cd core/crates/live-text && ASAN_OPTIONS=quarantine_size_mb=16 cargo +nightly fuzz run session -- -rss_limit_mb=512 -max_total_time=600
```

Without that option AddressSanitizer keeps up to 256 MB of freed memory, and the run stops with a false out-of-memory.

## Key vectors

`core/crates/keys/vectors/` has a JSON file for each part of the encryption. A case has a name, an `op`, its inputs, and either its outputs or the error a client gives. All random inputs are drawn from the case's name, so the files come out the same each time. After a change to `core/crates/keys/src/vectors/`, write them again:

```bash
core/crates/keys/scripts/update-vectors.sh
```

A case that changed in a file nobody meant to touch means that stored data no longer opens.

`live.json` has the messages of live editing ([0164](decisions/0164-people-edit-a-vault-s-query-together-and-the-server-orders-the-edits.md#encryption)). The cases under `logs` give a list of numbered batches and what each one counts as. Those under `window` number one batch 501 and 502 times, which is where it gets too old. `core/crates/keys/fuzz/fuzz_targets/live.rs` plays logs with changed batches against a device that was there, one that is stored and read back, and some that joined later, and all have to agree. Run it as the ones of [the merge](#the-merge), from `core/crates/keys`.

## The script planner

`core/crates/core/tests/script_corpus.rs` holds the planner's fixtures, by grammar:

- A named case for each rule an engine's client follows: dollar quotes and `BEGIN ATOMIC` bodies, a procedure with `DELIMITER` and one without, trigger bodies, `GO` with a count, heredocs, `#` and `//` comments, backslash escapes with the setting on and off, mongosh statements that end at a line break unless the next line goes on with `.`, and text left open, which keeps the statements before it.
- `lexer_matches_sqlparser_where_engines_agree` checks the semicolons the lexer finds in `AGREED_CASES` against sqlparser's tokenizer, on cases where sqlparser reads the text as the engine does.
- A proptest runs every grammar over random text with multibyte characters: the tokens cover the text with no gap, every range ends on a character boundary, and batches never overlap.

`core/crates/drivers/sqlite/tests/script_plan_matches_sqlite3_complete.rs` checks every prefix of a SQLite corpus against SQLite's own `sqlite3_complete`. A new rule gets a named case, and a place in `AGREED_CASES` when sqlparser reads it the engine's way.

The real servers run scripts in tests ignored with `requires docker`: MySQL and MariaDB create a trigger and procedures with and without `DELIMITER` (`create_trigger_and_procedure_in_session`), SQL Server runs `GO` batches past a failed one (`go_batches_run_in_order_and_continue_after_an_error`), and PostgreSQL splits with backslash escapes once `standard_conforming_strings` is off (`standard_conforming_strings_off_splits_with_backslash_escapes`).

## Coverage

No job collects coverage, and there is no coverage threshold.

## Mocking

Avoid mock objects. We do not mock drivers, the filesystem, or `tokio::time`. Either use a real implementation (testcontainers, `tempfile`, `tokio::time::pause`) or extract the logic to a pure function and test that. The fakes in `tablepro-test-support` are not mocks: they implement the driver contract and keep its rules, so the code under test meets what a conforming driver does, and each real driver runs the conformance suites against its own server.

If a test cannot be written without a mock, the design is wrong. Refactor before writing the mock.
