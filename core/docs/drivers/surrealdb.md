# SurrealDB

Driver id `surrealdb`, crate `core/crates/drivers/surrealdb`. It speaks SurrealQL over the HTTP JSON-RPC endpoint (`/rpc`), reached through the target's transport with hyper on rustls and aws-lc-rs, as the libSQL driver reaches its server. SurrealDB is multi-model; a table opens in the table tab, its fields as columns, so it meets the document contract in [adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql) and [Linux ADR 0026](../../../linux/docs/decisions/0026-documents-in-the-table-tab.md). The minimum server is SurrealDB 2.0.

The default port is 8000.

## The client library

The official `surrealdb` crate is not used:

- it carries the embedded engines (`kv-rocksdb`, `kv-mem` and the rest) and a large dependency tree even when only `protocol-http`/`protocol-ws` are wanted;
- it dials by URL and does TLS itself, so an SSH forward cannot hand it a stream, and it would check the certificate against the socket address, which is wrong behind a forward;
- its TLS goes through rustls on ring, not aws-lc-rs ([Linux ADR 0009](../../../linux/docs/decisions/0009-crypto-provider-and-sources.md)).

So the driver speaks the HTTP JSON-RPC wire itself over `tablepro-net`, the way the libSQL driver does, with the repository's rustls-on-aws-lc-rs stack and the certificate checked against `tls_server_name()`. The macOS plugin reaches SurrealDB the same way (its own HTTP RPC client), so the shape is proven.

## Reaching the server

Every request is a `POST /rpc` dialed through the transport's connector, so a direct route and an SSH forward carry it the same way, with no relay. The `version` RPC is the first authenticated request of a connect, where a refused password or a failed TLS handshake surfaces.

## The login

A username and password sign in with HTTP Basic; a password alone is a bearer token (`Authorization: Bearer`). The namespace and database scope a request through the `surreal-ns` and `surreal-db` headers.

A namespace- or database-level sign-in also needs the `surreal-auth-ns` and `surreal-auth-db` headers, and a record access sign-in needs an access method and a `/signin` round trip for its token. The connection form carries neither the namespace/database split nor the access method yet, so this first pass signs in at root level and takes the connection's one database name as the namespace. Carrying the full scope is a connection-form change (a `NetworkOption` set or added fields) tracked as a follow-up.

## Catalogue

A namespace holds databases, a database holds tables. `INFO FOR NS` names the databases the sidebar lists as schemas, `INFO FOR DB` the tables, and `INFO FOR TABLE` a table's declared fields and indexes. A schemaless table's columns are the union of a sample of its records, the record `id` first, since SurrealDB keeps no column list for one. Every record is named by its `id`, which is the primary key and names a record for every save.

Column typing is a first pass: a column takes `unknown` until the field-kind inference the macOS plugin does (`SurrealFieldKind`) is ported, so a mixed field reads as JSON and a scalar as its own value's type. A row count is a scan, so the paginator gets no estimate (`EstimateQuality::Unavailable`).

## Pages, filters and saves

A table opens in the table tab, and every statement the tab builds is SurrealQL (`tablepro_core::document`), so the history and the Safe Mode dialog show text the editor can run. Each value is a bound `$p<n>` variable, filled from the statement's parameters and never spliced into the text.

Each save step is one statement, which SurrealDB applies whole or not at all (`WriteAtomicity::StatementByStatement`): there is no multi-request transaction over HTTP. A write answers the records it changed, so its count is what it affected, and a guard that expects a different count stops the save there with what the steps before it applied. A CSV import writes a record a step.

## The editor

The editor runs SurrealQL. SurrealDB answers a whole script in one RPC, one entry per statement, so the driver sends the text as it was typed and lays out each entry as a result set, keeping at most the run's row limit per set. A statement the server refused ends the run `Failed`.

## Stops and timeouts

The HTTP RPC carries no server-side stop (`StatementStop::Abandon`): a stop drops the request, and the server runs the statement to its own timeout. The driver keeps the workspace's statement timeout as a deadline, since the protocol has none of its own. A call that times out or loses its connection checks the server with a request of its own within the cancel grace; only a server that fails that check marks the link lost.

## Read-only

SurrealDB over HTTP has no read-only session, so a read-only connection rests on the driver's own check (`ReadOnlyEnforcement::ClientGuard`): a script that is not a read is refused before it is sent, in the editor and in a save. For a guarantee, sign in as a user with only read access.

## Trust

A new connection starts on `Disable`. The driver's rustls config trusts the system store and the connection's CA file, and checks the server's certificate under its own name, so the server name override applies only through SSH (`ServerNameOverride::SshForwardOnly`).

## Server codes

SurrealDB words its failures in free text, not by a stable numeric code, so a server error carries its message and no `ServerCode`. A `ServerCode::Surreal` variant in core would let the app tell a duplicate record or a type mismatch apart; it is a follow-up.

## What this first pass depends on in core

The driver is additive but needs these in the shared `tablepro-core` crate before it builds and runs:

- a `SqlGrammar::Surreal` variant and a `sql_syntax::surreal` module: the editor's statement splitting and highlighting, the read/write classifier the ClientGuard uses (`script_access`), and the credential rules that keep a `DEFINE USER ... PASSWORD` out of the history (`history_recording`);
- SurrealQL builders in `tablepro_core::document` for the table tab's pages, filters and saves, as the module has for the MongoDB shell;
- a `SurrealFixture` in `tablepro-test-fixtures` and the `document_conformance_suite!` and `tls_conformance_suite!` wiring in `tests/integration/`.

## Limits

- Live queries, `RELATE` graph edges as first-class links, and SurrealDB's own transactions in the editor are not offered.
- The namespace/database/record scope beyond a root login at one namespace is a follow-up (above).
- Field-kind inference and exact column typing are a follow-up (above).
