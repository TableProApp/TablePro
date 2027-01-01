# etcd

Driver id `etcd`, crate `core/crates/drivers/etcd`. It speaks etcd's v3 gRPC-gateway JSON API over HTTP, on a stream the driver opens with `Transport::open` and wraps in TLS itself, the same way the libSQL driver does. tonic is not used: it owns its own socket and TLS, so it could not take a transport stream nor check the certificate against `tls_server_name()`. etcd has no SQL: how a key-value engine meets the contract is in [adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql).

The default port is 2379, the client port. Point the connection there, not the peer port 2380. One endpoint is used; cluster member discovery is not followed.

## Connecting

The gateway has no login handshake of its own, so the first request proves the connection. With a user name and password the driver first posts `auth/authenticate`, keeps the token, and sends it in the `Authorization` header of every request after; a server with auth disabled takes no user name, and none is sent. It then reads `maintenance/status` for the version. That call is root-only on most servers, so a user who may not read it still connects, without a version, once a one-key `kv/range` proves the gateway answered.

A refused token, a failed handshake or a server that is not an etcd v3 gateway shows up here. Each is bounded by the connect and login timeouts.

## Keys

etcd has one flat keyspace and every key holds one opaque value, so every key is listed as a String key. `scan_keys` ranges the keyspace with `kv/range` and `keys_only`, never a single unbounded call, and pages with the next key after the last of each page. etcd has no server-side glob, so a pattern's literal prefix becomes the range and the rest of the glob (`*`, `?`, `[...]`) is matched here. The walk stops at the end of the range, at the listing's limit (5,000 for the sidebar), or after 5 s of paging, and says whether every match was listed.

A key is any bytes. One that is UTF-8 with no control character and does not open with `"` is listed as it is; any other is written as a quoted argument, `"\x00raw"`, which `read_key` reads back to the same bytes and the editor takes as written.

`read_key` reads one `kv/range` of the key and shows its value with the key's metadata in one row: `value`, `mod_revision`, `create_revision`, `version` and `lease`. A value longer than 1 MiB is cut and marked, and a value that is not UTF-8 reads as bytes. A key bound to a lease reports its time to live as unknown, since the value alone does not carry it.

## The editor

The editor sends one etcdctl-style command per line, blank lines and `#` comments skipped, and stops at the first that fails. A line splits into tokens on blanks, with `"..."` taking C escapes, `'...'` literal and `\` escaping the next byte; a line whose quotes never close is refused before it is sent.

`get`, `put` and `del` run against `kv/range`, `kv/put` and `kv/deleterange`. `get` with `--prefix` ranges the prefix and the run's row limit stops the rest on the server. Other etcdctl commands (`txn`, `lease`, `member`, `endpoint`, `compaction`, `auth`, `user`, `role`) are classified for the read-only guard but are not yet translated to a gateway call; they end the run as unsupported. `watch` is refused: it would turn the request into an open stream the editor cannot drain.

A history entry is withheld when a command carries a password, such as `user add --new-user-password` or `user passwd`, and when a line's quotes do not close.

## Stops and timeouts

etcd has no statement timeout of its own, so the workspace's is a deadline the driver keeps. A stop drops the in-flight request, which closes its HTTP stream; etcd observes the stream close and abandons the operation, so a deadline is reported with the server having cancelled. A call that times out or loses its link checks the route with a fresh one-key range within the cancel grace, and only a route that fails it marks the link lost.

## Read-only

etcd has no read-only session, so a read-only connection rests on the app's own check (`ReadOnlyEnforcement::ClientGuard`): a command that is not a read is refused before it is sent, in the editor and in an export. A command the driver does not know counts as a write. A `del --prefix` and a prefix delete are destructive. For a guarantee, connect as an etcd user whose role grants only reads.

## Writes

The app saves nothing to etcd but what the editor sends: there is no grid edit of a value, and `write_batch` is `Unsupported(Tables)`. `commit_resolution` is `Unavailable`; each request is its own linearized operation, so there is no commit to resolve later.

## Exports

A key tab exports the rows it shows. An editor result's All Rows runs its `get` commands again through `stream_read`, refused unless every command is a read. Other read commands are not yet wired for export.

## Trust

The Mac keeps the mode in `etcdTlsMode`, which the store opens a connection by and writes when it is edited ([core ADR 0168](../decisions/0168-a-connection-opens-by-the-fields-the-mac-reads.md)).

A new connection starts on `Disable`, as etcdctl does without `--insecure-transport=false` ([core ADR 0014](../decisions/0014-tls-mode-of-a-new-connection.md)). TLS is rustls with aws-lc-rs from `tablepro_net::tls::build_client_config`, wrapped around the transport's stream through `tablepro_net::http`, so an SSH forward carries it too. The certificate is checked against `tls_server_name()`, which the server name override can set on any route. A client certificate is presented when given, for a server with `--client-cert-auth`.

## Server codes

A failed request carries a gRPC status code in its JSON body. `UNAUTHENTICATED` (16), and HTTP 401 or 403, are an authentication failure; any other code keeps the server's own sentence. The gRPC code is not yet kept as a `ServerCode`.
