# SQL Server

Driver id `mssql`, crate `core/crates/drivers/mssql`. It runs on tiberius 0.13.0 from crates.io (`tds80`, `rustls`, `chrono`, `integrated-auth-gssapi` behind the crate's `kerberos` feature, and `winauth` on Windows) with a deadpool 0.13 pool. The integration suite runs against SQL Server 2022, and CI runs it again on 2017, 2019 and 2025 ([supported servers](../../../linux/README.md#supported-servers)). The contract it implements is in [adding-drivers.md](../adding-drivers.md).

The driver needs SQL Server 2016 or later: every column read joins `sys.masked_columns`, and dropping a table uses `DROP TABLE IF EXISTS`.

## Connections

| Connection | Used for | Session |
|---|---|---|
| Workspace pool, 4 connections (`WORKSPACE_POOL_MAX_SIZE`) | The sidebar, the grid, counts, saves | `SET LOCK_TIMEOUT 10000; SET XACT_ABORT ON;` |
| One connection per call | `stream_read` (exports), and `probe` when every pool slot is busy | Workspace, or none for the probe |
| One connection per editor tab | `EditorSession` | The server's defaults: whatever the user sets is theirs |

- `XACT_ABORT ON` rolls a transaction back on any error, so a failed statement never leaves one open on a pooled connection. `LOCK_TIMEOUT` makes a blocked edit report the lock (error 1222) instead of running into the statement deadline.
- A pool member is handed out again only when `@@TRANCOUNT` is 0.
- tiberius's own 30 s command timeout is off: each call is bounded by its own deadline, and an editor query may run longer.

Every login gets its stream from the transport, so a direct route and an SSH forward behave the same. A stream must open within the connect timeout and the TDS login finish within the login timeout.

## Named instances

`HOST\NAME` stays in the connection's host field, in every app and in sync, so an older app reads the same record. No field says whether someone chose the port, and every form fills in 1433. So 1433 beside a name means "find the port", and any other port is dialed as it is. A port written in a URL or an imported JDBC or ADO.NET string was chosen, 1433 too, so the name is dropped there and nothing is looked up, as in Microsoft's drivers. A link still matches the connection saved with the name. A named instance that really listens on 1433 is reached by leaving out `\NAME`. `MSSQLSERVER` is the default instance's own name, so nothing is looked up for it.

`browser.rs` asks SQL Server Browser on UDP 1434 ([MC-SQLR](https://learn.microsoft.com/en-us/openspecs/windows_protocols/mc-sqlr/1ea6e25f-bff9-4364-ba21-5dc449a601b7), `CLNT_UCAST_INST`) before each login, because a dynamic port can change when the instance restarts. Only a health probe dials the port last found, since a Browser that stopped says nothing about an open session:

- All addresses of the host, 8 at most, are asked at once from connected sockets. The first usable answer wins. Each gets 3 tries of 1 s, and the lookup takes 4 s at most.
- The answer is unauthenticated. It must match the protocol's grammar and name the instance, and only its port is read. The TLS name and the Kerberos SPN keep the host the user named.
- An SSH forward carries no UDP, so the session refuses the connection before it opens the tunnel (`config.named_instance_over_ssh`).
- Browser stays silent about a name it does not know, so a wrong name, a stopped service and a blocked port are one error, `instance.no_answer`. An instance with TCP/IP off is `instance.tcp_disabled`.

tiberius has a `sql-browser-tokio` feature. We leave it off: it takes an answer from any sender, asks once, and opens its own stream past our transport. The macOS and iOS apps do the same lookup in `TableProMSSQLCore`, since FreeTDS' own runs under the lock every login takes and cannot be cancelled.

## Routing

An Azure SQL gateway or an availability group listener can answer a login with a routing token that names another server. The driver follows it once: it asks the transport for a route to the new host and port (`Transport::reroute`, a new forward on the same SSH master when the connection goes through SSH) and logs in there, checking TLS and building the Kerberos SPN against the new host. A second routing answer is refused, so a gateway that keeps redirecting cannot loop.

## TLS

A new connection starts on `VerifyFull`, as ODBC Driver 18, Microsoft.Data.SqlClient and SSMS do with `Encrypt=Mandatory` and `TrustServerCertificate=false` ([core ADR 0014](../decisions/0014-tls-mode-of-a-new-connection.md)). A server with a certificate it made itself then reports `UnknownIssuer`, which its CA file or `Require` settles. There is no `Prefer`.

Up to `VerifyFull`, TLS is negotiated inside the TDS 7.4 pre-login exchange, after the server has said what encryption it supports. `Strict` is TDS 8.0: the TLS handshake comes first, with the ALPN protocol `tds/8.0`, and the pre-login and everything after it run inside it.

| `TlsMode` | tiberius setting | Certificate check |
|---|---|---|
| `Disable` | `EncryptionLevel::NotSupported` | None. A server that requires encryption is reported as `ServerRequiresTls`. |
| `Require` | `EncryptionLevel::Required` with `trust_cert` | None |
| `VerifyFull` | `EncryptionLevel::Required` | The system's CA store plus the connection's CA file, through the verifier the driver hands tiberius (`trust_cert_verifier`, in our fork, [core ADR 0169](../decisions/0169-every-driver-checks-a-server-with-the-core-s-verifier.md)). The name is the host, or the override (`hostname_in_certificate`). |
| `Strict` | `EncryptionLevel::Strict` | As `VerifyFull`. Microsoft's drivers refuse `TrustServerCertificate` with strict encryption, so there is no unchecked strict mode. |

- `Strict` needs a server that speaks TDS 8.0 with a certificate configured. SQL Server on Windows takes it from 2022, and can require it with Force Strict Encryption. SQL Server on Linux takes it and can require it (`network.forcestrict`) from 2025; 2022 CU14 on Linux closes a strict login, which the integration suite checks. A server that generated its own certificate does not take it either.
- SQL Server 2022 RTM (16.0.1000.6) has a server-side Strict RPC defect, so a login can succeed while workspace reads and saves fail with TDS errors. Upgrade to SQL Server 2022 CU1 (16.0.4003.1) or later before using Strict. Microsoft records the fix as [KB5022375, bug 2042238](https://learn.microsoft.com/en-us/troubleshoot/sql/releases/sqlserver-2022/cumulativeupdate1#2042238). `VerifyFull` remains available for an RTM server that does not require Strict; it still checks the certificate and host.
- A server that will not encrypt when asked to is reported as `ServerRefusedTls`.
- A server that closes the connection before sending a single byte may have refused how the login began, or the connection dropped. The driver counts what it read to know the server sent nothing, then asks again on streams of its own, sending no credential: a TDS 7 pre-login and a strict TLS hello. When the opening the login used goes unanswered again and the other is answered, the server refused the mode: `ServerRequiresStrict` (it allows only strict encryption) or `ServerRefusedStrict` (it does not speak TDS 8.0, or has no certificate for it). Anything else is `ConnectionLost`, which the transport may still explain, as for an SSH forward whose target refused.
- No client certificate: SQL Server logins are not authenticated by one, so a TLS setting that carries one is refused.
- tiberius takes no rustls `ClientConfig` and keeps only the text of a rustls error, so the driver classifies TLS failures from that text (`UnknownIssuer`, `NameMismatch`, `Expired` and so on). This is coarser than the other engines, which read the rustls error itself, and a phrase rustls changes in a later release falls back to `TlsFailure::Other`.
- The CA file is checked before the login, because tiberius reads it during the handshake and would report a bad file as an I/O error.

## Authentication

- **Password**: a SQL Server login.
- **Integrated (`AuthMode::Kerberos`)**: the driver sends no username or password. The calls block, so the login runs on Tokio's blocking pool and the login timeout ends it.
  - Linux and macOS: only in a build with the `kerberos` feature, which links GSSAPI: MIT Kerberos (`libgssapi_krb5`) on Linux, the system's GSS framework on macOS. It uses the ticket the user already holds, for the SPN `MSSQLSvc/<host>:<port>` built from the host and port the user typed, never from a local SSH forward. The README's [SQL Server section](../../../linux/README.md#sql-server-with-windows-integrated-auth) has the realm and SPN rules.
  - Windows: always, through SSPI and winauth 0.0.5, as the signed-in account. winauth asks SSPI for the NTLM package, so the login is NTLM even in a domain, and a domain that refuses NTLM refuses it. Kerberos on Windows is the next step of [core ADR 0005](../decisions/0005-sql-server-transport.md). An SSPI failure reaches the driver as an I/O error with no I/O kind, and is reported as `IntegratedAuth`.
- **Microsoft Entra ID access token (`AuthMode::EntraToken`)**: a token the person already holds, issued for `https://database.windows.net/`, sent through tiberius's `AuthMethod::AADToken`. It is kept where the password is, and no user name or password goes out.
  - The pre-login asks for federated authentication, and LOGIN7 carries the token in its FEDAUTH feature extension, as UTF-16LE.
  - tiberius sends the token in the clear when neither side asks for encryption, so the driver refuses it before dialing under TLS `Disable` and `Prefer` (`AccessTokenNeedsTls`), over an SSH tunnel too. `Require` is allowed: it encrypts, and checks no certificate.
  - Blanks around the token are trimmed. An empty one is `AccessTokenMissing`; one with a blank inside or a character outside ASCII is `AccessTokenInvalid`.
  - A refusal (18456) is `AccessTokenRefused` in place of `Auth`, since an expired token is the usual cause. A connect the person asked for then offers to take a new one, and a password or a token never stays stored for the other sign-in, whether a save or a pull changes it.
  - TablePro does not renew the token. Connections already open keep working after it expires; a new one, such as a reconnect, needs a new token.
  - sqlcmd takes no ready-made token, so the terminal opens no client for such a connection.
  - The mode is kept as the Mac keeps it, in the connection's `mssqlAuthMethod` and `entraSignIn` fields (`SavedConnection::login_mode`). The Apple apps' store names the engine `SQL Server`, so both names are read. Signing in through the browser is on macOS and iOS alone, and such a connection reads as Password here. So does the Mac's `windows` method without `AuthMode::Kerberos` beside it, since a shared connection must not use this computer's own ticket or account unasked.

### Kerberos inside Flatpak

The sandbox has no `/etc/krb5.conf` of the host, and its `/tmp` is private, so a FILE ticket cache from `kinit` on the host is invisible:

- A build with `-Dflatpak=true` and Kerberos installs `linux/build-aux/flatpak/krb5.conf` into the app's `sysconfdir`, and the manifest points `KRB5_CONFIG` at it. It uses the KCM credential cache and sets no `default_realm`: the realm comes from the `_kerberos` TXT record of the computer's DNS domain or a parent of it, and the KDC from DNS SRV records.
- The manifest grants the KCM socket, `/run/.heim_org.h5l.kcm-socket`, so a host that keeps its tickets in KCM through `sssd-kcm`, as Fedora does by default, shares them with the app.
- A FILE cache works only when `KRB5CCNAME` points at a file the sandbox can read, such as one under the home folder.
- A KEYRING cache does not work: Flatpak blocks the kernel keyring calls.

[Linux ADR 0008](../../../linux/docs/decisions/0008-flatpak-sandbox-permissions.md) records why the sandbox gets these grants.

## Read-only

`ReadOnlyEnforcement::LoginPrivileges`. SQL Server has no read-only session or transaction mode, so the login's permissions are the only guarantee, and the connect dialog says so. Use a login granted only `SELECT` for a read-only connection. The driver adds guards against accidents, not against intent:

- Saves are refused before anything is sent (`ReadOnly(ClientGuard)`).
- A generated read on a read-only connection runs inside `BEGIN TRANSACTION` and `ROLLBACK TRANSACTION`, so a filter fragment that writes is undone. A fragment that ends the guard's transaction itself (errors 266, 3902, 3903) is reported as refused by read-only mode, never as a success.
- An export, on any connection, refuses user SQL that is not one batch Safe Mode would count as a read (`tablepro_core::sql_syntax::statement_access`), and runs inside the same rolled-back transaction.
- An editor session has no driver guard. At Safe Mode Read-Only the app refuses every editor statement it cannot tell reads, before it is sent (`tablepro_core::sql_syntax::statement_access`), which reads a batch with no `;` statement by statement.

## Stops and timeouts

tiberius borrows its client for the whole of a request, so nothing outside the task that owns the client can stop one. The stop is a TDS attention, sent by that task on the request's own connection (`Client::cancel_query`): `StopDelivery::InBand`. When the stop fires, the task:

1. gives the request a quarter of the cancel grace to reach a point between TDS tokens, because a request half read finishes cleanly if given a moment;
2. sends the attention and waits up to half of the grace for the server's acknowledgement;
3. on a workspace connection, rolls back any transaction the request left open (`IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION`), because an attention does not end one. An editor session keeps the user's transaction.

A request that ends on its own within that quarter gets no attention, and reads as `Cancelled`, or `Timeout { server_cancelled: false }` when the deadline asked for it, since the server stopped nothing.

The connection is reused only when the attention was acknowledged at a token boundary. One stopped in the middle of a token, or whose attention got no acknowledgement or something else back, is closed. During a save the attention is never sent while `COMMIT TRANSACTION` is in flight.

tiberius 0.13 stops reading at the first end of message, so an attention sent while SQL Server is still waiting on the request, as in a `WAITFOR`, is never acknowledged, and the connection is closed. A pooled connection is replaced; an editor session ends and the tab opens a new one on its next run. The fix is tiberius-rs/tiberius#459. Until a release has it, `.config/nextest.toml` holds the three tests that need it out of the default run:

- `cancellation::editor_waitfor_cancel_then_select1_same_client`
- `cancellation::pooled_query_bound_waitfor_deadline_server_cancelled_client_reused`
- `conformance_engine::suite::editor_cancel_reports_cancelled_and_session_stays_ready`

SQL Server has no session statement timeout. A workspace call's deadline is the nearer of the caller's and the workspace's 60 s, enforced by the attention; a schema change keeps only the caller's.

| Server answer | Reported as |
|---|---|
| Attention acknowledged | `Cancelled`, or `Timeout { server_cancelled: true }` when the deadline asked for it |
| 1222 | `Timeout { phase: LockWait }` |
| 3906 | `ReadOnly(ServerRejected)` |
| 18456, 18452, 18486, 18487, 18488 | `Auth` |
| 17809 | `Busy(NoFreeConnection)` |
| A GSSAPI or SSPI failure | `IntegratedAuth` |
| The server closed a strict login before any byte, and answers a TDS 7 pre-login but not a strict TLS hello | `Tls { failure: ServerRefusedStrict }` |
| The server closed a TDS 7.4 login before any byte, and answers a strict TLS hello but not a TDS 7 pre-login | `Tls { failure: ServerRequiresStrict }` |

## Writes

`WriteAtomicity::Transactional` for row and schema changes. A save is `BEGIN TRANSACTION`, each step, then `COMMIT TRANSACTION`:

- A statement with parameters runs through tiberius's `execute`; one without runs through `sp_executesql` with the statement alone, because SQL Server refuses `CREATE VIEW` or `CREATE TRIGGER` next to an empty parameter list.
- A decimal parameter is cast to `decimal(38, s)`: `s` is the column's scale, or the value's when finer, as far as the value's integer digits leave room. SQL Server types the rows of a multi-row VALUES as UNION ALL does, so without one type for every row an import would narrow a full-precision value beside a shorter one.
- tiberius gives a decimal parameter whose integer part is 0 one digit more than its scale, so a value at scale 38 would claim precision 39, which the server refuses. Such a value goes as its text, which the cast converts exactly.
- The affected-row count includes rows a trigger touched, so a save proves it hit the right row with a probe before the statement rather than with that count.
- A `COMMIT` the server answers with an error rolled back; one whose connection dropped is `CommitOutcomeUnknown` with no token. There is nothing to ask the server afterwards (`CommitResolutionSupport::Unavailable`).
- SQL Server cannot suspend foreign keys for one batch, so a batch that asks for it is refused before anything is sent.

## Definitions

The sidebar's objects and their table triggers come from one `UNION ALL` over `sys.objects` and `sys.triggers`. A definition is `OBJECT_DEFINITION`, the module's text as it was written, so a name written without its schema is given it, and a trigger's table too, before the text reaches the editor: the header rewrite the server's own scripting does. A module made with other `ANSI_NULLS` or `QUOTED_IDENTIFIER` than the session's (`sys.sql_modules` against `SESSIONPROPERTY`, in the same read; an editor tab's login sets the same) does not open in the editor, since its body would read otherwise there. Nor does a body that holds a line that is only `GO` (a column alias to the server), where the editor would end a batch and run the rest on its own. A sequence's type is named as declared, an alias type by its schema. A CLR module keeps its code in an assembly and an encrypted one keeps its text hidden, and each says so instead of reading as gone. A sequence's `CREATE SEQUENCE` is built from `sys.sequences`.

## Editor sessions

- A script runs one `GO` batch at a time, as sqlcmd and SSMS do, including `GO <count>`. Each batch goes as a SQL batch, not through `sp_executesql`, so a `USE` or a `SET` in it lasts for the rest of the session. A failed batch does not stop the next one. Text the splitter cannot finish goes to the server whole, so the error is the server's own.
- Rows past the row limit are counted and dropped, never decoded.
- When the grid stops reading, the driver sends an attention instead of reading millions of unwanted rows.
- The transaction state comes from `@@TRANCOUNT` and `XACT_STATE()`, so a transaction an error has doomed reads as `Failed`.
- tiberius describes a result column by its wire type, with no scale, so a `datetime2(7)` value shows the fraction it has rather than seven digits; a table tab and its export take the scale from the catalogue. tiberius also reads MONEY into a float, exact up to about 5.5 * 10^11, and a larger amount shows as unreadable in a run. A table tab reads MONEY cast to a decimal, which holds every value.
