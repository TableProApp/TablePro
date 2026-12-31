# Typesense

Driver id `typesense`, crate `core/crates/drivers/typesense`. It speaks the Typesense HTTP REST API over a stream the driver opens with `Transport::open` and wraps in TLS itself, through a `hyper-util` legacy client on a `TransportConnector` (the same wire as the ClickHouse and libSQL drivers). Typesense has no SQL and no query language of its own: how a document engine meets the contract is in [adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql).

The default port is 8108. The data model is `Document`: one flat collection namespace, shown as a single `default` schema, with every collection a table and every document a row.

## Status

First implementation pass. Compiling and wiring this driver needs core changes that an additive driver crate cannot make, so they are not done here:

- `SqlGrammar::Typesense`, with a `sql_syntax::typesense` module for the console grammar (splitting, read-vs-write, finding a request that carries a key). The dialect names this grammar, which is the one thing that keeps the crate from building.
- A Typesense REST builder behind `tablepro_core::document`, the way the Mongo path builds mongosh for `SqlGrammar::Mongo`. The table tab's pages, filters, counts, exports and saves all route through it. Until it exists `Connection::stream_bound`, `count_rows`, `stream_read` and `write_batch` refuse rather than run SQL the server cannot read.

What does not depend on that core work, and is done: the capabilities, the HTTP client and login, error mapping, the catalogue (collections, columns, estimates), the read-only guard, and the editor console.

## Reaching the server

Every request runs on one `hyper-util` client, over TLS when the target asks for it. The URL names the service for the Host header and the certificate name; the stream comes from the transport, so a direct socket and an SSH forward take the same path and a forward never reaches a DNS lookup. The certificate is checked against `NetworkTarget::tls_server_name()`, never the socket's address.

TLS modes are Disable, Require and Verify full, default Disable, since many servers run plain HTTP on 8108. A CA file is accepted; there is no client certificate, because the one credential is the key.

### The login

Typesense has no user accounts: one API key authorizes every request, carried in the `X-TYPESENSE-API-KEY` header. The connection form puts it in the password field with no username. An empty key is refused before any request. The login reads `GET /health`, where a wrong key or a failed handshake shows up, then `GET /debug` for the version, both within the login timeout. A server that takes only TLS and dropped a request in the clear is told apart by a handshake of its own.

## Catalogue

A collection's schema is read from `GET /collections` (the sidebar) and `GET /collections/<name>` (the grid). Typesense collections carry an explicit, typed schema, so a column's type is the field's declared type, not a sample: `string`/`string*` is text, `int32` and `int64` are integers, `float` is a double, `bool` is a boolean, and an array, a geo type, an object or an `auto` field is JSON. The `id` field is the document key, unique and not null; a new document left without one is assigned a string id by the server. A field marked `optional` is nullable. `num_documents` is an exact count (`EstimateQuality::ExactMetadata`). The default sorting field stands in for a table comment. There are no indexes beyond the key, no views and no foreign keys.

## The editor

The request console runs one HTTP request at a time: a verb, a path and an optional JSON body typed under the first line, as `POST /collections/books/documents\n{"id":"1"}`. The server's JSON answer is shown as one `response` cell. A request that is not a read is refused on a read-only connection before it is sent; a read is a `GET` or `HEAD`, or a search (`POST /multi_search`, or a path ending `/documents/search`, which Typesense takes as a POST to keep a long query out of the URL). A request to `/keys` never goes in the history.

## Stops and timeouts

`statement_stop` is `Abandon`: the REST API carries no way to stop a request on the server. A cancel, the deadline or a dropped caller drops the request on the client, and the server runs it to its own end. A probe is `GET /health` on the shared client within the probe timeout; a busy workspace does not make the server look dead, because hyper opens another connection rather than queueing.

## Read-only

`read_only` is `ClientGuard`. Typesense has no read-only session, so the driver refuses every write before it is sent: a save on a read-only connection, and any console request that is not a read.

## Writes

`dml_writes` and `ddl_writes` are `StatementByStatement`: each document write is one request and there are no transactions. A write returns the document it wrote, so a save counts exactly one changed document and `exact_row_counts` holds. `commit_resolution` is `Unavailable`, so `resolve_commit` is always `Unresolvable`. (Blocked on the core document path above.)

## Trust

TLS is negotiated over the transport's stream against the trust the target names, on rustls with aws-lc-rs, the provider `tablepro-net` builds. A self-signed or private-CA server takes a CA file with Verify full.

## Server codes

A refusal is `{"message": "..."}`. The driver keeps the server's words and maps 401 and 403 to an authentication failure; any other non-success status is a server error with that message, or the status where there is no body. A `ServerCode::Typesense` variant that keeps the HTTP status and the server's own code would be a later core addition; for now the code is left unset.

## Limits

A metadata or console answer is held to 8 MiB. The row-limit and byte-limit rules for a collection's page belong to the core document path and arrive with it.

## Client library

`reqwest` was the suggested client, but it dials and resolves its own connections, so it cannot run over the target's transport (an SSH forward's stream). The driver uses the repository's own HTTP wire instead, `tablepro_net::http` (`TransportConnector`, `secured`, `HttpRoute`) on a `hyper-util` legacy client, as ClickHouse and libSQL do. All of it is on crates.io, maintained, no forks, and rustls on aws-lc-rs.
