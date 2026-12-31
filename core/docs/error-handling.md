# Error handling

Errors are typed enums, built with `thiserror` wherever they cross a crate boundary. No TablePro crate depends on `anyhow`: the caller matches on the enum, and the app decides what to say from it, never from the message. Each error the shared core returns across a crate boundary also has a stable `code()`, such as `driver.timeout`, for an app outside Rust ([core/ARCHITECTURE.md, Platforms](../ARCHITECTURE.md#platforms)); the Linux app matches on the variants.

## Errors by layer

| Crate | Error types | Notes |
|---|---|---|
| `tablepro-core` | `DriverError`, `ConfigError`, `TransportError`, `SshFailure`, `CertificateFileProblem`, `SecretError` | The contract every driver, transport and keyring speaks. |
| `tablepro-net` | `tls::TlsSetupError` | Wraps a `ConfigError`, a rustls error or a PEM encoding error while a TLS config is built; drivers turn it into `DriverError`. |
| `tablepro-ssh` | `SshFailure`, inside `TransportError::Ssh` | Classified from OpenSSH's exit status and stderr, or in the in-process transport from russh's errors and the server's disconnect ([core ADR 0009](decisions/0009-in-process-ssh-on-windows.md)). |
| `drivers/<engine>` | `DriverError` only | The client library's error never leaves the crate. |
| `tablepro-storage` | `StorageError`, `KeyringError`, `CredentialError` | `KeyringError::Secret` wraps core's `SecretError`. |
| `tablepro-linux-platform` | `SettingsError` | GSettings. The Secret Service's errors map to core's `SecretError`. |
| `live-text` | `EditError`, `SendError`, `JoinError`, `ReadError`, `StateError`, `TextError`, `ReceiveError` | Written by hand, since the crate has no dependencies. |
| `tablepro-session` | `ConnectError`, `OperationError`, `ClaimError` | `ConnectError::Driver` and `OperationError::Driver` carry the driver's error unchanged. `ConnectError::SupabaseDirectHost` wraps it when a direct Supabase host could not be looked up or reached. |
| `tablepro` (the app) | Small enums per module (`StartupError`, `LoggingError`, `AcquireError`, ...) | User-facing text comes from `linux/crates/app/src/ui/error_text/`. |

## `DriverError`

`DriverError` is `#[non_exhaustive]`, `Clone` and `PartialEq`, so a result can be stored, compared in tests and sent across threads. Each variant has one meaning:

| Variant | Meaning |
|---|---|
| `Transport(TransportError)` | The route failed: name resolution, refused, unreachable, blocked by the system (`LocalNetworkBlocked`, on Android 17), a connect or SSH timeout, or an `SshFailure`. |
| `Auth { diagnostics }` | The server refused the credentials, with its own explanation when it gave one. |
| `LoginRefused(ServerDiagnostics)` | The server turned the login away for a reason other than the password, such as PostgreSQL's pg_hba.conf rules. The app offers no new password for it. |
| `IntegratedAuth(String)` | An integrated login failed before the server saw it: GSSAPI on Linux and macOS, SSPI on Windows. |
| `Tls { failure, detail }` | The handshake failed; `TlsFailure` says why. |
| `Server(ServerDiagnostics)` | The server refused the statement. |
| `ReadOnly(ReadOnlyRefusal)` | A write on a read-only connection: `ClientGuard` (the driver refused before sending) or `ServerRejected` (the server refused). |
| `Cancelled` | The caller stopped it. |
| `Timeout { phase, server_cancelled }` | A bound passed. `server_cancelled` says the server confirmed it stopped the statement. |
| `ConnectionLost { during }` | The connection went away; `LossPhase` says while doing what. |
| `RolledBack`, `RowGuardFailed`, `CommitOutcomeUnknown`, `PartiallyApplied` | What a failed save left in the database ([adding-drivers.md](adding-drivers.md#5-writes-and-the-writeledger)). |
| `GuardUnsupported` | The engine reports no row count, so a guarded write cannot run. |
| `FileNotFound`, `FileAccessDenied`, `NotADatabase`, `FileIo` | A file engine's file. |
| `FileKeyRequired`, `FileKeyRefused` | A file engine's file does not read without a key, or not with the one given. It is encrypted or damaged, which look the same, so the app's text names both, asks for the key and connects again. |
| `FileExists` | A new database file was asked for where a file already is, which is kept as it is. |
| `Busy(BusyReason)` | Something was busy: `NoFreeConnection` (the server has no room for another connection, or the pool had no free slot in time) or `FileLocked` (another connection held the database file's lock past the lock timeout). |
| `EditorSessionBusy` | The tab's session is already running a statement. |
| `Config(ConfigError)` | The settings cannot be used: a bad host, port, path, TLS option, auth mode or missing database name. |
| `DatabaseNotFound { database }` | The server has no database by the name the connection opens, as after a drop. A driver maps it at login only; a statement that names a missing database stays `Server`. |
| `Decode { column, detail }` | The driver could not read a value. A bug on our side, not the server's. The detail is for the log. |
| `Protocol(String)` | The server or the client library said something the driver did not expect. The text is for the log. |
| `Unsupported { feature }` | The engine has no such feature. `UnsupportedFeature` names it, and the app writes the sentence. |
| `CatalogTooLarge { limit_bytes }` | A catalog read would hold more than its budget, as a crafted file makes it ([core ADR 0029](decisions/0029-a-catalog-read-keeps-a-byte-budget.md)). |

Rules:

- Add a variant only when the app has to act on it differently from every existing one. A new message is not a reason.
- Never wrap a `Box<dyn Error>` or the client library's error. Keep what the app needs: a code, a phase, a path.
- The `#[error]` text is for logs. The UI writes its own sentence from the variant.
- A variant carries no English meant for the user. What the app needs to say goes in as a value it can render: an `UnsupportedFeature`, an `io::ErrorKind`, a line and column. A library message that is English only, such as sqlparser's or serde_json's, is not kept.

## `ErrorCategory`

`DriverError::category()` (and `TransportError::category()`, `SshFailure::category()`) sorts every error into the kind of problem it is. The app branches on the category, so an error a driver adds later still lands in a branch that says what to do next.

| Category | Variants | What the app does |
|---|---|---|
| `Configuration` | `Config`, `Unsupported`, `DatabaseNotFound`; SSH setup failures | Names the setting to change. The session stops retrying until the user changes something. |
| `Network` | `Transport` (resolution, refused, unreachable, blocked by the system); an SSH forward that was rejected or could not open, or an SSH master that exited | Names the host and port. A session retries on a backoff. |
| `Tls` | `Tls` | One sentence per `TlsFailure`, with a remedy button where one exists. The session stops retrying. |
| `Authentication` | `Auth`, `LoginRefused`, `IntegratedAuth`; SSH auth and host-key failures, and a cancelled SSH prompt | Says the login or the host key was refused, with the server's reason. Never echoes what was typed. The session stops retrying. |
| `ReadOnly` | `ReadOnly` | Says who refused: this connection's setting, or the server. |
| `Server` | `Server` | The server's own words, code, detail and hint. |
| `Interrupted` | `Cancelled` | "Stopped." |
| `Timeout` | `Timeout`, `TransportError::Timeout` | One sentence per `TimeoutPhase`. |
| `ConnectionLost` | `ConnectionLost` | Says the connection closed. The session reconnects on a backoff. |
| `WriteOutcome` | `RolledBack`, `RowGuardFailed`, `CommitOutcomeUnknown`, `PartiallyApplied` | Says what is in the database now. Only `RolledBack` and `RowGuardFailed` may say nothing changed. |
| `File` | every variant about a database file: `FileNotFound`, `FileAccessDenied`, `FileExists`, `NotADatabase`, `FileKeyRequired`, `FileKeyRefused`, `FileIo` | Names the path, and asks for the key where one is missing or wrong. A connect that failed on the file is not retried. |
| `Busy` | `Busy`, `EditorSessionBusy` | Says to try again shortly, that another program or tab holds the file's lock, or to wait for the tab's statement. |
| `Internal` | `GuardUnsupported`, `Decode`, `Protocol`, `CatalogTooLarge`; `SshFailure::Protocol` and `SshFailure::Internal` | Says what the driver could not do: check a save, read a value, read the reply, read a catalog past its budget. |

`ErrorCategory::recovery` lists the steps a failure of each category offers, the main one first: Retry, Edit Connection, Show Details. Retry is there only where trying again alone can work (core ADR 0122).

## `ServerDiagnostics`

A server error keeps the shape the server sent it in. `ServerCode` holds each engine's own numbering, because the number is what tells a missing password apart from a missing table:

| `ServerCode` | Engine | Shown as |
|---|---|---|
| `SqlState(String)` | PostgreSQL | SQLSTATE 23505 |
| `MySql { number, sqlstate }` | MySQL, MariaDB | MySQL error 1062 |
| `Tds { number, state, class }` | SQL Server | SQL Server error 2627 |
| `Oracle { number }` | Oracle | ORA-00942 |
| `ClickHouse { code }` | ClickHouse | ClickHouse code 62 |
| `Sqlite { primary, extended }` | SQLite | SQLite error 2067 |
| `LibSql { code }` | libSQL | libSQL error SQLITE_CONSTRAINT |
| `Cql { code }` | Cassandra, ScyllaDB | CQL error 0x2200 |
| `Redis { prefix }` | Redis | the error reply's first word, such as WRONGTYPE |
| `Mongo { code, name }` | MongoDB | MongoDB error 11000 |

`ServerCode` is closed: an engine with its own numbering adds a variant, and its label in `linux/crates/app/src/ui/error_text/driver.rs`.

`ServerDiagnostics` also carries `severity`, `detail`, `hint`, `position`, `where_context`, `schema`, `table`, `column` and `constraint`. PostgreSQL fills most of them; the other engines mostly leave them empty. `position` counts characters from the start of the statement the user wrote: a driver that wraps the statement corrects it (the PostgreSQL cursor flight subtracts its `DECLARE` prefix).

A driver maps the codes the app acts on to their own variants and passes everything else through as `Server`. Each engine page has its driver's table, and the places where it can only read the message, as SQL Server's TLS failures through tiberius: [PostgreSQL](drivers/postgresql.md#stops-and-timeouts), [MySQL and MariaDB](drivers/mysql.md#stops-and-timeouts), [SQLite](drivers/sqlite.md#stops-and-timeouts), [SQL Server](drivers/sql-server.md#stops-and-timeouts), [Oracle](drivers/oracle.md#stops-and-timeouts), [ClickHouse](drivers/clickhouse.md#stops-and-timeouts), [Cassandra and ScyllaDB](drivers/cassandra.md#stops-and-timeouts), [Redis](drivers/redis.md#server-codes), [MongoDB](drivers/mongodb.md#server-codes).

## `TimeoutPhase`

`Timeout` and `TransportError::Timeout` name the phase that ran out, because each phase has a different cause and a different fix:

| Phase | Bound | Meaning |
|---|---|---|
| `Connect` | `LivenessPolicy::connect_timeout`, 10 s | No TCP connection, or the socket did not open. |
| `Login` | `login_timeout`, 15 s | Connected, but the login or TLS handshake did not finish. |
| `SshHandshake` | `ssh_handshake_timeout`, 20 s, paused while a prompt is open | The SSH login, every jump host included, did not finish in time. |
| `SshChannelOpen` | `ssh_channel_open_timeout`, 10 s | `ssh -O forward`, or the in-process transport's channel open, did not answer in time. |
| `LockWait` | `WorkspaceSettings::lock_timeout`, 10 s | Another session holds a lock this statement needs. |
| `Statement` | The call's deadline, or the workspace statement timeout of 60 s | The statement ran too long. `server_cancelled` says whether the server confirmed the stop. |
| `Probe` | `probe_timeout`, 5 s | The server did not answer a liveness check. |

## `TlsFailure` and its remedies

Drivers classify a handshake failure with `tablepro_net::tls::classify`, which walks the error's sources to the rustls error. SQL Server reads rustls's message text instead, because tiberius keeps only the text. Where the driver can tell, a failure before the server agreed to TLS is `ServerRefusedTls`, never a certificate problem. Under Disable, an engine that decides TLS by the port checks a plain login the server dropped with a TLS handshake of its own, sent with no credential, and reports a server that completes it as `ServerRequiresTls`.

| `TlsFailure` | Cause | What the app offers |
|---|---|---|
| `UnknownIssuer` | The certificate's issuer is not in the trust set. | **Choose CA Certificate…**, which opens the connect dialog at the CA file row. |
| `NameMismatch` | The certificate is for another name. | **Set TLS Server Name**, which opens the connect dialog at the server name row, where the route shows that row; MySQL over a direct route checks the host it dials and offers only **Edit Connection…**. |
| `Expired`, `NotYetValid`, `Revoked` | The certificate itself is bad. | Nothing: the server's certificate has to be replaced. |
| `ServerRefusedTls` | The server does not speak TLS on this port. | **Change Encryption**, which opens the connect dialog at the Encryption row: Prefer or Disable reaches a server without TLS. |
| `ServerRequiresTls` | TLS was off and the server insists on it. | **Change Encryption**, which opens the connect dialog at the Encryption row. |
| `ServerRefusedStrict` | SQL Server closed a strict (TDS 8.0) login before answering: it does not speak TDS 8.0 (before 2022 on Windows, before 2025 on Linux) or has no certificate for it. | **Change Encryption**; Verify full suits an older server. |
| `ServerRequiresStrict` | SQL Server closed a TDS 7.4 login before answering, as a server that requires strict encryption does. | **Change Encryption**, to Strict. |
| `HandshakeRejected` | The server ended the handshake, for example over the client certificate. | The server's reason. |
| `CaFileInvalid`, `ClientIdentityInvalid` | A file the user chose cannot be used. | The message names the file. |
| `Other` | Anything else. | The rustls message. |

The buttons are `TlsRemedy` in `linux/crates/app/src/ui/error_text/tls_remedy.rs`: the button under the message when the connect dialog's Test fails, and the Edit button on the window's connect failed page. Which certificates each engine trusts, and how to choose a CA file under Flatpak, is in [ARCHITECTURE.md](../../linux/ARCHITECTURE.md#trust).

## Mapping errors in a driver

- Map by the engine's code, not by message text. Where the client library keeps nothing but the text, say so in a comment and pin the text with a test.
- Keep the server's diagnostics: `DriverError::reported(ServerDiagnostics)`, and `DriverError::auth(Some(diagnostics))` for a refused login.
- An error the engine raised to acknowledge our stop is the stop: `Cancelled`, or `Timeout { server_cancelled: true }` ([adding-drivers.md](adding-drivers.md#ownedcalls) has how `run_read` and `run_write` tell).
- A `ConnectionLost` goes through `Transport::explain_closed_stream`, so an SSH master that exited is reported as that.
- A dead route is reported only once a check outside the pool confirms it ([adding-drivers.md](adding-drivers.md#deciding-that-the-link-is-lost)).

## `unwrap`, `expect` and `panic!`

The workspace lints deny `unwrap_used`, `expect_used`, `panic`, `todo` and `unimplemented`. `clippy.toml` allows `unwrap`, `expect` and `panic!` in tests; `todo!` and `unimplemented!` are denied there too. Return a real error instead. The one accepted use outside tests is in a `const`, where the compiler proves the value, as `RowLimit::EDITOR_DEFAULT` does.

## Patterns refused in review

- A `String` or `Box<dyn Error>` as an error type in a public function.
- A client library's error in a public signature of a driver crate.
- `match error { _ => "Something went wrong" }`. Match the category, then the variant.
- A retry loop around an error the category says retrying cannot fix: `Configuration`, `Authentication`, `File`, `WriteOutcome`.
- Treating `CommitOutcomeUnknown` or `PartiallyApplied` as a failure that changed nothing.
