# Memcached

Driver id `memcached`, crate `core/crates/drivers/memcached`. It speaks the Memcached text protocol over a stream the driver opens with `Transport::open` and wraps in TLS itself. The default port is 11211. The driver talks to one server: there is no clustering in the protocol, and a client picks its node.

Memcached has no SQL and no server-side key enumeration. How a key-value engine meets the contract is in [adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql).

## Links

A link is one TCP (or TLS) connection speaking the text protocol one request at a time: the protocol carries no request ids, so replies match requests by order and nothing else may be sent until a reply is whole.

| Link | Used for | Opened |
|---|---|---|
| Pool | `gets` for a key tab, `version` for the sidebar | At connect, and again when a call finds the pool empty |
| Own link | `lru_crawler metadump` or `stats cachedump` for a listing, and every reply an export reads | For the call, closed with it |
| Probe and check | `version` for `probe` and the route check | For each, closed after |

A call that is stopped, or whose socket or framing breaks, poisons its link: it is dropped rather than returned to the pool, since the next read would meet the owed reply. A workspace call therefore never shares a half-read link with the next one.

A default server takes no login. A server started with `-Y <auth file>` refuses `version` with `CLIENT_ERROR unauthenticated` until a `set tablepro 0 0 <len>` carries `<username> <password>` and the server answers `STORED`; any other server stores that as an ordinary item, so it is sent only after a refusal. A refusal with no username given is an authentication error.

## Keys

`scan_keys` walks the keyspace with `lru_crawler metadump all` (Memcached 1.4.31 and later), which streams one line per item without holding the server. A server too old for the crawler, or started with it off, refuses metadump; the driver then lists with `stats items` and `stats cachedump <slab> 0`, a per-slab sample the server caps, so that listing is never reported complete. A `metadump` key is URL-encoded. A key that holds a space or a control character, which only the binary or meta protocol can store, is left out, since a text command could not carry it.

Memcached matches no pattern on the server, so the sidebar's glob is applied in the driver. A value is one opaque blob, so every key lists as a `String`.

`read_key` reads one key with `gets`, which returns the value, the flags and the CAS unique. The value is one blob read whole; its first megabyte is shown and marked cut when the value is longer, and there is no second window. The text protocol has no per-key expiry read, so the key tab shows an unknown time to live.

## The editor

The editor sends one command per line. A line is split on spaces, with double quotes that take `\n`, `\r`, `\t`, `\xHH`, `\"` and `\\`, and single quotes that take everything as written. A storage command takes its value as the last argument, so `set key flags exptime value` stays one line. The script stops at the first command that fails.

A reply shows as a grid: a status line such as `STORED` or a counter's new value in a cell of its own, the items of a `get` or `gets` as key, value, flags and (for `gets`) the CAS, and `stats` lines as name and value pairs. The run's row limit keeps at most that many rows; a `stats` or `metadump` cut at the limit leaves the rest on the wire, so the link is poisoned and the session opens a new one on its next run.

The editor refuses `watch`, which turns the link into a stream of log lines it cannot read.

The editor's highlighting and line lexing use the Redis grammar for now, since core has no Memcached grammar variant. The read-only guard and the history check do not: they read the command's name and options in the driver.

## Stops and timeouts

The text protocol has no stop of its own. A stopped command drops its request and the driver poisons and closes the link, so nothing is sent to the server and nothing can arrive late (`StatementStop::Abandon`); the server runs the command to its own completion. `EditorSessionOptions::statement_timeout` and the run's deadline bound each command the same way.

A workspace call that times out or loses its link checks the route with a `version` on a link of its own within the cancel grace. Only a route that fails it marks the link lost and turns the timeout into `ConnectionLost`.

## Read-only

Memcached has no read-only session, so a read-only connection rests on the app's own check (`ReadOnlyEnforcement::ClientGuard`): each command is read before it is sent, and one that is not a read is refused with `ReadOnlyRefusal::ClientGuard`, in the editor and in an export. `get`, `gets`, `version`, a reading `stats` and `lru_crawler metadump` are reads; `flush_all` is destructive; a command the driver does not know counts as a write, so a new one is refused until it is listed.

## Writes

The app saves nothing to Memcached but what the editor sends: there is no grid edit of a value, and `write_batch` is `Unsupported(Tables)`. `commit_resolution` is `Unavailable`.

## Exports

A key tab exports the rows it shows. An editor result's All Rows runs its commands again on a link of its own through `stream_read`, refused unless every command is a read.

## Trust

A new connection starts on `Disable`, as the command-line client does without TLS ([core ADR 0014](../decisions/0014-tls-mode-of-a-new-connection.md)).

TLS is rustls with aws-lc-rs from `tablepro_net::tls::build_client_config`, wrapped around the transport's stream with tokio-rustls, so an SSH forward carries it too. The certificate is checked against `tls_server_name()`, which the server name override can set on any route. A client certificate is presented when given. A server without TLS reads the hello as a command and waits for its newline, so with TLS on the handshake times out; the driver then sends a plain `version` on a stream of its own, and a text answer is reported as `TlsFailure::ServerRefusedTls`. With TLS off, a login the server drops is checked with a TLS handshake of its own and reported as `TlsFailure::ServerRequiresTls` when the server completes it.

## Server codes

An error reply is `ERROR`, `CLIENT_ERROR <message>`, `SERVER_ERROR <message>` or `BUSY <message>`. `CLIENT_ERROR unauthenticated` is an authentication failure. Core has no `ServerCode::Memcached` yet, so the reply's kind leads the message rather than filling a structured code.
