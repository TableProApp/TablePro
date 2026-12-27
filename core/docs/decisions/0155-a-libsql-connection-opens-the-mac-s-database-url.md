# 0155: A libSQL connection opens the Mac's Database URL, and its record keeps what the Mac wrote

- **Status**: Accepted
- **Date**: 2026-12-27

## Context

The macOS app keeps a libSQL or Turso server in the additional field `databaseUrl` and dials that alone. The record's `host`, `port` and `ssl_config` stay at `localhost`, 0 and Disabled. The core driver dials a host, a port and a TLS mode, so mapping the type alone gives Linux and Windows a plain connection to localhost, with the token.

The Mac reads `libsql://` as `https://` and drops nothing else, so `libsql://host?tls=0` is TLS there. The core's `libsql://` link reads the same text as plain.

## Decision

1. **One reader.** `tablepro_core::connection_url::LibsqlServer` reads the field for sync, the store and the imports, and writes it. It takes `libsql`, `https` and `http` with a host and a port. A URL with a path, a parameter, a login or another scheme is not read.
2. **The URL decides where the connection goes and whether it is TLS.** Under a TLS URL the certificate is checked in full, as the Mac checks it. A looser check from the record's `ssl_config`, Required or Verify CA, counts only while the record's `host` and `port` are the URL's: it was picked for that server, and the Mac, which doesn't show it, can move the URL to another.
3. **What can't be read isn't dialed.** A local file, a missing URL and a URL the reader refuses keep the Mac's engine name, which no driver here has.
4. **The record keeps its own values.** As with a DuckDB file ([0146](0146-a-duckdb-connection-opens-one-file-on-every-device.md)), `SavedConnection` holds the opened server and `DeviceOnly::recorded_server` the record's type, host, port and TLS mode. The list on disk, an export, a team copy and every push write the second. Turso has a core id of its own, `turso`, so its records keep their type.
5. **An edit is a difference from the opened server.** Every store write compares the two and writes `databaseUrl` when the server changed or the connection is new, so no caller has to know a setter. The opened server includes whether it was tunnelled, and that crosses to a Windows form with the record, since the form sends back a connection already edited.
6. **A plain connection through a tunnel or a proxy gets no URL.** The Mac has neither for the engine and would send the token in the clear. Turning on SSH, Cloudflare, SOCKS or a tunnel command takes a plain URL out of the record, and turning it off writes it back. This holds for a tunnel that stays on one device too: a device without it opens the server with TLS or not at all.

## Consequences

- Reading a record never changes it, with or without a synced base to compare with. The token is sealed for the record's type, host, port, TLS mode and fields, so a change in any of them would leave another device without it.
- An edit of the server on Linux or Windows writes the record's `host`, `port` and `ssl_config` as well, which the Mac doesn't read.
- A Mac that opens a tunnelled plain connection says the Database URL is required.
- The Apple stores name the engine `libSQL` or `Turso` and are left alone.

## Alternatives considered

- **The opened server in the record, with the sync engine dropping an edit equal to its own reading of the base.** With no base, on a new account or after lost state, a push would overwrite the record.
- **Plain for a URL that can't be read, or for a bare host in an import.** The token would go out in the clear.
