# InfluxDB

Driver id `influxdb`, crate `core/crates/drivers/influxdb`. It speaks InfluxQL over the HTTP `/query` API, on the hyper client libSQL and ClickHouse use (`tablepro_net::http`), so a request reaches the server through the target's transport, SSH included. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

This is a first implementation pass. It targets the 1.x line and the 1.x-compatible `/query` of 2.x; InfluxDB 3.x, which reads over FlightSQL, is out of scope. Nothing was run against a real server yet: the conformance suites wait on an `InfluxFixture` in `tablepro-test-fixtures`.

InfluxDB is a timeseries store. The core has no timeseries data model, so it is listed as `Relational` under the analytical engines: a database's measurements show as tables, and their `time`, tags and fields as columns. The default port is 8086, plaintext unless the server is set up for TLS.

Why not the `influxdb` crate: it pulls in reqwest, which brings its own TLS and dials a URL by itself, so it would honour neither the aws-lc-rs rule nor the SSH transport ([adding-drivers.md](../adding-drivers.md), section 1). The HTTP wire is built here instead.

## Signing in

A 2.x token goes in the password with an empty user name, sent as `Authorization: Token`. With a user name, the driver sends `Authorization: Basic`, which a 1.x login takes. An empty password sends no header, for a server that asks for nothing. The connect reads the version from `GET /ping`, then runs `SHOW DATABASES` to prove the credentials, since `/ping` takes none; a refused token fails there as `Auth`.

## Reads

A page, a count or a catalog read is one `POST /query` with the statement in the `q` form field and `epoch=ns`, so `time` arrives as integer nanoseconds. The answer comes whole and is bounded to 64 MiB; a larger result is paged, not read in one request.

The sidebar lists databases from `SHOW DATABASES` and a database's measurements from `SHOW MEASUREMENTS`. A measurement's columns are `time`, its `SHOW TAG KEYS` and its `SHOW FIELD KEYS`. Every column is untyped: the API names no types, so a cell keeps its own value's kind.

A measurement reads through a fully-qualified name, `"db".."measurement"`, so the database rides in the `FROM` and no request names a database apart from it.

## Saves

None. InfluxDB has no row-level update or delete, and line protocol carries no changed-row count, so a grid save cannot honour a row guard. `write_batch` refuses, and the Structure tab is off. Ingestion over line protocol is a separate concern, not offered here.

## Read-only

`ReadOnlyEnforcement::ClientGuard`. The engine has no read-only session, and the driver offers no save, so a workspace read is always a read. In the editor, a read-only connection refuses a script any of whose statements opens with a write verb; the proper classifier is the `influxql` grammar's, added to core with the grammar module.

## Stops and timeouts

`InBand`: the driver drops the request's HTTP connection, and the server stops the query (InfluxDB 1.x and later end a query when its client disconnects). The protocol has no statement timeout, so the workspace's is a deadline the driver keeps. A call that reached it is followed by a `SHOW DATABASES` on a request of its own; if the server answers, the link stands, otherwise it is lost.

## Editor sessions

HTTP keeps no session and no transaction, so nothing lives between runs and `transaction_state` is always idle. One run at a time; a second is `EditorSessionBusy`. The whole text goes in one request, and InfluxDB runs a `;`-separated script server-side, answering one result per statement. Each result with a series is one result set, kept to the row limit; a statement that returns none, such as `CREATE` or `DROP`, completes as a command.

## Server codes

The HTTP API numbers nothing: a failure is a status and a message. A `401` or `403` is reported as `Auth`, the rest keep the server's words with no typed code. A `ServerCode::InfluxDb` that carried the status could be added to core later.

## TLS

`Require` and `VerifyFull` on rustls, with a CA file and a client certificate. A new connection starts on `Disable`, since the port is plaintext unless the server is set up otherwise. The certificate is checked against `tls_server_name()`, never the socket's address, so it is right behind SSH.

## Not yet done

- The `influxql` grammar in core (`SqlGrammar::Influx`, the `sql_syntax::influxql` module, the ffi `SqlGrammarTag`, the `script_corpus` case). Until it lands, the dialect's `grammar()` names a variant that does not exist and the crate does not build. The credential redaction is written in `src/history.rs` ready to move there.
- Filters, keyset paging and exports read the whole answer into memory; a chunked reader (`chunked=true`) would stream large results.
- The conformance suites and an `InfluxFixture`.
