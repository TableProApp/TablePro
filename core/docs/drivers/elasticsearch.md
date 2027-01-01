# Elasticsearch

Driver id `elasticsearch`, crate `core/crates/drivers/elasticsearch`. It speaks the REST API over HTTP with hyper and hyper-rustls on aws-lc-rs, through `tablepro_net::http`, as the libSQL driver does. OpenSearch forked the same REST API and is reached by the same driver, shown under its own name. Elasticsearch has no SQL: how a document engine meets the contract is in [adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql), and why an index opens in the table tab is [Linux ADR 0026](../../../linux/docs/decisions/0026-documents-in-the-table-tab.md).

The default port is 9200. 9300 is the transport protocol between nodes and is not spoken here.

## Reaching the server

The service URL names the host the transport reaches, never the socket it opens, so the Host header and the certificate are about that name. Over a direct route hyper dials the host; over an SSH forward it dials the forward's local socket and TLS is still checked against `tls_server_name()`. The library takes streams from the transport, so an SSH forward needs no relay. A host list names more nodes of the cluster.

HTTP has no login of its own, so `GET /` is the first request: it proves the credentials and the TLS handshake, and a cancel abandons it. `GET /` also names the version and whether the node is Elasticsearch or OpenSearch.

## The login

Security-enabled clusters take one of two credentials in the Authorization header:

| Credential | Header | Entered as |
|---|---|---|
| Username and password | `Basic <base64(user:pass)>` | A username and a password |
| API key | `ApiKey <base64(id:api_key)>` | The password alone, already base64 encoded as the security API and the console hand it out |

A cluster with security off takes no login, so both fields may be empty. The header is marked sensitive.

## Catalogue

The cluster is one logical database. Indices are the sidebar's tables; indices whose name starts with a dot are the cluster's own and are left out. Elasticsearch has no views and no foreign keys.

An index's columns are the leaf fields of its mapping (`GET /<index>/_mapping`), flattened to dotted paths, in front of them `_id` (the primary key), `_index` and `_score`. An `object` or `nested` field is flattened into its leaves. A wildcard or an alias names more than one index, so every mapping that comes back is merged. A field's declared mapping type is the column's user-facing name only, since a value's type is each document's own. A missing field reads as NULL.

`_id` is the primary key and names a document for every save. The row count is `GET /<index>/_count`, shown as an estimate; the store size comes from `_cat/indices`.

## Pages, filters and saves

An index opens in the table tab. The page, filter, count, export and saves are `_search` and `_bulk` requests with every value bound, built by the Query DSL layer that belongs in `tablepro-core` beside `tablepro_core::document` (which builds mongosh). That layer is not in the tree yet, so `stream_bound`, `count_rows`, `stream_read` and `write_batch` report that they are not wired. See [What tablepro-core still needs](#what-tablepro-core-still-needs). Deep paging uses `search_after` with a point-in-time past the 10,000-document `max_result_window`.

## The editor

The editor takes Kibana Dev Tools console input: one request as `METHOD /path` with an optional JSON body on the lines below, highlighted as JSON. The methods are GET, POST, PUT, DELETE and HEAD. The answer is shown in one cell as pretty-printed JSON; a non-2xx answer ends the run as failed with the cluster's own body. `console::parse` reads the one request a run sends, and the multi-request splitting and highlighting are the grammar's, which belongs in core.

## Stops and timeouts

The REST API has no statement timeout, so the workspace deadline is one the driver keeps. A stop drops the HTTP request; Elasticsearch cancels the search task when its channel closes, so the stop reaches the server (`StatementStop::Server`, `StopDelivery::InBand`). A reported stop is told from a lost link by a `GET /` of its own within the cancel grace.

## Read-only

Elasticsearch has no read-only session, so the driver refuses every request that is not a read before it is sent (`ReadOnlyEnforcement::ClientGuard`). A read is GET or HEAD, or POST to the search family (`_search`, `_count`, `_sql`, `_pit`, `_mget`, `_field_caps` and the like). A PUT, a DELETE, a POST to a write endpoint and an unknown request are writes.

## Writes

A document write is one `_doc`, `_update`, `_delete` or `_bulk` request; there are no transactions (`WriteAtomicity::StatementByStatement`). Indexing a document whose `_id` is taken overwrites it (`InsertConflict::Replaced`). A new document leaves out a field set to DEFAULT, and one whose `_id` is left out gets an id from the cluster. The cluster keeps no record a client could resolve a lost write by (`CommitResolutionSupport::Unavailable`).

## Trust

A connection a Mac made names its nodes in `esHosts`, where an `https://` entry turns TLS on, and its login in `esAuthMethod` ([core ADR 0168](../decisions/0168-a-connection-opens-by-the-fields-the-mac-reads.md)).

TLS modes are Disable, Require and Verify Full, with a CA file and a client certificate. A self-managed cluster commonly serves HTTP in the clear on 9200, so no port forces TLS by itself and the default mode is Disable. The certificate is checked against `tls_server_name()` on every route, direct or forwarded.

## Server codes

Elasticsearch names a failure by an exception type, such as `index_not_found_exception`, in the body of a non-2xx answer; 401 and 403 are a refused login. The type leads the error message. A dedicated `ServerCode::Elasticsearch { error_type, status }` belongs in `tablepro-core` so the code travels in its own field; see below.

## Limits

A metadata answer (`_cat`, `_mapping`, `_count`) is read whole up to 32 MB. A refusal body is read up to 64 KB. A page reads at most the row limit through `_search` with a bounded `size`, one document past it to know the result was cut; an export has no row limit and pages with `search_after`.

## What tablepro-core still needs

A non-SQL, non-mongosh document engine needs these additions to the shared core, which an additive driver lane cannot make. The lead lands them with the driver:

- `SqlGrammar::Elasticsearch` in `sql_syntax/grammar.rs` (not SQL, like `Redis` and `Mongo`), and a `sql_syntax/elasticsearch` module that splits a console script, tells reads from writes and finds the requests that carry a secret, with a case in `core/tests/script_corpus.rs`.
- `ServerCode::Elasticsearch { error_type, status }` in `server_diagnostics.rs`, so `errors::refused` attaches the exception type in its own field.
- A Query DSL layer beside `tablepro_core::document`, dispatched on the grammar, that builds `_search`, `_count` and `_bulk` for the table tab's page, filter, count, export and saves, with every value bound. The driver's `stream_bound`, `count_rows`, `stream_read` and `write_batch` call it.
- An `ElasticsearchFixture` in `tablepro-test-fixtures` and the `document_conformance_suite!` and TLS suites wired in `tests/integration`, as the MongoDB target does.
