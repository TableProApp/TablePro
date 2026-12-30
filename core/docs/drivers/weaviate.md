# Weaviate

Driver id `weaviate`, crate `core/crates/drivers/weaviate`. It speaks Weaviate's REST and GraphQL API over HTTP, through hyper and hyper-rustls on a stream the target's transport opens, with TLS checked against `tls_server_name()`. This is the same HTTP stack the libSQL driver uses, so an SSH forward and TLS behind it work the same as a direct route. The task guidance named reqwest; reqwest connects by itself and cannot take the transport's stream, so it would break SSH forwarding and the TLS-behind-SSH name check. The driver uses the transport-aware stack instead.

The default port is 443, where Weaviate Cloud and a server behind a proxy answer HTTPS; a server started on its own listens on 8080 in the clear, so a new connection on 8080 starts with TLS off.

Weaviate stores classes of objects. A class reads and writes like a document collection, so `data_model` is `Document`: the sidebar lists one group, `default`, of classes, and a class opens in a table tab, its properties as columns with the object `id` first as the key and the stored vector as a last read-only column. There is no `DataModel::Vector`; a vector family and a `SqlGrammar::Weaviate` are shared-core changes the lead makes when the engine lands.

## Sign in

The API key is the connection password, sent as `Authorization: Bearer <key>`. A key names no user, so the username is empty; a user name beside the key makes an HTTP Basic login, which a proxy in front may want. A server with anonymous access open takes no key. OIDC is not supported yet.

## What works in this first pass

- The sidebar, from `/v1/schema`: the group, its classes, and each class's columns.
- The editor, which takes a GraphQL query (`{ Get { Article { title } } }`) or a REST console line (`GET /v1/objects?class=Article`). The answer shows as one JSON cell. A read-only connection refuses anything but a read before it is sent: a GraphQL query and `GET`/`HEAD`, and `POST /v1/graphql`, are reads; anything else is a write, and an input the driver cannot classify is treated as a write.
- `probe`, from `/v1/.well-known/ready` on a request of its own.
- A class's row count, from `Aggregate { meta { count } }`, which is exact.

## What the grid still needs from the core

The table-tab grid, its filters, saves and export build their statements through `tablepro_core::document`, which writes mongosh and is gated on `SqlGrammar::Mongo`. Weaviate cannot run mongosh, so the grid read and save paths return an error that points at the editor. Serving the grid needs a shared-core change the lane does not make:

- a `SqlGrammar::Weaviate` variant and a `sql_syntax/weaviate` module (the grammar, the read/write split, the credential rules);
- a Weaviate arm in `tablepro_core::document` (or a sibling) that builds `GET /v1/objects` and GraphQL `Get`/`Aggregate` reads and REST object writes, keyed off the new grammar;
- a `WeaviateFixture` in `tablepro-test-fixtures` to wire the document conformance suite and the TLS suite.

## Stops and timeouts

The REST and GraphQL API has no way to stop a running request, so `statement_stop` is `Abandon`: a cancel, a deadline or `close` drops the HTTP request, and the server runs it to its own timeout. `EditorSessionOptions::statement_timeout` and the run's deadline bound each request.

## Errors

A refusal carries Weaviate's `{"error":[{"message":"..."}]}` or `{"message":"..."}`, or a proxy's plain text. 401 and 403 are a failed login; anything else is a server error. Weaviate has no `ServerCode` variant yet, so a refusal carries its message without a code; a `ServerCode::Weaviate` is a shared-core change for when the engine lands.
