# 0140: mongosh opens the database and hosts the app's driver opened

- **Status**: Accepted; amends 0138
- **Date**: 2026-12-16

## Context

[0138](0138-mongodb-clickhouse-sql-server-and-oracle-open-their-own-clients.md) plans mongosh and clickhouse-client from the connection's settings. These cases left the client on another database, server or account than the app's own connection:

- The core's MongoDB driver opens the first database the login may see, else `test`, when the connection names none. The target came from the request, which names none, so mongosh opened `test`.
- The macOS MongoDB driver reads the host list, else the host field, as `host[:port]` entries split by commas, a v6 address bare or in brackets, and drops the port typed after a DNS seed list's name. The terminal read only the host list, so a host field of `db1:27018,db2:27019` or `[::1]:27018` reached the core as one host and was refused as `cli.control_character`, a code that names another fault.
- With a seed list and TLS Disabled, the macOS driver turns TLS on with no CA file and no client certificate; the terminal kept the files the disabled mode had left.
- Both ClickHouse drivers send a username as it is stored; the plan trimmed it.

## Decision

- **The connection's own database.** `Connection::default_database` names the database a driver opened where the request left it out, None by default; the MongoDB driver's is the one it picked. `Session::default_database` reads it from the current connection. `CliSource::Network.default_database` carries it, and `target_from_request` takes it when the request names no database, for every engine but Redis. The driver logged in before it picked, in admin unless the connection names an auth database or a seed list, so mongosh logs in there too. A name the connection gives is trimmed, as the driver trims it, and a blank one is none; one the driver picked stays as the server lists it.
- **The host as the driver reads it.** macOS reads `mongoHosts`, else the host field, with the plugin's `MongoDBHostList` rules, and a seed list's host without its port. Text the driver hands on unread goes to the core whole.
- **A host mongosh cannot take** is refused with `cli.host_unsupported`: anything but a name of letters, digits, `-`, `.` and `_`, or a v6 address. A control character, in the host or a member, stays `cli.control_character`.
- **A seed list's forced TLS** is Require with no CA file, certificate, key or server name.
- **clickhouse-client's `--user`** is the stored username, spaces included; an empty one names none.

## Rationale

- Only the connection knows the database its driver picked, and picking again when the client opens could land elsewhere after a database is created or dropped.
- A refusal with its own code names the host as the problem. The menus still offer no client whose check fails.

## Consequences

- A reconnect may pick another default database; a client opened after it follows the new one, and one already open stays where it is. An open reads the default when it plans the client, after the keyring read; a reconnect that lands between that read and the client's start is not followed.
- A picked name of spaces alone reads as none, as a blank one does, and mongosh opens `test` for it.
- The macOS MongoDB plugin picks a database the same way but reports none, so the macOS app opens mongosh on `test` for a connection that names none until a database is browsed. Reporting it would move the database each editor run pins, which is a change of its own.
- A connection closed between the offer and the open has no default database; the open is refused then as closed.
- Each app words `cli.host_unsupported` with its sentence for a setting the client cannot take.
