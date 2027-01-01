# 0169: Every driver checks a server with the core's verifier

- **Status**: Accepted
- **Date**: 2027-01-01

## Context

`tablepro-net` checks a server with the system's own verifier, the connection's CA file added, and accepts a server whose own certificate is in that file. webpki alone refuses that certificate when it is marked as an authority, as `openssl req -x509` marks every one it makes.

Three client libraries did TLS of their own. sqlx took trust only as PEM and added the Mozilla roots compiled into it. tiberius loaded the system's store itself. The mongodb crate reads one PEM file. All three used webpki, so a person who chose such a certificate was refused on MySQL, MariaDB, SQL Server and MongoDB, and connected on PostgreSQL. On Windows and macOS those engines also skipped what the system's verifier checks.

## Decision

- **MySQL and MariaDB**: our sqlx fork ([0042](0042-a-mysql-result-can-be-wider-than-4096-columns.md)) gets `MySqlConnectOptions::ssl_connector`, which takes a rustls `ClientConfig`. The driver hands it the one `build_client_config` builds.
- **SQL Server**: our tiberius fork ([0005](0005-sql-server-transport.md)) gets `Config::trust_cert_verifier`. The driver hands it the verifier from `build_server_verifier`.
- **MongoDB**: the crate isn't forked. One host on `VerifyFull` with a CA file goes through the relay the SSH route already uses, where the driver does TLS. The name checked and sent is still the host's. Other hosts, a replica set and a seed list stay on the crate's TLS.

## Consequences

- On Windows, Windows itself decides which servers MySQL, MariaDB and SQL Server trust, as it does for PostgreSQL. It fetches a root it lacks and refuses a certificate the system blocks, so some servers change sides.
- MySQL and MariaDB no longer trust a root only Mozilla's list holds. With `VerifyFull` and no CA file, a server on a public CA is now refused on a Linux where:
  - `SSL_CERT_FILE` or `SSL_CERT_DIR` names a company's CA only;
  - the `ca-certificates` package is missing, as in a slim container;
  - the system's store is too old to hold the server's root.
- Apple's verifier refuses a server certificate that is valid for more than 825 days or has no server purpose, even with its CA chosen. No Apple app opens MySQL, MariaDB, SQL Server or MongoDB through the core (`apple/scripts/build-core.sh`), so check this before one does.
- MongoDB with other hosts, a replica set or a seed list still refuses a chosen certificate marked as an authority. Its members are found by name while the client runs, and a relay leads to one server.
- tiberius still keeps only the text of a TLS failure, so SQL Server's failures are told apart by it.
- A terminal client opened from a MySQL, MariaDB or SQL Server session on Windows is refused while `SSL_CERT_FILE` or `SSL_CERT_DIR` is set, as for PostgreSQL ([0133](0133-a-session-opens-its-own-client-in-a-terminal.md)).

## Alternatives considered

- **Fork the mongodb crate.** It builds its TLS in one place, but the fork would be a third one to carry for the connections that find their servers themselves.
- **Relay every engine.** It needs no fork, but each connection then passes a local socket, and sqlx checks the name it dials.
- **Strip the mark before the library reads the file.** The signature covers the mark, so the server's certificate would no longer match.
