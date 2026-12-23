# 0092: Dropping other objects, changes held until Save run as one write, and a connection's connect timeout

- **Status**: Accepted; amends 0013; refusing a held schema or database drop superseded by 0149
- **Date**: 2026-12-11

## Context

[0013](0013-catalog-operations.md) plans TRUNCATE and the schema and database changes, and `DdlDialect::plan_drop_table` drops a table, but nothing plans the drop of a view, materialized view, foreign table or sequence, so the apps offered Drop on tables only. The macOS app drops every one of them by its own keyword and holds a truncate or a drop until Save, then runs every staged one in one plan. The Windows app ran each change once it was answered, one at a time, so an engine with transactional DDL could land half of what the person meant.

The Mac keeps a connection's connect timeout in `additional_fields["connectTimeoutSeconds"]`, 1 to 600 seconds, as one bound on the whole connect: network, TLS, sign-in and tunnel. `field_trust` already classes the field as a setting, so sync and the connections file carry it, but no connect on the core read it: every step waited the `LivenessPolicy` bounds whatever the connection said.

## Decision

### Dropping other objects

- `ddl::DroppableObject` names the view, materialized view, foreign table and sequence; `CatalogCapabilities` says which the engine drops (`drop_view`, `drop_materialized_view`, `drop_foreign_table`, `drop_sequence`) and whether with CASCADE (`drop_object_cascade`).
- `DdlDialect::plan_drop_object` writes `DROP <keyword> <name> [CASCADE]` and refuses what the capabilities leave out; `ddl::plan_drop_object` reaches it for any dialect.
- PostgreSQL drops all four, with CASCADE. MySQL drops views, and sequences on MariaDB. SQL Server and DuckDB drop views and sequences, SQLite views, Cassandra materialized views, ClickHouse both kinds of view with `DROP VIEW`. No engine without a `DdlDialect` drops one.
- The FFI's `CatalogOperation::DropObject` carries it, and `CatalogAbilities` the five capabilities.

### Changes held until Save

- `DatabaseSession::plan_catalog_changes` takes the truncates and drops an app held until Save and returns one `CatalogChange`. It runs every truncate first, then the drops of views, materialized views and foreign tables, which can read a table, then tables, then sequences, which a table's default can use; the order within each step is the order given.
- A drop after another drop says IF EXISTS, since the earlier one can take its object with it: PostgreSQL drops a table's owned sequence with the table, and CASCADE what depends on the object. Each plan keeps its own precondition on its own first statement, and the plans run as one `WriteBatch`, so an engine with transactional DDL lands all of them or none. It refuses an empty list (`catalog.nothing_to_run`), a schema or database change, and plans that cannot share one write (`catalog.not_batchable`).
- The gate, the confirmation and the run are a single change's (0013): Confirm at every level but Read-only, the plans read again on the writing lease and compared with the ones shown. `CatalogChange::operations` lists them in the order they run and `order` where each was in the list given, and an `Unknown` outcome says how many of them landed whole (`landed`), from the statements an engine without transactional DDL reports applied, ClickHouse's confirmed queries included. `plan_catalog_change` is the list of one.
- What is held, and how it is shown, is each app's. The Mac holds it in its sidebar model; Windows in `PendingCatalogChanges` (Windows [0040](../../../windows/docs/decisions/0040-truncate-and-drop-wait-for-save-the-structure-under-a-table-and-the-connect-timeout.md)).

### A connection's connect timeout

- `SavedConnection::connect_timeout_secs` reads the Mac's field, a value out of 1 to 600 reading as none; `set_connect_timeout_secs` writes it and clears it out of range, as the Mac's setter does. The FFI's `ConnectionRecord::connect_timeout_secs` carries it both ways on a form save; a library or team write takes the details whole, so `connection_details_with_connect_timeout` puts the form's value in them by the same rule.
- `ConnectRequest::connect_timeout` is the saved value. With one, the connect works within `LivenessPolicy::within_connect_budget`: the TCP connect, the login, the SSH handshake and the channel open each wait at most the budget, and the whole of opening the connection, the transport and the driver's connect, ends at the budget with `transport.timeout` (phase Connect). The stages are cancelled and run to their end, as a cancel lets them, so whatever they built is closed. The first catalog read stays under the metadata deadline. A person's cancel stays a cancel.
- Without one, the liveness bounds hold as before. A test connection reads the record as a connect does.

## Consequences

- Linux connects honor a connect timeout a Mac set; its connection dialog shows no field for it yet.
- A routine, trigger or dictionary has no drop through the core yet.
- Within each step the order is the person's, so dropping two views where one reads the other, or two tables where one's key points at the other, succeeds only in that order; where the engine's DDL is transactional, nothing lands and the person can drop them again in the other order.
