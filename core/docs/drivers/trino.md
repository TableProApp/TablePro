# Trino

Driver id `trino`, crate `core/crates/drivers/trino`. It speaks Trino's HTTP client protocol directly, on a hyper-util client whose connector dials through the transport and whose TLS is hyper-rustls with the driver's own rustls config. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

prusto, the only Trino client on crates.io, reaches the server with reqwest, which dials a URL itself and brings its own TLS, so it can run neither over the transport nor against the workspace's trust. The wire is small, so the driver speaks it itself over `tablepro-net`.

The default port is 8080, the coordinator's plain HTTP port. With TLS on, use the HTTPS port (8443, or 443 behind a proxy).

## Requests and connections

HTTP has no login and no long-lived session, so there is no pool of logins:

- Every connection is a stream from `Transport::open`. The URL names only the service, for the `Host` header and the TLS name, so an SSH forward never needs a DNS lookup of a name only the far side can resolve.
- A query is submitted with a POST of the SQL to `/v1/statement`. Each answer is a `QueryResults`: a batch of rows, the columns once the coordinator has them, and a `nextUri`. Each GET of that URI brings the next batch, until an answer carries none.
- The connect is the first query, `SELECT version()`, within the connect and login timeouts together. A refused password or a failed handshake shows up there.
- `probe` is one more query, `SELECT 1`. HTTP has no pool slot to wait for, so a busy workspace never holds it up.
- A busy coordinator answers a poll with 503 and a `Retry-After`; the driver retries the same poll a few times before it gives up.

Every request carries `X-Trino-User` (who the query runs as), `X-Trino-Source` (TablePro), `X-Trino-Time-Zone` and, where the connect form named a catalog, `X-Trino-Catalog`. A password travels as HTTP Basic auth, so with TLS off the driver refuses one before it dials (`ConfigError::PasswordNeedsTls`), through a tunnel and to localhost too, as the Mac does. A user name without a password needs no TLS. After TLS, an `http://` address in an answer is not followed. The driver sends no JWT, so a connection that uses one on a Mac is refused unless a password is stored (`ConfigError::TrinoJwtUnsupported`).

The sidebar reads one catalog's `information_schema`: the catalog is the connect form's database field. Without it the sidebar is empty; a query tab can still name `catalog.schema.table` in full.

## TLS

- `VerifyFull` trusts the system store plus the connection's CA file ([Trust](../../ARCHITECTURE.md#trust)) and checks the name from `NetworkTarget::tls_server_name()`. `Require` encrypts without checking the certificate.
- A client certificate is offered where the connection sets one.
- The crate's own TLS stays unused, so there is one TLS stack. With TLS off, a login the coordinator drops for want of TLS is checked with a handshake of its own and reported as `TlsFailure::ServerRequiresTls`.

## Read-only

`ReadOnlyEnforcement::ClientGuard`. Trino has no session-wide read-only switch that holds across connectors, so each statement a user wrote is classified first and a write is refused before it is sent. A save on a read-only connection is refused before anything goes out.

## Stops and timeouts

`StatementStop::Server`, delivered `OutOfBand(StopScope::Statement)`. A stop is a DELETE of the query's own URI, which names the statement and so cannot hit the next one on the connection. The statement endpoint has no timeout of its own, so the workspace's statement timeout is a deadline the driver keeps, and a cancel or the deadline deletes the query. An editor run keeps reading the coordinator's answer after the DELETE, so the row count and the `USER_CANCELED` acknowledgement still arrive; a coordinator that has not answered within the cancel grace is cut off.

## Writes

`WriteAtomicity::StatementByStatement`. Each statement autocommits on the coordinator, so a save lands one statement at a time and a later failure leaves the earlier ones standing, which the ledger reports as partially applied. No connector reports a uniform exact affected-row count, so a batch that asks for `AffectedExactly` is refused with `GuardUnsupported` before anything is sent. The coordinator keeps no record a lost commit can be resolved against, so `resolve_commit` is `Unresolvable` and `commit_resolution` is `Unavailable`.

## Editor sessions

Each tab gets a session of its own. Trino keeps no per-connection state the REST protocol exposes, so a run is an independent query; the session serialises its runs (a second is `EditorSessionBusy`) and its close stops the query in flight.

## Limits

- `query_bound` and an editor run keep at most the row limit, reading one row past it to know the result was cut, then deleting the query.
- `stream_read` has no row limit.

## First-pass gaps

These are known shortfalls of the first implementation, each needing a change the driver crate cannot make on its own:

- No `SqlGrammar::Trino` variant yet, so the editor lexes and splits with the PostgreSQL rules and the history withholds PostgreSQL's credential statements, not Trino's `CREATE CATALOG ... WITH (... password ...)`. A proper grammar and credential list are a shared-core change.
- No `ServerCode::Trino` case, so an error's `errorCode` and `errorName` travel only in its message.
- Result and catalog columns are classified by type name where the PostgreSQL type parser reads it, and kept as server text otherwise, so a structured or temporal type shows as text.
- Values are written inline as literals rather than bound, because server-side parameters need the prepared-statement headers.
- A `START TRANSACTION` a user runs is not tracked, so a run reports autocommit.
