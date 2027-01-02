# StarRocks

Driver id `starrocks`, served by the MySQL crate `core/crates/drivers/mysql` as a flavour (`StarRocksDriver`), not a crate of its own. StarRocks speaks the MySQL wire, so it reuses the same sqlx connection, deadpool workspace pool and relay as MySQL. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

The default port is 9030, the frontend's MySQL-protocol query port.

## The flavour

A StarRocks frontend answers `VERSION()` with a plain MySQL number, so it cannot be told from MySQL by its banner. The engine is its own driver in the connect dialog, so `StarRocksDriver` pins `MySqlFlavour::StarRocks` on the endpoint (`with_expected_flavour`) instead of detecting it. The driver reads the real version from `current_version()`. The pool, the stop and the catalogue SQL are the MySQL path; the flavour changes the wire protocol, how a value is written, where the row identity comes from, and which tables are editable, all below.

Listed under the Analytical family (`EngineCategory::Analytical`). A database name is not required: StarRocks connects with no default database.

## The text protocol

A StarRocks frontend loses prepared statements: a fresh `COM_STMT_PREPARE`/`COM_STMT_EXECUTE` fails with "Not Found prepared statement" about one time in five, even on one connection running serially and with no statement caching. So the driver runs every read, write, count and catalogue query over the text protocol (`COM_QUERY`) and decodes the text result set. MySQL and MariaDB keep the binary prepared path.

The text protocol carries no parameters, so every value is written into the SQL as a literal. `SqlDialect::inlines_values()` and `takes_parameters()` are the StarRocks-only switches that make the statement builders and the app-SQL layer inline instead of bind. A StarRocks statement that still reaches the text path with a bound parameter is a build bug: the driver errors rather than drop the parameter and read or write the wrong rows.

A string or JSON value is written as a quoted literal with backslash escapes, not `X'..'`. StarRocks cannot cast `X'..'` to a JSON column, and it honours backslash escapes in any `sql_mode`.

Because every value is inlined, it appears verbatim in the server's audit log, where a bound parameter would not.

## Session setup

StarRocks does not know the InnoDB session variables and has no read-only transaction, and a rejected session statement fails the whole login, so a workspace or editor session sends only:

- `SET NAMES utf8mb4`
- `SET query_timeout = <seconds>` when the workspace sets a statement timeout

It does not send `SET SESSION TRANSACTION READ ONLY`, `lock_wait_timeout`, `innodb_lock_wait_timeout` or the `sql_mode` statement MySQL pins.

## TLS

Same as MySQL: `Disable`, `Prefer` (the default), `Require`, `VerifyFull`, with a CA file and a client certificate. sqlx dials and verifies the same host, so a server name other than the one dialled works only over an SSH forward to a socket (`ServerNameOverride::SshForwardOnly`).

## Read-only

`ReadOnlyEnforcement::ClientGuard`. StarRocks has no read-only session to open, so the app's own check of each command is the only thing between the user and a write. A read-only workspace refuses saves in the write path before anything is sent (`precheck`), and a read-only editor tab refuses a write by that same check, not by the server.

## Reaching outside the database

The FILES table function reads external object storage (S3, HDFS, Azure), and LOAD opens a Broker Load from it. Both count as reaching outside the database (`reaches_outside_database`), so the MCP server holds them for a person to run.

## Stops and timeouts

`query_timeout` bounds every statement, in whole seconds up to 259200 (three days); StarRocks has no "no limit", so a lifted bound becomes that ceiling. A stop is `KILL QUERY <connection id>` on a control connection over the same route, as in MySQL (`StatementStop::Server`, `StopDelivery::OutOfBand(StopScope::Connection)`).

Error numbers are MySQL's, so they map through the MySQL path.

## Writes

`WriteAtomicity::StatementByStatement` for row and schema changes: StarRocks has no multi-statement transaction before 3.5, so a save is reported one statement at a time and is neither atomic nor reversible. When the second of two statements fails, the first is already committed, and the save reports it as written. `resolve_commit` answers `Unresolvable`, since the server keeps no record once the session is gone.

Only a PRIMARY KEY table edits in the grid. The grid edits a row by its row identity, and StarRocks keeps no `information_schema.STATISTICS` row for its key, so the driver takes the key from each column's `COLUMN_KEY` (`PRI`). A UNIQUE, AGGREGATE or DUPLICATE table, or any table with no primary key, has no identity, so the grid does not edit its rows, the rule every engine follows on Windows and Linux.

A StarRocks INSERT on a PRIMARY KEY table replaces the row whose key is taken, so the driver declares `InsertConflict::ReplacedWhenKeyed`: a save or an import probes the key first and writes only when no row holds it, which keeps an import from overwriting a row without a word. A key column a row or an import row leaves out falls to its literal default for the probe, so the whole key is probed even when the file writes only part of it. A key left to the server, an auto-increment column or one with no default, has no value to probe before the insert, so that insert is unguarded; a written value can still collide with a generated one later, which no probe catches. A key the server computes, such as a `uuid()` or `CURRENT_TIMESTAMP` default, cannot be named in a probe, so the insert is refused. The probe holds within one save, so two rows with the same key do not overwrite each other and a delete then a re-insert of one key run in order. A keyless table has no key to collide, so an import writes every row in one batch; a UNIQUE or AGGREGATE table merges those rows by its own key, which the import does not guard.

`Capabilities::exact_row_counts` is false: StarRocks does not report a reliable affected-row count, so a save is confirmed with a follow-up key probe, not the row count.

## Structure

The structure tab is read-only for StarRocks: `SqlDialect::ddl()` returns `None`. StarRocks DDL is OLAP-shaped (`DISTRIBUTED BY`, table models, materialized views), which the MySQL `ALTER TABLE` grammar does not write. A table's columns, keys and `SHOW CREATE TABLE` still read for viewing.

## Limits

The row-limit rule is MySQL's: `SET SESSION sql_select_limit` caps a workspace read and an editor run, and one row past the limit tells a cut result from one that ended exactly at the limit.

## Verified against a live server

A smoke test (`tests/integration/starrocks_smoke.rs`) runs the driver against `starrocks/allin1-ubuntu`, and the nightly CI boots the same image. It walks every catalogue read, the grid read/filter/count, a bulk export, writes on a primary-key table, and EXPLAIN, and fails if a supported operation raises a server or protocol error. `starrocks_pk_editing` covers the edit path: insert, update and delete on single and composite keys with escaping-heavy and JSON values, read back byte for byte. `starrocks_reads_a_filter_value_as_text` reads a grid filter value as an escaped literal, so a wildcard in the value matches itself and a value of SQL punctuation matches nothing. `starrocks_pages_and_reads_each_value_kind` pages a primary-key table by a keyset and reads a float, a date, a binary value and the driver's own `--` and `/*! */` comments. `starrocks_guards_inserts_by_their_full_key` proves the probe holds within one save and on an import: two rows with the same key, a delete and a re-insert of one key, a key left to its literal default, an auto-increment key the server fills unprobed, a `uuid()` key default refused, and an import that writes only a value column while the key falls to its default.

What the walk found:

- Indexes and foreign keys read `information_schema.STATISTICS` and `KEY_COLUMN_USAGE` and come back empty; the row identity comes from `COLUMN_KEY` instead.
- Server Processes is unsupported and refuses cleanly: StarRocks serves no MySQL process list.
- `information_schema.COLUMNS` reads with the MySQL column list, `NULL AS SRS_ID` included.

There is no `tablepro-test-fixtures` StarRocks fixture, so the shared conformance suites (connection, DDL, large-table) do not run on it.
