# Qdrant

Driver id `qdrant`, crate `core/crates/drivers/qdrant`. It speaks Qdrant's REST API over HTTP/1.1, through hyper on a stream the driver opens with `Transport::open` and wraps in TLS itself, the same way the ClickHouse and libSQL drivers reach their servers. A collection is a document table, so how a non-SQL engine meets the contract is in [adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql).

The default port is 6333, the REST port. The gRPC port, 6334, is not this driver's.

First pass: the editor's statement splitting and the history's credential check need a shared `SqlGrammar::Qdrant` variant and a `sql_syntax::qdrant` module. Until those land the dialect reports `SqlGrammar::Mongo` as a placeholder, which routes core's document browse and save builders to the mongo shell rather than to Qdrant REST, so the grid's structured browse and save are not wired yet. The catalogue, the REST console editor, reads and the point writes below do not depend on the grammar.

## Client library

The official client is `qdrant-client`, a gRPC client built on tonic. It brings its own TLS stack (ring, not aws-lc-rs), dials the server itself rather than taking a stream, and speaks a protocol the engine offers on a second port. Section 1 of adding-drivers.md rules out a client that carries its own TLS or opens its own socket, and the whole engine surface, the Apple plugin included, is REST. So the driver builds the REST wire itself over `tablepro_net::http`, with hyper, `http-body-util` and `hyper-rustls` on aws-lc-rs, and `tablepro_net::tls` for the certificate.

## Connections

Qdrant keeps no session: every request is its own HTTP round trip on hyper's pool, so there is no login to hold and no link to reopen. The API key is the connection's password, sent in the `api-key` header on every request; an empty password sends no header, for a server started without a key. A username is not used.

`connect` proves the key with `GET /collections`, the first authenticated request, bounded by the connect and login timeouts together; a 401 or 403 there is the login refused. The server's version is read from `GET /`, the unauthenticated root, and left empty when it cannot be. `probe` sends `GET /readyz` on a request of its own, so a busy workspace never makes the server look dead. A request that fails its transport, or times out, is weighed against a fresh `GET /readyz` within the cancel grace; only a route that also fails that marks the link lost.

## Catalogue

The sidebar shows one group, `default`, as the only schema, because Qdrant's collections sit in one flat namespace. `GET /collections` lists them, each a Table. A collection's columns come from a scroll of up to 256 points with their payloads and vectors: `id` first, then each payload field in the order the sample's objects hold it, then `vector` where any point carries one. A field of one scalar type keeps it; a field that mixes types, or holds an object or an array, reads as JSON. `table_estimate` reads the exact `points_count` the collection's metadata keeps.

Qdrant edits no structure and has no indexes, foreign keys or object definitions the app can read, so the structure tab shows the sampled columns with the point id as the key and nothing else.

## The editor

The editor is a REST console. Each statement is `METHOD /path` on the first line and an optional JSON body on the rest, as the Apple plugin takes it. A `GET`, or a `POST` to a point-reading endpoint (`/points/scroll`, `/points/query`, `/points/search`, `/points/count`, `/points/recommend`, `/points/query/groups`, `/points/search/groups`, `/facet`, or `/points` with ids), is a read; anything else is a write. A scroll's rows render as a grid, with each point's id, payload fields and vectors; any other answer shows as one JSON cell.

The run's row limit holds a scroll's `limit` to what the grid keeps, and a scroll whose answer carries a `next_page_offset` is marked truncated. The API key travels in a header, never in the console text, so a history entry is never withheld.

## Stops and timeouts

Qdrant's REST API has no way to cancel a request already running (`StatementStop::Abandon`, `StopDelivery::InBand`). A stop drops the running request, which closes its connection; the server runs the search to its own end. A reply that won the race with the stop is shown. `EditorSessionOptions::statement_timeout` and the run's deadline bound each request, and a request that answers past the bound reports a timeout the server did not cancel.

## Read-only

Qdrant has no read-only session, so a read-only connection rests on the app's own check (`ReadOnlyEnforcement::ClientGuard`): each console statement is read before it is sent, and one that is not a read is refused with `ReadOnlyRefusal::ClientGuard`, in the editor and in an export.

## Writes

A point upsert with an id that exists overwrites it (`InsertConflict::Replaced`), and the REST API reports an operation's status, not a per-row count, so `exact_row_counts` is false: a save that needs a count proves itself with a probe, and a guard that asks for an affected count is refused with `GuardUnsupported` before anything is sent. There is no transaction to roll back (`WriteAtomicity::StatementByStatement`), and `commit_resolution` is `Unavailable`, so `resolve_commit` is always `Unresolvable`.

`write_batch` runs each step as the REST request its statement names, one at a time, recorded in the ledger so an interruption knows how far the save got. The grid's structured save waits on the shared Qdrant document builder (see the first-pass note above).

## Exports

`stream_read` scrolls the whole collection a page of 500 at a time, following `next_page_offset`, on a request of its own so a long export holds up nothing else. Vectors are left off the export pages. The points are gathered before the first row goes out, because a later point can bring a payload field an earlier one did not.

## Error codes

A non-2xx answer carries Qdrant's own error text, from either the string `status` of an error answer or the `status.error` of a richer one. `ServerCode` has no HTTP variant, so the error keeps no code and is classified by status: 401 and 403 are an auth failure, 429 is a busy server (`BusyReason::NoFreeConnection`), 408 and 504 are a server timeout, and anything else is a reported server error.

## Limits

- One answer is held whole, to 64 MiB; a bounded read never asks for more points than its limit.
- Vectors show as one JSON column, not one column per named vector.
- An export buffers the whole collection in memory before the first row goes out.
- Named vectors, sparse vectors and payload indexes are read as data, not modelled.

## Trust

A new connection starts on `Disable`, as Qdrant's REST API answers in the clear by default ([core ADR 0014](../decisions/0014-tls-mode-of-a-new-connection.md)). The certificate is checked against the name the target carries, which holds on a direct route; behind an SSH forward the socket's address is not the server's name (`ServerNameOverride::SshForwardOnly`).
