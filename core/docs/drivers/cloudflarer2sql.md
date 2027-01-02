# Cloudflare R2 SQL

Driver id `cloudflarer2sql`, crate `core/crates/drivers/cloudflarer2sql`. It speaks the Basin SQL (formerly R2 SQL) query API over HTTPS, on a hyper-util client whose connector dials through the transport and whose TLS is hyper-rustls with the driver's own rustls config, the same stack the ClickHouse and libSQL drivers use. There is no client crate: R2 SQL has no Rust SDK on crates.io, and its wire format is one JSON request and one JSON reply. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

R2 SQL answers read-only queries against Apache Iceberg tables held in an R2 bucket's data catalog. The engine has no writes, no DDL, no transactions, no foreign keys and no bound parameters, and one reply carries at most 10,000 rows.

## Connection fields

The API addresses a bucket by a Cloudflare account id, an API token and a bucket name, which the core's `NetworkTarget` has no fields of its own for. They map onto the fields it has:

| R2 SQL | Field | Why |
|---|---|---|
| Endpoint host | `api.sql.cloudflarestorage.com`, port 443 | The only host the token is for; dialed by the transport and verified by TLS. |
| Account id | Username (required) | Rides in the request URL, not the `Authorization` header. |
| API token | Password (required) | Sent as `Authorization: Bearer <token>`, marked sensitive. |
| Bucket | Database (required) | Names the Iceberg catalog a query runs against; part of the URL. |

The connect dialog labels these Username, Password and Database until the core grows fields of its own for an account-scoped HTTP engine. The token needs the Basin SQL (formerly R2 SQL), Basin Catalog (formerly R2 Data Catalog) and R2 Storage permissions for the account.

## Requests and connections

HTTP has no login and no long-lived session:

- Every request is one `POST` to `https://api.sql.cloudflarestorage.com:443/api/v1/accounts/{account}/basin-sql/query/{bucket}`, with `Content-Type: application/json`, `Accept: application/json` and the bearer token, carrying `{"query": "..."}`. Cloudflare renamed the path segment from `r2-sql` to `basin-sql` at GA; the old one is undocumented now.
- hyper keeps idle connections for 10 s. The URL names only the service, for the `Host` header and the TLS name, so an SSH forward never needs a DNS lookup of a name only the far side can resolve.
- A redirect is never followed, so the token cannot leak to another host.
- The connect is the first request, `SHOW NAMESPACES`, within the connect and login timeouts together. R2 SQL names no server version, so it only has to answer. A refused token or a failed handshake shows up there.
- `probe` is one more `SHOW NAMESPACES`.
- The reply is held to 64 MiB (a refusal to 64 KiB); a longer one is a protocol error.
- The client names itself to the server as `TablePro/<version>`.

## Catalog

There are no system tables, so the sidebar reads the three statements R2 SQL answers without scanning data:

- Schemas are the bucket's namespaces, from `SHOW NAMESPACES`.
- A namespace's tables come from `SHOW TABLES IN <namespace>`.
- A table's columns come from `DESCRIBE <namespace>.<table>`: the name from `column_name`, `name` or `column`, the type from `type` or `data_type`, `required` (inverted into nullability) and `doc` (the column comment). A result whose name and type columns fit none of those shows the table without column details rather than erroring.

Neither `SHOW`'s nor `DESCRIBE`'s result columns are documented, and the engines R2 SQL resembles disagree on their names and order, so a name is read from the first column whose name is one those engines use, or from the result's sole column. Every result is read by column name, never by position.

## Values

A result schema names each column's Arrow or Iceberg type. The grid is read-only (no row address), so a cell keeps the server's exact text rather than a decoded number whose precision could differ from what Iceberg stored; only a binary column, whose value arrives Base64-encoded, is decoded to bytes, and a boolean reads native. The type name still sets the column's kind, so the grid aligns and styles it: `int*`/`uint*` as integers, `float*` as floats, `decimal*` as DECIMAL, `utf8`/`string` as TEXT, `bytes`/`binary` as BINARY, `date`/`time`/`timestamp` as their temporal kinds, `list` as ARRAY and `struct`/`map` as a composite. A type the driver does not know keeps its name in upper case and reads as text.

## TLS

- `TlsMode::VerifyFull` only: the endpoint is a public HTTPS service with a CA-issued certificate, and the default port 443 serves only HTTPS.
- `VerifyFull` trusts the system store plus the connection's CA file ([Trust](../../ARCHITECTURE.md#trust)) and checks the name from `NetworkTarget::tls_server_name()`.
- Authentication is the bearer token, never a client certificate, so no client identity is offered.

## Read-only

`ReadOnlyEnforcement::EngineEnforced`. The API answers only queries, so every connection is read-only whatever the workspace asked for. A save is refused before anything is sent (`ReadOnly(ClientGuard)`), and the structure tab shows columns but no DDL, since the engine produces none.

## Stops and timeouts

The API has no cancel and no server-side statement timeout. A stopped statement drops its HTTP request, whose connection then closes: `StatementStop::Abandon`, `StopDelivery::InBand`. The workspace's statement timeout is a deadline the driver keeps; when it elapses the request is dropped and the run ends `TimedOut { server_cancelled: false }`, since the server saw nothing to confirm.

A failed call is checked against a fresh `SHOW NAMESPACES` within the cancel grace to tell a lost link from a slow one.

| Server answer | Reported as |
|---|---|
| HTTP 401, 403 | `Auth`, with a hint naming the token's permissions |
| A reply with `"success": false`, or any other non-2xx | `Server`, carrying the API's error messages and codes |
| A body that is not an R2 SQL envelope | `Protocol` |

R2 SQL has no `ServerCode` of its own in the core yet, so a Cloudflare error code travels inside the message.

## Writes

None. `WriteAtomicity::StatementByStatement` is set because the trait needs a value; `write_batch` refuses before it sends anything, and `resolve_commit` returns `Unresolvable`.

## Dialect

R2 SQL's grammar is Apache DataFusion's, close to PostgreSQL: double-quoted identifiers, `TRUE`/`FALSE`, `LIKE ... ESCAPE` with a backslash, and `LIMIT`/`OFFSET` paging. The core's grammar for it is `SqlGrammar::CloudflareR2Sql`: PostgreSQL's words, and comments and quotes as listed below. The API binds no parameters, so every value is written inline as a literal: numbers bare, text and temporal values quoted, bytes as `X'..'`. `EXPLAIN` prepends `EXPLAIN`; the plan comes back as text and shows as-is (`PLAIN_TEXT`, never parsed into a structured plan), so an unexpected shape still displays.

Comments and quotes, as the live API read them on 2 January 2027:

- `/*! ... */` is code. Block comments nest.
- A line comment ends at a line feed. A carriage return doesn't end it.
- A backslash escapes a quote in `E'...'` only.
- Each request takes one statement.

`/*M! ... */` and a comment that names a version, such as `/*!50000 ... */`, were not measured, so Safe Mode reads a text that holds one both as code and as a comment.

## Tests

The unit tests cover the wire decode, the type map, the catalog parse, the error map, the dialect and the result build. R2 SQL has no local server and no Docker image, so there is no integration suite; the conformance suites need a real Cloudflare account with an R2 bucket and a token.
