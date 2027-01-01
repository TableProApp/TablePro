# Architecture

The shared core is the part of TablePro without a UI: the database drivers, connections, storage, sync, the MCP server and the AI client. It's a set of Rust crates in `core/crates`.

Each app builds its own native UI on top. The Linux app uses the crates directly. The Windows and Android apps load them as one library, through the `ffi` crate. The Apple apps load `ffi` too, and move to the core one part at a time ([0001](docs/decisions/0001-shared-core.md), [0010](docs/decisions/0010-macos-on-the-core.md)).

[`linux/ARCHITECTURE.md`](../linux/ARCHITECTURE.md) covers the Linux app. Numbers such as 0001 are decisions in `docs/decisions/`, which say why something is the way it is.

## Crate layout

```
Cargo.toml, Cargo.lock             the workspace, at the top of the repository, with rust-toolchain.toml,
                                   rustfmt.toml, clippy.toml, deny.toml and .config/nextest.toml
core/crates/
├── core/                          domain types and the driver contract, no GUI deps
├── net/                           direct TCP transport and rustls client configs
├── process/                       the login shell's environment, tool lookup, pseudo-terminals and the one place a
│                                  process starts
├── ssh/                           system OpenSSH transport and askpass helper (Unix); in-process transport on russh
├── session/                       connect, sessions, health monitor, operation runner
├── storage/                       saved connections, history, drafts, credentials, file persistence
├── records/                       synced records: kinds, ids, wire schemas, field classes, the merge, the CloudKit projection
├── foreign-import/                connections and saved queries read from other apps' files, and their review
├── ai/                            the AI assistant's providers, prompts and replies
├── account/                       the TablePro account: sign-in, device, entitlement, the feature gate and the policy gate
├── cloud-api/                     tablepro-cloud's /v2 client, generated from the vendored document
├── keys/                          end-to-end keys for TablePro Sync: suite tp1, key objects, wraps, envelopes
├── live-text/                     merges what several people type in one query
├── sync/                          the sync engine for TablePro Sync and iCloud, its state file and the key flows
│   └── testing/                   dev-only fakes: the /v2 server, CloudKit, the device store, the state file, the key flows
├── sync-host/                     one app's running sync over its stores: the engines, routing, moves, secrets, Team Library
├── mcp/                           the MCP server: transport, token and tools
├── cli/                           the tablepro command line: parsing, the MCP client and the output formats
├── terminal/                      the terminal engine: VT state, sessions, frames and a connection's own client
├── ghostty-vt-sys/                libghostty-vt built with Zig from sha256-locked sources, and its bindings
├── sqlite-dialect/                SQLite's dialect, DDL, dump and catalog reads, for files and for libSQL servers
├── sqlcipher-sys/                 SQLCipher compiled on aws-lc: the SQLite of Linux and Windows, empty on Apple targets
├── ffi/                           the library C#, Swift and Kotlin load: one UniFFI API, the grid's and the terminal's C ABI
├── bindgen/                       uniffi's generators, which write the Swift and Kotlin bindings from a built ffi
├── test-fixtures/                 dev-only container fixtures with a generated PKI
├── test-support/                  dev-only fakes and the conformance suites
└── drivers/
    ├── postgres/                  tokio-postgres
    ├── mysql/                     sqlx-mysql, MySQL and MariaDB
    ├── sqlite/                    sqlx-sqlite
    ├── libsql/                    libSQL servers and Turso, Hrana over hyper
    ├── duckdb/                    duckdb, with DuckDB compiled in
    ├── mssql/                     tiberius
    ├── oracle/                    oracledb, Oracle's own thin client
    ├── clickhouse/                clickhouse over hyper
    ├── cassandra/                 scylla, Cassandra and ScyllaDB
    ├── redis/                     redis-rs
    ├── mongodb/                   the mongodb crate
    └── hana/                      SAP HANA, through a helper program
```

## Dependency graph

| Crate | Depends on |
|---|---|
| `core` | no workspace crate |
| `net` | `core` |
| `storage` | `core`; `sqlcipher-sys` on Linux, Windows and Android |
| `process` | no workspace crate |
| `ssh` | `core`, `process`, and `net` with its `in-process` feature |
| `foreign-import` | `core`, `storage` |
| `records` | `core`, `storage` |
| `drivers/postgres`, `drivers/mysql`, `drivers/mssql`, `drivers/oracle`, `drivers/clickhouse`, `drivers/cassandra`, `drivers/redis`, `drivers/mongodb` | `core`, `net` |
| `sqlite-dialect` | `core` |
| `drivers/libsql` | `core`, `net`, `sqlite-dialect` |
| `drivers/sqlite` | `core`, `sqlite-dialect`; `sqlcipher-sys` on Linux, Windows and Android |
| `drivers/duckdb` | `core` |
| `drivers/hana` | `core`, `process` |
| `session` | `core`, `net`, `process`, `ssh`, `storage` |
| `mcp` | `core`, `session`, `storage`; `net` on Windows |
| `cli` | no workspace crate |
| `ghostty-vt-sys`, `sqlcipher-sys` | no workspace crate |
| `terminal` | `core`, `process`; `ghostty-vt-sys` on macOS, Linux and Windows |
| `ai` | `core`, `net` |
| `cloud-api` | no workspace crate |
| `account` | `cloud-api`, `core`, `storage` |
| `keys`, `live-text` | no workspace crate. The tests of `keys` use `live-text` |
| `sync` | `account`, `cloud-api`, `core`, `keys`, `live-text`, `records`, `storage` |
| `sync/testing` (`tablepro-sync-testing`) | `keys`, `records`, `sync` |
| `sync-host` | `account`, `core`, `keys`, `records`, `session`, `ssh`, `storage`, `sync` |
| `ffi` | `account`, `ai`, `cli`, `core`, `foreign-import`, `keys`, `mcp`, `net`, `process`, `records`, `session`, `ssh`, `storage`, `sync`, `sync-host`, every driver behind its default `engines` feature, and `terminal` behind its `terminal` feature |
| An app, such as `linux/crates/app` | every crate above, and its platform crate |

The rules behind the table:

- **`core` depends on no other crate.** It has the domain types and the driver contract, and does no I/O beyond the traits and the file identity that file engines share.
- **A driver depends on `core`**, on `net` when it uses TLS or TCP, and on `process` when it starts a program. Drivers never depend on each other, on `session` or on `ssh`.
- **`session` names no driver.** It finds them through `DriverRegistry`, and gets SSH through the `SshTunnels` the app passes in. Only an app, or `ffi` for an app outside Rust, names every driver.
- **`process` is the only place that starts a program.** It looks tools up on the PATH of the person's login shell. Clippy refuses a `Command` made anywhere else ([0131](docs/decisions/0131-tools-are-found-through-the-login-shell-environment.md)).
- **`keys` does no I/O**, so the encryption can be tested on its own ([0056](docs/decisions/0056-end-to-end-keys-per-account-and-device.md)). Neither does `live-text`, which also has no dependencies ([0164](docs/decisions/0164-people-edit-a-vault-s-query-together-and-the-server-orders-the-edits.md)).
- **No core crate depends on a GUI toolkit or a platform crate.** What a platform does its own way comes in through a trait ([Platforms](#platforms)).
- **`test-support`, `test-fixtures` and `sync/testing` are for tests only.** The one exception is `session`, which takes `test-support` behind its `fakes` feature.

So a new driver leaves `core`, `session`, `storage` and the other drivers alone, unless it's the first engine with its kind of data ([Linux 0021](../linux/docs/decisions/0021-engines-without-sql.md)).

## Platforms

Every crate builds for Linux, macOS and Windows on x64 and Arm64. `.github/workflows/core.yml` checks that, and that `ffi` builds for Android with the engines Android starts with.

An app passes in what only it can do:

| Trait or value | What the app provides |
|---|---|
| `StoragePaths` | The folders for data, settings, state and cache |
| `SecretVault`, `SecretItems` | A place for passwords, such as the Secret Service on Linux. On Windows the core uses Credential Manager itself |
| `SshTunnels` | How SSH runs: the system's OpenSSH on Linux, in process on Windows ([0009](docs/decisions/0009-in-process-ssh-on-windows.md)) |
| `ProcessHold` | A way to keep the app running until a save or a close is done |
| `BrowserLauncher`, `WebAuthenticator`, `RefreshTokenVaults`, `MachineId`, `ServerSettings` | What signing in needs ([0016](docs/decisions/0016-tablepro-accounts.md)) |
| `McpHost` | Opening a connection for an AI client and asking about a write ([0036](docs/decisions/0036-mcp-and-the-command-line-through-the-ffi.md)) |
| `Host` in `cli` | The port, the token and whether the app is running, for the `tablepro` command |
| `CloudKitTransport` | iCloud, from the Apple apps ([0054](docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md)) |
| `HostDeviceStore`, `HostSettings`, `DeviceSecrets` | The device's keys, settings and secrets for sync |
| `ForeignAppDirs`, `ForeignHost` | Where other apps keep their files and passwords, for import ([0033](docs/decisions/0033-foreign-import-and-result-editing-through-the-ffi.md)) |

The rest is a `cfg` split inside a crate:

| What | Linux | macOS | Windows |
|---|---|---|---|
| `FileIdentity` and the descriptors that hold a file (`tablepro-core`) | device and inode, `/proc/self/fd` | device and inode, `/dev/fd` read with fstat | volume and file index; a claim alone holds the file |
| The private safe write (`tablepro-storage`) | temporary 0600 file, fsync, rename, directory fsync | the same | temporary file, fsync, rename |
| `TCP_USER_TIMEOUT` (`tablepro-net`) | set | not set | not set |
| SQLite | SQLCipher, compiled in ([0150](docs/decisions/0150-linux-and-windows-link-sqlcipher.md)) | the system's | the same as Linux |
| DuckDB's file lock while a file is replaced | fcntl | fcntl | LockFileEx |
| SQL Server integrated login | MIT Kerberos, behind the `kerberos` feature | the system's GSS framework, behind the `kerberos` feature | SSPI, NTLM only (winauth) |
| `ffi`'s system secret store | none | none | Credential Manager, under names that start with `TablePro/`, or `TablePro/install/<digest>/` for any install but the Microsoft Store's ([0166](docs/decisions/0166-two-windows-installs-of-one-user-are-two-devices.md)); a secret too big for one entry goes on in the next ([0088](docs/decisions/0088-windows-keeps-profile-secrets-in-credential-manager.md)) |
| The account's machine ID (`ffi`) | not read | not read | `HKLM\SOFTWARE\Microsoft\Cryptography\MachineGuid`, from the 64-bit view |
| The OS user an install ID names (`tablepro-account`, ADR 0097) | the uid, `getuid` | the same | the SID of the process token, and the install's scope (ADR 0166) |
| OpenSSH transport, askpass helper | yes | yes | not built |
| The in-process SSH transport's agent | `SSH_AUTH_SOCK` | `SSH_AUTH_SOCK` | `SSH_AUTH_SOCK`, else `\\.\pipe\openssh-ssh-agent`, then Pageant |
| A server's own Unix-domain socket (`tablepro_net::LocalSocketTransport`, `NetworkOption::LocalSocket`) | yes | yes | not built: no engine offers one |
| MySQL's and MongoDB's relay for an in-process route (`tablepro_net::PrivateListener`) | a Unix socket in a 0700 directory | the same | a loopback port that serves this process, from `GetExtendedTcpTable` |
| Cassandra's loopback relay | serves this user, from `/proc/net/tcp` | serves no one | serves this process, from `GetExtendedTcpTable` |
| A terminal client's relay through the session's SSH (`tablepro_net::ClientRelay`, [0143](docs/decisions/0143-a-windows-client-through-an-ssh-tunnel-dials-a-relay-of-its-own.md)) | not used by the FFI | not used: the app holds its own relays | serves the client's ConPTY job, from `GetExtendedTcpTable` and `IsProcessInJob` |
| The MCP server's peer (`tablepro-mcp`) | this user's, from `/proc/net/tcp` and `/proc/net/tcp6` | any | this user's, the owning process's token user from `GetExtendedTcpTable` |
| A shell on the tunnel's SSH host (`tablepro-ssh`, [0144](docs/decisions/0144-a-terminal-opens-a-shell-on-the-ssh-host-of-a-session-s-tunnel.md)) | `ssh -tt` as a client of the session's master | the same, not used: the app opens the channel on its own SSH session and hands it to `TerminalAppShell`; iOS has none | a channel of the in-process session |
| A pseudo-terminal (`tablepro-process`) | pty-process; the child's descriptors from 3 up marked close-on-exec | pty-process; iOS has none | ConPTY: `conpty.dll` by absolute path beside `OpenConsole.exe`, else kernel32's, in a kill-on-close job |
| libghostty-vt (`ghostty-vt-sys`) | static, glibc 2.43 floor, plus `libm` | static, macOS 13.0 floor; not built for iOS | `ghostty-vt-static.lib` plus `ntdll`, built with MSVC |
| A client's credential files (`tablepro-terminal`) | 0600 files in a per-session folder under a 0700 root the user owns | the same | the same layout, each folder and file made with a protected DACL that allows this account alone |
| The tool environment (`tablepro-process`) | the login shell's from the user database, read once through a fixed probe; a Flatpak without the `org.freedesktop.Flatpak` talk-name reads none and searches the sandbox's PATH | the same; iOS has none | the process's own |

Android follows the Linux column for `FileIdentity`, `TCP_USER_TIMEOUT` and SQLite, and iOS for processes and pseudo-terminals: it has none. It offers no Unix-domain socket of a server. It differs from every other platform in five places, all in `ffi`'s `android.rs` or beside a `cfg` for it:

- The app calls `CoreLibrary.start` with its `Context` first. The DNS lookup behind `mongodb+srv` needs it, and the core's threads stay attached to the Java VM.
- The app hands over the phone's certificate authorities ([0156](docs/decisions/0156-android-checks-certificates-against-authorities-the-app-hands-over.md)).
- The SSH hosts the user trusts are in `ssh/known_hosts` in the storage folder. There is no agent and no default key.
- The app sets `TMPDIR` to its cache folder before it loads the library on Android 9 to 12, where the default can't be written.
- A dial asks Android 17 whether the local network permission blocks it, and fails at once with `transport.local_network_blocked` instead of a timeout ([Transports](#transports)).

The core has no translations. Every error has a stable `code()`, such as `driver.timeout`, and the app writes the message ([docs/error-handling.md](docs/error-handling.md)).

## Bindings

`ffi` is the library the Windows, Android and Apple apps load. Most of it is one UniFFI API for C#, Kotlin and Swift ([0002](docs/decisions/0002-uniffi-bindings.md)). The data grid, the editor's highlighting and the terminal read through a small C ABI, in `window_abi.rs` and `terminal_abi.rs`, because they're called for every frame ([0003](docs/decisions/0003-result-windows-for-native-grids.md)). The Apple build leaves out the `engines` feature, since those apps have their own drivers.

What to keep in mind when you add to it:

- **Start from `Core`.** It opens connections, the library, the account, sync, the AI assistant and the MCP server. Each comes back as an object of its own.
- **A listener only says that something changed.** The app then reads the new state or drains the events. Call a listener from a runtime thread, and never while you hold a lock.
- **Async work runs on the library's own tokio runtime.** UniFFI can't cancel a call, so pass a `CancelToken` where a person may want to stop it.
- **Return codes and numbers, not sentences.** The app writes the text ([0122](docs/decisions/0122-a-screen-s-states-counts-and-codes-live-in-the-core-and-each-app-words-them.md)).
- **Pass a secret as `SecretString`.** Rust wipes its copy when it's done. These copies aren't wiped: the buffer UniFFI uses for a record, enum, option or callback answer, a secret on its way to the app, the device and account keys that `HostDeviceStore` loads and stores, and every string the app holds. The generated C# records also print their secrets in full, so never log one.
- **Only text that's safe to share is public in the log.** An event's place in the code and its `code`, `kind`, `reason` and `count` fields are public. Its message and every other field are private.

A result set keeps its rows as typed columns and turns them into text only for the rows on screen, a copy or an export ([0096](docs/decisions/0096-results-travel-and-are-kept-as-typed-columns-and-the-byte-limit-charges-what-the-store-keeps.md)).

The Mac app signs `connections.json`. When the core writes that file on its own, for example after a sync, it keeps a report until the app has signed the new version ([docs/storage.md](docs/storage.md)).

To generate the bindings: [`windows/CONTRIBUTING.md`](../windows/CONTRIBUTING.md) for C#, `apple/scripts/build-core.sh` for Swift, and nothing for Kotlin, which the Android build writes each time ([Android 0003](../android/docs/decisions/0003-interop.md)).

## Sync

One engine, in `sync`, runs both TablePro Sync and iCloud ([0054](docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md)). `sync-host` runs it over one app's stores.

- **What goes up** is decided by comparing each store with what was last synced. A store also reports its writes, but only to start a sync sooner ([0060](docs/decisions/0060-the-change-journal-names-the-records-each-write-changed-and-a-store-is-one-file.md)).
- **The server can say when to pull.** With its event stream open, a change elsewhere starts a pass at once and the 60 second poll slows to 5 minutes ([0159](docs/decisions/0159-the-server-tells-the-apps-when-to-pull.md)).
- **Each kind of record has an adapter** over the store that holds it, such as `connections.json` or `saved_queries.db`.
- **The state file** is one SQLite file per provider and account, and one process holds it at a time. Every commit is sealed and its latest seal is kept in the device's own store, so an old copy put back is noticed ([0074](docs/decisions/0074-the-state-file-refills-the-device-store-and-the-key-readings-are-settled.md)).
- **A batch is saved before it's sent.** After a lost answer the same request goes again with the same key, so the server applies it once ([0066](docs/decisions/0066-the-state-file-keeps-refused-changes-and-per-kind-refills-and-the-engine-rulings-are-settled.md)).
- **Some changes wait for the person.** A pulled value that could run something, lower a protection or send data somewhere else is held for approval ([0044](docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md)), and a conflict in Team Library waits for Keep Mine or Keep Theirs ([0082](docs/decisions/0082-a-team-conflict-decides-the-members-it-contests.md)).
- **Team Library never carries startup commands** or a tunnel's command line, and shared passwords open only for the server the team's copy names ([0079](docs/decisions/0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md), [0126](docs/decisions/0126-a-team-connection-carries-its-kubectl-or-aws-ssm-tunnel-preset-each-member-approved.md)).
- **A policy change waits for commits in flight.** Work that depends on a company policy holds `PolicyGate` from its check until it lands ([0073](docs/decisions/0073-moves-the-account-choice-and-the-policy-gate-are-settled.md)).

## Driver layer

### The contract

A driver has three main parts:

- `DatabaseDriver` says what the engine can do, before anything connects, and opens a connection.
- `Connection` serves the sidebar, the grid and saves, usually from a pool. Every call has a deadline and a cancel token, and stopping a call also stops the statement on the server.
- `EditorSession` is the connection of one editor tab. It streams results to the app, and it stops keeping rows once a run reaches its row or byte limit ([0020](docs/decisions/0020-a-run-keeps-a-byte-limit-of-rows.md)).

A save records each step, so after a lost connection the app can say what reached the database.

[docs/adding-drivers.md](docs/adding-drivers.md) has the whole contract. `docs/drivers/` has a page for each engine.

### SQL scripts

`ScriptPlan` splits a script the way the engine's own command-line client does. The editor, completion, the formatter, the drivers, the read-only check and the history all use it, so they agree on where a statement ends. The rules for each engine are in `crates/core/src/sql_syntax/script/script_rules.rs`.

| Grammar | Splits at | Kept whole across `;` | Beyond standard quotes and comments |
|---|---|---|---|
| PostgreSQL | `;` | dollar-quoted bodies, the `BEGIN ... END` body of a `CREATE FUNCTION` or `PROCEDURE`, parentheses | `E'...'` escapes, nested block comments, backslash escapes only with `standard_conforming_strings` off |
| MySQL, MariaDB | `;`, or the delimiter a `DELIMITER` line sets | nothing | backtick names, `"` strings, `#` comments, `--` only before whitespace, a control character or the end of the text, backslash escapes |
| SQLite, libSQL | `;` | a `CREATE TRIGGER` body, as `sqlite3_complete` reads it | `[name]` and backtick names |
| DuckDB | `;` | `$tag$ ... $tag$` strings | `E'...'` escapes, nested block comments |
| SQL Server | a `GO` line, with an optional count | the whole batch, whatever `;` it holds | `[name]` with `]]` inside, nested block comments |
| Oracle | `;`, and a line that holds only `/`, as SQL*Plus reads one | a PL/SQL block or unit, up to its last `;`, which is sent with it | `q'[...]'` strings, a number that ends at its `f` or `d` |
| ClickHouse | `;` | heredocs, `$tag$ ... $tag$` | backslash escapes in every quote, `//`, `# ` and `#!` comments, nested block comments |
| CQL | `;` | `BEGIN ... APPLY BATCH`, as cqlsh keeps it, and `$$ ... $$` function bodies | `''` inside a string and no backslash escapes, `//` comments, a line comment that also ends at a carriage return |

The editor sends one statement at a time. A failed one stops the rest, except on SQL Server, where each `GO` batch runs on its own, as in sqlcmd.

In MySQL, a trigger or procedure with a `;` in its body goes between `DELIMITER` lines, as in the mysql client:

```sql
DELIMITER //
CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END//
DELIMITER ;
```

### Connecting

`DriverConnector` in `session` turns a saved connection into an open one:

1. It checks the sign-in method, TLS settings and database name against what the driver supports.
2. It opens the route: SSH, or a direct TCP connection.
3. It calls `DatabaseDriver::connect`.
4. It reads the schemas and the default schema's tables.

A cancel is checked between the steps. A step that finishes after a cancel closes what it opened.

### Transports

A driver asks its `Transport` for a stream and doesn't need to know whether it goes through SSH. TLS and Kerberos always check the server name the person typed (`service_endpoint`), never the address of a tunnel.

| | `DirectTcpTransport` (`tablepro-net`) | `SshForwardTransport` (`tablepro-ssh`) | `InProcessForward` (`tablepro-ssh`, `in-process`) |
|---|---|---|---|
| `open` | Resolves the name and races its addresses as Happy Eyeballs does (RFC 8305): families alternate, each attempt starts 250 ms after the last or as soon as one fails, and the lookup and every attempt share one connect timeout | Connects to the forward's Unix socket under the connect timeout | Opens a `direct-tcpip` channel under the channel open timeout |
| Socket options | `TCP_NODELAY`; keepalive after 30 s idle, every 10 s, 3 probes; `TCP_USER_TIMEOUT` 45 s | OpenSSH's own: `ServerAliveInterval=15`, `ServerAliveCountMax=3` | The first hop's dial is a `DirectTcpTransport`'s; SSH keepalives every 15 s, 3 unanswered end the session |
| `reroute` | A new direct transport | A new forward on the same master | A forward on the same session |
| `explain_closed_stream` | Nothing to add | The master's exit, or the "open failed" line ssh printed | Why the session ended |

Some libraries open their own sockets, so they can't take a stream from `open()`:

- **MySQL** gets the host and port, or the path of the SSH socket.
- **Cassandra** connects to a relay on `127.0.0.1` ([Linux 0023](../linux/docs/decisions/0023-loopback-relay-for-cql.md)).
- **Oracle** connects to a relay on `127.0.0.1`, which also does the TLS ([oracle.md](docs/drivers/oracle.md#the-relay)).
- **MongoDB** gets the host and port, or a private relay when it goes through SSH.
- **SAP HANA** connects from a helper program, and needs a TCP address.

A direct MySQL or MongoDB connection therefore has none of the socket options above. The regular check finds a dead server instead.

Android 17 drops an app's packets to the local network until the person allows them, so a dial there only times out. The system keeps the reason on the socket, and `local_network.rs` in `tablepro-net` reads it as the connect starts and every 250 ms after. MySQL and MongoDB keep their sockets to themselves. If their dial has not finished after a second, `Transport::held_back` opens sockets of its own to the same servers and reads the reason there. It ends the dial only when one of them is blocked and no other can answer. A `.local` name fails to resolve instead, which looks like any other unknown name.

On Linux, SSH is the system's OpenSSH client with the person's own `~/.ssh/config`. There's one master process per connection, and its sockets are in a folder only that person can open ([Linux 0013](../linux/docs/decisions/0013-openssh-client-transport.md)). On Windows it runs inside the app ([0009](docs/decisions/0009-in-process-ssh-on-windows.md)). Time spent on a password or host key question doesn't count toward the timeout.

### Trust

| Mode | What it does |
|---|---|
| `Disable` | No TLS |
| `Prefer` | TLS if the server offers it. The certificate isn't checked. PostgreSQL, MySQL and SAP HANA only |
| `Require` | Always TLS. The certificate isn't checked |
| `VerifyFull` | TLS, and the certificate must be trusted and match the server name |
| `Strict` | As `VerifyFull`, with TLS from the first byte. SQL Server only |

A new connection starts on the mode the engine's own client uses ([0014](docs/decisions/0014-tls-mode-of-a-new-connection.md)).

A CA file works only with `VerifyFull` and `Strict`. With `Require` the connection is refused, because the file would be ignored while the person believes the certificate is checked. A certificate or key file must be a regular file of at most 1 MiB.

| Engine | `VerifyFull` trusts | Client certificate | A failure is classified from |
|---|---|---|---|
| PostgreSQL | The system store (rustls-platform-verifier), plus the CA file | Yes | The rustls error |
| ClickHouse | The system store (rustls-platform-verifier), plus the CA file | Yes, as the login, with no password sent | The rustls error |
| libSQL | The system store (rustls-platform-verifier), plus the CA file | Yes, beside the token | The rustls error |
| MySQL, MariaDB | The system store (rustls-platform-verifier), plus the CA file | Yes | The rustls error |
| Redis | The system store (rustls-platform-verifier), plus the CA file | Yes | The rustls error |
| MongoDB, through SSH, or one host with a CA file | The system store (rustls-platform-verifier), plus the CA file | Yes | The rustls error |
| MongoDB, otherwise | The system store and the CA file as one PEM bundle (`tablepro_net::tls::ca_bundle_pem`), written to a private file the mongodb crate reads once as its only roots | Yes | The rustls error |
| SQL Server | The system store (rustls-platform-verifier), plus the CA file | No | rustls's message text, because tiberius keeps nothing else |
| Oracle | The system store (rustls-platform-verifier), plus the CA file, checked against the server name and not the relay's address | Yes, beside the password | The rustls error |
| Cassandra, ScyllaDB | The system store (rustls-platform-verifier), plus the CA file, checked against the server name and not the relay's address (`FixedNameVerifier`) | Yes, with the password login | The rustls error |
| SAP HANA | In its helper program (`apple/Native/HanaBridge/internal/hana/tls.go`): the system store, or only the CA file if there is one | Yes | The helper's answer |
| SQLite | No TLS | | |
| DuckDB | No TLS | | |

A server whose own certificate is in the CA file is trusted, even when the certificate is marked as an authority, as `openssl req -x509` marks one. Only MongoDB with other hosts, a replica set or a seed list refuses that one ([0169](docs/decisions/0169-every-driver-checks-a-server-with-the-core-s-verifier.md)).

Except on SAP HANA, a CA file adds to the trusted roots and doesn't replace them, and TLS is rustls with aws-lc-rs ([Linux 0009](../linux/docs/decisions/0009-crypto-provider-and-sources.md)). What each TLS failure means: [docs/error-handling.md](docs/error-handling.md#tlsfailure-and-its-remedies).

### Liveness and deadlines

| Bound | Value |
|---|---|
| TCP connect, the name lookup and every address together | 10 s |
| Login, including TLS | 15 s |
| TCP keepalive | after 30 s idle, every 10 s, 3 probes |
| `TCP_USER_TIMEOUT` | 45 s |
| Probe | 5 s |
| Wait for a pool slot | 5 s |
| Cancel grace, after a stop | 5 s |
| SSH handshake, paused while a prompt is open | 20 s |
| SSH forward request | 10 s |
| SSH keepalive | every 15 s, 3 missed |
| Close | 10 s |

On top of these, `DefaultDeadlines` gives reading metadata 15 s, a page or a count 60 s and row changes 120 s. Schema changes have no deadline. A call returns within its deadline plus the cancel grace.

### Sessions and health

A `Session` is one open connection. It checks the server every 30 seconds, except one whose service suspends an idle database (`host_suspends_when_idle`): a check would keep it running and billed, so it is checked when it is used. After three checks in a row without an answer, or as soon as the driver says the link is gone, it reconnects, waiting 5 seconds at first and up to 60.

- **Some failures wait for the person**: a wrong password, a TLS problem, wrong settings or an SSH host key to review.
- **A read that lost its connection runs once more** after the reconnect. A save never does, since it may have reached the server.
- **The app reports network changes and sleep.** A session whose server can't be reached waits, and reconnects when it can. Through the FFI that is `DatabaseSession::reachability`, which speaks for the device's network rather than one server, so a MongoDB seed list and a replica set wait too.
- **An app that comes back asks for a check, not a reconnect.** `check_connection` leaves a connection that answers alone, with its open transaction, and dials again only one that is gone. `reconnect` always dials.
- **A changed SSH host key is never accepted without asking.** After the person agrees, ssh itself checks and saves the key.

`SchemaCatalog` holds the schemas, tables and columns the window has read. Views that ask for the same thing share one read, and a failed refresh keeps the old list.
