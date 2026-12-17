# 0138: MongoDB, ClickHouse, SQL Server and Oracle open their own clients

- **Status**: Accepted; amends 0133 and 0136; mongosh's database and hosts, a seed list's TLS and clickhouse-client's user amended by 0140; running a file added by 0145
- **Date**: 2026-12-15

## Context

[0133](0133-a-session-opens-its-own-client-in-a-terminal.md) plans psql, mysql, mariadb, sqlite3 and redis-cli, and [0136](0136-a-client-behind-a-tunnel-dials-the-app-s-relay.md) dials them through the app's relay. A MongoDB, ClickHouse, SQL Server or Oracle connection had no Open in client.

Each of these four clients takes a password and TLS its own way. Measured on macOS with mongosh 2.14.4, clickhouse-client 26.11, sqlcmd 1.11 (built on Go), 17.12 and 18.7 (ODBC), and sqlplus 23.26:

- mongosh reads no password from its environment. A script run with `--nodb --shell` that calls `connect(uri, user, password)` logs in, and neither its log nor its history keeps the password. TLS is set in the URI: `tls`, `tlsCAFile`, `tlsAllowInvalidHostnames`, `tlsAllowInvalidCertificates`. No option names a server other than the host, and an option its driver does not know is refused. `--version` prints the bare version.
- clickhouse-client speaks only the native protocol, never the HTTP one the core's driver dials. It reads `CLICKHOUSE_PASSWORD`, but a password in the user's config file wins over it; `--config-file` replaces that file. `openSSL.client.verificationMode` is `none`, `relaxed` (the chain) or `strict` (the chain and the name), and `--tls-sni-override` sends and checks another name. Both builds, `clickhouse-client` and `clickhouse client`, behave the same.
- sqlcmd reads `SQLCMDPASSWORD`, the ODBC one `OSQLPASSWORD` too. The Go one sends the password of the current context in `~/.sqlcmd/sqlconfig` in place of `SQLCMDPASSWORD`, to whichever server it dials. Without `-C` both builds check the certificate even for an encrypted login only. `-F` is the exact name to check on the Go one from 1.9 on, and the layout of its results before; the ODBC one also takes the host it dials. The ODBC one reads `SSL_CERT_FILE`, and the Go one does only on Linux. The ODBC one takes a letter after `-N` only from version 18 on; 17.12 ignores it, so `-Ns` gives ordinary TLS in place of strict. `-?` prints `Version: v1.11.0` on the Go one and `Version 18.7.0001.1 Linux` on the ODBC one, which refuses `--version`.
- sqlplus reads no password from its environment. `/nolog @connect.sql` with `CONNECT user/"password"@"(DESCRIPTION=...)"` logs in and never echoes the password, even with a `login.sql` that turns echo on. A `sqlnet.ora` in `TNS_ADMIN` sets Native Network Encryption. Its TCPS needs a wallet.

## Decision

- **One table of clients.** `CliEngine::clients` names each engine's clients, first choice first, with the flavour each name is taken for; `tool_family` and `probes_version` go with it. `offered_clients` and `refused_by_every_client` read it for the FFI's `terminal_client` and the Linux app's offer; `flavour_named` maps a client's name to its assumed flavour, and `same_client` says ClickHouse's two names start one client, so an open that names it finds either. macOS keeps its own `TerminalCLIRegistry`, since its sessions are Swift's, with the same names and order.
- **New engines and clients.**

  | Engine | Clients | Driver |
  | --- | --- | --- |
  | MongoDB | mongosh | core, macOS |
  | ClickHouse | clickhouse-client, clickhouse | core, macOS |
  | SQL Server | sqlcmd | core, macOS |
  | Oracle | sqlplus | macOS only |

- **The target.** `CliTarget.mongo` carries the auth database, whether the host names a DNS seed list, the replica set, the hosts after the first and the URI options the connection adds. `CliTarget.oracle` carries whether the database names a SID, the role and the Native Network Encryption level. `target_from_request` fills `mongo` from the request's options, with the core driver's auth database rule.
- **mongosh.** The credential folder gets `connect.js`, one line that sets `db = connect(uri, user, password)` with each string escaped for JavaScript; with no password it calls mongosh's `passwordPrompt()`, as the other clients ask for one. The URI names the hosts, the database, `directConnection`, `replicaSet`, `authSource`, the TLS options and the client certificate and key, joined into one file in the folder; a certificate file named alone holds its key, as the macOS driver reads it. `directConnection` is the connection's own, else true for one host without a replica set. Of the options the connection adds, the plan carries those that pick the servers or say what a read or write means (`readPreference`, `w`, `readConcernLevel` and the like) and leaves out the rest, which tune the app's driver. A login to a seed list with no auth database is checked where the list's TXT record says, else in admin: the database is left out of the URI and chosen with `getSiblingDB` once logged in, since mongosh would check the login in it. A seed list, a list of hosts or a replica set whose members the client would look up is refused behind a relay with `cli.hosts_not_relayed`.
- **clickhouse-client.** The credential folder gets `clickhouse-client.xml`, passed with `--config-file`, which holds the password and `openSSL.client`, so the user's own config never names another password. `CLICKHOUSE_PASSWORD`, `CLICKHOUSE_USER`, `CLICKHOUSE_HOST` and `CLICKHOUSE_PORT` are removed. The native port comes from the HTTP one: 8123 is 9000, 8443 and 443 are 9440. Any other port, and any relay, whose server port is the HTTP one, is refused with `cli.no_native_port`.
- **sqlcmd.** The password goes in `SQLCMDPASSWORD`; `OSQLPASSWORD`, `OSQLUSER`, `SQLCMDUSER`, `SQLCMDSERVER` and `SQLCMDDBNAME` are removed. `HOME` (`USERPROFILE` on Windows) names an empty folder in the credential folder, so no saved context sends its password. No user is `-E`, the account's own login, as the core's integrated login is. `-?` decides the flavour: `GoSqlcmd` from 1.9 on, `OdbcSqlcmd` from 18 on, else unidentified, which takes no Strict and no other server name.
- **sqlplus.** The credential folder gets `connect.sql`, which turns echo and substitution off, connects with a full descriptor and the role, and turns substitution back on; and `sqlnet.ora`, which sets `SQLNET.ENCRYPTION_CLIENT` and `SQLNET.CRYPTO_CHECKSUM_CLIENT` to the connection's level. `TNS_ADMIN` names the folder. A user outside `[A-Za-z0-9_$#]`, a host or service with `()='"` or a space, and a password with `"` or a control character are refused, since the descriptor and the quoted password have no escape.
- **TLS modes.** A mode the client cannot keep is refused with `cli.tls_mode_unsupported`, never weakened:

  | Mode | mongosh | clickhouse-client | sqlcmd | sqlplus |
  | --- | --- | --- | --- | --- |
  | Disable | `tls=false` | plain | `-No -C` | plain |
  | Prefer | TLS, no check | refused | refused | refused |
  | Require | TLS, no check | `none` | `-Nm -C` | refused |
  | Verify CA | chain | `relaxed` | refused | refused |
  | Verify Full | chain and host | `strict` | `-Nm` | refused |
  | Strict | refused | refused | `-Ns` | refused |

  Only the Go sqlcmd and the ODBC one from 18 on keep Strict; an older one is refused. sqlcmd's Disable encrypts the login and the rest only where the server insists, as SQL Server's own drivers do with encryption off and the macOS driver does on Disabled and Preferred; the core's driver encrypts nothing, so the client never sends less. mongosh's Prefer is TLS without the plain fallback. A name other than the host, set by the connection or kept behind a relay, is checked by clickhouse-client with `--tls-sni-override` and by the Go sqlcmd with `-F`; mongosh and the ODBC sqlcmd refuse it with `cli.server_name_unsupported`.
- **Client certificates.** mongosh gets the certificate and key in one file of at most 1 MiB each; a key with a passphrase is refused with `cli.client_identity_unsupported`, since a plan carries no second secret. clickhouse-client names both in its config. sqlcmd has no option for one, so an encrypting mode with a client certificate is refused with `cli.client_identity_unsupported`. Where the core's ClickHouse driver logs in with the certificate, `CliTls.certificate_login` keeps the password out of the client's config too; the macOS driver sends both, and so does its client.
- **Trusted roots.** A verifying mode with no CA file gets the core's roots file: `tlsCAFile` for mongosh, `caConfig` with `loadDefaultCAFile` off for clickhouse-client, `SSL_CERT_FILE` for sqlcmd. A CA file of the connection's own is refused for sqlcmd outside Linux with `cli.ca_file_unsupported`: the Go one asks the system's store on macOS and Windows and the ODBC one on Windows, so either could accept a server the file does not vouch for. The offer is made before the build is known, so on macOS the ODBC one is refused too. ClickHouse joins the engines whose core driver asks the system's store, so a set `SSL_CERT_FILE` or `SSL_CERT_DIR` refuses its client on macOS and Windows as 0133 refuses the MySQL family's.
- **The user's own startup files.** `.mongoshrc.js`, `SQLCMDINI` and `login.sql` run as the user set them up, as `.psqlrc` does: the client is the user's, and a file that moves it to another database does so in every terminal. Only a setting that would send another password, or the connection's password elsewhere, is kept out.
- **macOS.** MongoDB offers mongosh only for a default or SCRAM login and a host list the driver reads too; the auth database is the one the driver names, `admin` for a seed list, so the client never takes one from DNS. The chosen SCRAM mechanism, the read preference, the write concern and the options typed with the URI go along as the backup tools take them (`MongoTypedParameters`). A replica set's member behind a tunnel is dialled alone, since the app's tunnel sets `directConnection` for its driver too. SQL Server offers sqlcmd only for a SQL login with a user, and its Preferred plans as Disable, since the driver asks for the same encryption on both. Oracle's target names the SID or service the driver dials. The launch asks sqlcmd its version as it does the MySQL family.

## Rationale

- A script or config file in the credential folder keeps the password off argv and out of other users' reach, as the 0600 files of 0132 do; the folder is removed with the client.
- Replacing clickhouse-client's config and sqlcmd's home is the only way to stop a saved password of the user's from standing in for the connection's.
- The native port cannot be read from the HTTP one in general. The three defaults cover the servers ClickHouse ships, and a wrong guess would reach another service or none.
- A relay carries one server. A seed list or a host list behind it would leave the client dialling servers the tunnel does not reach.

## Consequences

- Every new client needs the engine's own CLI installed by the user; TablePro bundles none.
- mongosh reads the auth database from a seed list's DNS record only on Linux and Windows, where the core driver does the same; this was not measured against a real seed list.
- sqlplus through a relay follows a listener redirect to the server's own address, which the tunnel does not reach, as the macOS driver's default does not.
- `--tls-sni-override` needs a clickhouse-client from 24.2 on. An older one refuses the option and does not start.
- Through the FFI `TerminalCliTarget` gains `mongo` and `oracle`, both defaulting to none, so a binding built before them still plans the clients it knew.

## Alternatives considered

- **The password in mongosh's `--password` or the URI.** Both put it on argv, which any user of the Mac can read.
- **`CLICKHOUSE_PASSWORD` alone.** A password in the user's own config wins over it, so the client would log in with another password than the connection's.
- **`-P` for sqlcmd.** It puts the password on argv.
- **Oracle Wallet for sqlplus.** It needs `mkstore` and a wallet per connection, and would give the client TCPS only on a Mac with the full client.
- **Prefer for sqlcmd as `-No -C`.** It encrypts the session only where the server insists, which is less than Prefer promises.
