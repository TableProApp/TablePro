# StarRocks

Driver id `starrocks`, served by the MySQL crate `core/crates/drivers/mysql` as a flavour (`StarRocksDriver`), not a crate of its own. StarRocks speaks the MySQL wire, so it reuses the same sqlx connection, deadpool workspace pool and relay as MySQL. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

The default port is 9030, the frontend's MySQL-protocol query port.

## The flavour

A StarRocks frontend answers `VERSION()` with a plain MySQL number, so it cannot be told from MySQL by its banner. The engine is its own driver in the connect dialog, so `StarRocksDriver` pins `MySqlFlavour::StarRocks` on the endpoint (`with_expected_flavour`) instead of detecting it. Everything else, the pool, the stop, the catalogue reads and the grid, runs the MySQL path, and the flavour only changes what differs.

Listed under the Analytical family (`EngineCategory::Analytical`). A database name is not required: StarRocks connects with no default database.

## Session setup

StarRocks does not know the InnoDB session variables and has no read-only transaction, and a rejected session statement fails the whole login, so a workspace or editor session sends only:

- `SET NAMES utf8mb4`
- `SET query_timeout = <seconds>` when the workspace sets a statement timeout

It does not send `SET SESSION TRANSACTION READ ONLY`, `lock_wait_timeout`, `innodb_lock_wait_timeout` or the `sql_mode` statement MySQL pins. Generated string literals go as the hex of their UTF-8 bytes, so they read the same whatever `NO_BACKSLASH_ESCAPES` is.

## TLS

Same as MySQL: `Disable`, `Prefer` (the default), `Require`, `VerifyFull`, with a CA file and a client certificate. sqlx dials and verifies the same host, so a server name other than the one dialled works only over an SSH forward to a socket (`ServerNameOverride::SshForwardOnly`).

## Read-only

`ReadOnlyEnforcement::SessionDefault`. A read-only workspace refuses saves in the write path before anything is sent (`precheck`). StarRocks sends no session statement to hold the connection read-only, so a read-only editor tab is advisory, not server-enforced.

## Stops and timeouts

`query_timeout` bounds every statement, in whole seconds up to 259200 (three days); StarRocks has no "no limit", so a lifted bound becomes that ceiling. A stop is `KILL QUERY <connection id>` on a control connection over the same route, as in MySQL (`StatementStop::Server`, `StopDelivery::OutOfBand(StopScope::Connection)`).

Error numbers are MySQL's, so they map through the MySQL path.

## Writes

`WriteAtomicity::StatementByStatement` for row and schema changes: StarRocks has no multi-statement transaction before 3.5, so a save is reported one statement at a time and is neither atomic nor reversible. `resolve_commit` answers `Unresolvable`, since the server keeps no record once the session is gone.

## Structure

The structure tab is read-only for StarRocks: `SqlDialect::ddl()` returns `None`. StarRocks DDL is OLAP-shaped (`DISTRIBUTED BY`, table models, materialized views), which the MySQL `ALTER TABLE` grammar does not write. A table's columns, keys and `SHOW CREATE TABLE` still read for viewing.

## Limits

The row-limit rule is MySQL's: `SET SESSION sql_select_limit` caps a workspace read and an editor run, and one row past the limit tells a cut result from one that ended exactly at the limit.

## First pass, not yet verified against a server

This flavour has no conformance suite yet: `tablepro-test-fixtures` has no StarRocks fixture or Docker image, and the connection, DDL and large-table suites need one. These read the MySQL catalogue SQL unchanged and are unverified on StarRocks:

- Indexes and foreign keys read `information_schema.STATISTICS` and `KEY_COLUMN_USAGE`; StarRocks has no indexes or foreign keys, so they should come back empty but may error.
- Server Processes reads `@@hostname`, `@@port` and a `GLOBAL_STATUS` uptime subquery that StarRocks may not serve.
- `information_schema.COLUMNS` is read with the column list that selects `NULL AS SRS_ID`; the rest of that list (for example `GENERATION_EXPRESSION`) is unconfirmed on StarRocks.
- Prepared statements go over `COM_STMT_PREPARE`, which a frontend before 3.2 refuses.
