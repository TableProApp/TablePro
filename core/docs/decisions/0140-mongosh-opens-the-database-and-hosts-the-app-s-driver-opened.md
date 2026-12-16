# 0140: mongosh opens the database and hosts the app's driver opened

- **Status**: Accepted; amends 0138
- **Date**: 2026-12-16

## Context

[0138](0138-mongodb-clickhouse-sql-server-and-oracle-open-their-own-clients.md) plans mongosh and clickhouse-client from the connection's settings. Four cases left the client on another database, server or account than the app's own connection:

- The core's MongoDB driver opens the first database the login may see, else `test`, when the connection names none. The target came from the request, which names none, so mongosh opened `test`.
- The macOS MongoDB driver reads the host list, else the host field, as `host[:port]` entries split by commas, a v6 address bare or in brackets, and drops the port typed after a DNS seed list's name. The terminal read only the host list, so a host field of `db1:27018,db2:27019` or `[::1]:27018` reached the core as one host and was refused as `cli.control_character`, and a list it could not read hid the client with no reason given.
- With a seed list and TLS Disabled, the macOS driver turns TLS on with no CA file and no client certificate; the terminal kept the files the disabled mode had left.
- Both ClickHouse drivers send a username as it is stored; the plan trimmed it.

## Decision

- **The connection's own database.** `Connection::default_database` names the database a driver opened where the request left it out, None by default; the MongoDB driver's is the one it picked. `Session::default_database` reads it from the current connection. `CliSource::Network.default_database` carries it, and `target_from_request` takes it when the request names no database, for every engine but Redis. mongosh's URI names the database trimmed, as the driver opens it.
- **The host as the driver reads it.** macOS reads `mongoHosts`, else the host field, with the plugin's `MongoDBHostList` rules, and a seed list's host without its port. Text the driver hands on unread goes to the core whole.
- **A host mongosh cannot take** is refused with `cli.host_unsupported`: anything but a name of letters, digits, `-`, `.` and `_`, or a v6 address. A line break stays `cli.control_character`.
- **A seed list's forced TLS** is Require with no CA file, certificate, key or server name.
- **clickhouse-client's `--user`** is the stored username, spaces included; an empty one names none.

## Rationale

- Only the connection knows the database its driver picked, and picking again when the client opens could land elsewhere after a database is created or dropped.
- A refusal with its own code tells the user the host is the problem, where a hidden menu item tells nothing.

## Consequences

- A reconnect may pick another default database; a client opened after it follows the new one, and one already open stays where it is.
- A connection closed between the offer and the open has no default database; the open is refused then as closed.
- Each app words `cli.host_unsupported` with its sentence for a setting the client cannot take.
