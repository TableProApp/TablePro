# Architecture

The shared core is the Rust workspace's UI-free crates under `core/crates`: the domain types and the driver contract, one crate per database engine, the network and SSH transports, sessions, storage, the MCP server, the AI client, and the library other languages load. Each platform's app builds on them with a native UI: the GTK app in `linux/` directly, the Windows app in `windows/` through `ffi`, and the Swift app through `ffi` one slice at a time ([ADR 0001](docs/decisions/0001-shared-core.md), [ADR 0010](docs/decisions/0010-macos-on-the-core.md)). `linux/ARCHITECTURE.md` covers the Linux app.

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
├── sync/                          the sync engine for TablePro Sync and iCloud, its state file and the key flows
│   └── testing/                   dev-only fakes: the /v2 server, CloudKit, the device store, the state file, the key flows
├── sync-host/                     one app's running sync over its stores: the engines, routing, moves, secrets, Team Library
├── mcp/                           the MCP server: transport, token and tools
├── cli/                           the tablepro command line: parsing, the MCP client and the output formats
├── terminal/                      the terminal engine: VT state, sessions, frames and a connection's own client
├── ghostty-vt-sys/                libghostty-vt built with Zig from sha256-locked sources, and its bindings
├── ffi/                           the library C# and Swift load: one UniFFI API, the grid's and the terminal's C ABI
├── bindgen/                       uniffi-bindgen-swift, which writes the Swift bindings from a built ffi
├── test-fixtures/                 dev-only container fixtures with a generated PKI
├── test-support/                  dev-only fakes and the conformance suites
└── drivers/
    ├── postgres/                  tokio-postgres
    ├── mysql/                     sqlx-mysql, MySQL and MariaDB
    ├── sqlite/                    sqlx-sqlite
    ├── duckdb/                    duckdb, with DuckDB compiled in
    ├── mssql/                     tiberius
    ├── clickhouse/                clickhouse over hyper
    ├── cassandra/                 scylla, Cassandra and ScyllaDB
    ├── redis/                     redis-rs
    └── mongodb/                   the mongodb crate
```

## Dependency graph

| Crate | Depends on |
|---|---|
| `core` | no workspace crate |
| `net`, `storage` | `core` |
| `process` | no workspace crate |
| `ssh` | `core`, `process`, and `net` with its `in-process` feature |
| `foreign-import` | `core`, `storage` |
| `records` | `core`, `storage` |
| `drivers/postgres`, `drivers/mysql`, `drivers/mssql`, `drivers/clickhouse`, `drivers/cassandra`, `drivers/redis`, `drivers/mongodb` | `core`, `net` |
| `drivers/sqlite`, `drivers/duckdb` | `core` |
| `session` | `core`, `net`, `process`, `ssh`, `storage` |
| `mcp` | `core`, `session`, `storage`; `net` on Windows |
| `cli` | no workspace crate |
| `ghostty-vt-sys` | no workspace crate |
| `terminal` | `core`, `process`; `ghostty-vt-sys` on macOS, Linux and Windows |
| `ai` | `core`, `net` |
| `cloud-api` | no workspace crate |
| `account` | `cloud-api`, `core`, `storage` |
| `keys` | no workspace crate |
| `sync` | `account`, `cloud-api`, `core`, `keys`, `records`, `storage` |
| `sync/testing` (`tablepro-sync-testing`) | `keys`, `records`, `sync` |
| `sync-host` | `account`, `core`, `keys`, `records`, `session`, `ssh`, `storage`, `sync` |
| `ffi` | `account`, `ai`, `cli`, `core`, `foreign-import`, `keys`, `mcp`, `net`, `process`, `records`, `session`, `ssh`, `storage`, `sync`, `sync-host`, every driver behind its default `engines` feature, and `terminal` behind its `terminal` feature |
| An app, such as `linux/crates/app` | every crate above, and its platform crate |

Rules, enforced by review:

- `core` depends on **no other workspace crate**. It holds the domain types and the driver contract, and no I/O beyond the traits and the file identity the file engines share.
- `net` and `storage` depend on `core` only, and `ssh` on `core`, `process` and, for the in-process transport's first dial, `net`.
- `process` depends on no workspace crate. It reads the user's login-shell environment once per process, finds a tool on that PATH and then in the folders installers leave off it, and is the one place in `core/` and `linux/` that makes a `std` or `tokio` `Command`: `Program` is an absolute, checked file, and `command` sets the PATH and the environment the caller names. `pty::spawn` starts a program on a pseudo-terminal under the same rules: through pty-process from `command` on Unix, and through the one `CreateProcessW` call in `pty/windows.rs` on Windows ([0132](docs/decisions/0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md)). `PtyChannel` is that child, or a shell on another machine, as a terminal drives it. Clippy's `disallowed-methods` and `scripts/ci/check-rust-process-launches.py` hold every other file to it ([0131](docs/decisions/0131-tools-are-found-through-the-login-shell-environment.md)).
- `foreign-import` depends on `core` and `storage`. It reads other apps' files and never a platform service: a keychain, Credential Manager, the Secret Service, DPAPI or an installed-app lookup comes in through `ForeignHost`.
- `records` depends on `core` and `storage`. It holds what a synced record is ([0051](docs/decisions/0051-sync-protocol-and-record-rules.md), [0052](docs/decisions/0052-synced-records-have-canonical-ids.md), [0054](docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md)) and no transport: CloudKit's operations stay the host's, and the service's are `tablepro-sync`'s.
- Each `drivers/<engine>` crate depends on `core`, on `net` when it speaks TLS or dials TCP, and on `process` when it starts a program. **Drivers never depend on each other, on `session` or on `ssh`.**
- `session` depends on `core`, `net`, `process`, `ssh` and `storage`, and on no driver outside its tests: it reaches drivers through `DriverRegistry`, and SSH through the `SshTunnels` the app passes in. `process` is there for `PtyChannel`, the shell `Session::open_ssh_shell` opens on the tunnel's SSH host ([0144](docs/decisions/0144-a-terminal-opens-a-shell-on-the-ssh-host-of-a-session-s-tunnel.md)). Its Docker tests take `tablepro-driver-postgres`, `tablepro-driver-redis` and `tablepro-driver-mongodb` as dev-dependencies.
- `mcp` depends on `core`, `session` and `storage`, on `net` on Windows for a peer's user, and on no driver outside its tests. It reaches the windows and the user through the `McpHost` trait the app implements.
- `cli` depends on no workspace crate: it speaks to the app's MCP server over HTTP and reaches the port, the token and the app's state through the `Host` trait the app implements ([0018](docs/decisions/0018-command-line.md)).
- `terminal` depends on `core` and `process`, and on `ghostty-vt-sys` where a terminal runs: macOS, Linux and Windows, not iOS. It owns the sessions' reader and writer threads and wakes its owner through a callback; an app draws the frames a view fetches, sends keys, mouse and paste, and clears the terminal through the session. A shell's prompt marks, a program's clipboard writes while the view has focus and its notifications reach the app as the session's calls and events, and nothing reads the clipboard ([0139](docs/decisions/0139-a-terminal-takes-prompt-marks-clipboard-writes-and-notifications.md)). `a11y::TextModel` gives a screen reader a frame's text with offsets in Unicode scalars and UTF-16 units, built by the view from the frame it shows, and a frame carries its cells' OSC 8 links. `cli` plans a connection's own client, from a request's `tablepro-core` types through `target_from_request` and `prepare`, so the crate needs no `session`, or through `prepare_script` to run a tab's SQL from a file ([0145](docs/decisions/0145-a-connection-s-client-runs-a-file-and-exits.md)), and `credentials` keeps that client's secret files in a folder only the user can open ([0132](docs/decisions/0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md), [0133](docs/decisions/0133-a-session-opens-its-own-client-in-a-terminal.md)).
- `ghostty-vt-sys` depends on no workspace crate. Its `build.rs` never downloads: it builds the tarballs `ghostty-vt.lock` pins with Zig 0.17.x, or links the prefix `GHOSTTY_VT_LIB_DIR` names.
- `ai` depends on `core` and `net`. It speaks the providers' protocols and builds the prompts from what the app hands it; the app decides what a prompt may carry.
- `cloud-api` depends on no workspace crate. It holds the `/v2` client `build.rs` generates from `openapi/v2.openapi-3.0.json`, what a call's problem or 429 answer means, and the one HTTP client a TablePro server is called through; the caller brings the token. `core/scripts/update-cloud-api.sh` refreshes the document.
- `keys` depends on no workspace crate and does no I/O: no tokio, network or SQLite. It holds ADR 0056's encodings, key objects and checks over aws-lc-rs, and HPKE from rustls's aws-lc-rs module ([0056](docs/decisions/0056-end-to-end-keys-per-account-and-device.md), Libraries), and the fingerprint QR code's modules over `qrcode` ([0110](docs/decisions/0110-the-core-encodes-the-fingerprint-qr-code.md)); the flows and the state file build on it.
- `sync` depends on `account`, `cloud-api`, `core`, `keys`, `records` and `storage` ([0054](docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), Crates). It takes `core` directly for the history's credential rules (`sql_syntax::HistoryRecording`), which keep an entry with a credential on the device, and for the connection's domain types its record maps. Its `api` module holds the contracts its parts build against: the transports, the state file, the device store, the record adapters, the key flows and the control surface `ffi` wraps. CloudKit, the device store and each app's settings reach it through traits the app implements; it never names CloudKit's framework.
- `sync-host` depends on `account`, `core`, `keys`, `records`, `session`, `ssh`, `storage` and `sync` ([0103](docs/decisions/0103-the-sync-host-moves-out-of-ffi-into-its-own-crate.md)). Its `SyncHost` runs one app's sync over the stores and services the host passes in `OpenParts`: `session` for the runtime's tasks, `ssh` to refuse a team copy's tunnel. `ffi` wraps it for the Swift and C# apps; the Linux app, which opens no sync yet, will open it directly.
- `account` depends on `cloud-api`, `core` and `storage`. It reaches the browser, the keyring and the machine ID through what the app passes in ([0016](docs/decisions/0016-tablepro-accounts.md)). Its `PolicyGate` orders a managed policy change against the sync commits that act on the policy ([0073](docs/decisions/0073-moves-the-account-choice-and-the-policy-gate-are-settled.md)).
- `ffi` stands in for an app outside Rust: it names every driver and passes the host's services in. No other core crate depends on it.
- No core crate depends on a GUI toolkit or on a platform crate. An app, or `ffi` for one outside Rust, is the only crate that names every driver.
- `test-support`, `test-fixtures` and `sync/testing` are dev-dependencies, with one exception: `session` takes `test-support` as an optional dependency behind its `fakes` feature, which only an app's dev-dependencies turn on.

Consequences:

- Adding a driver does not touch `core`, `session`, `storage` or any other driver, unless it is the first engine of its data model ([Linux ADR 0021](../linux/docs/decisions/0021-engines-without-sql.md)).
- Drivers are tested against `core` traits without pulling a GUI.

## Platforms

Every core crate builds for Linux, Windows (x64 and Arm64) and macOS; `.github/workflows/core.yml` checks them and runs `tablepro-core`'s, `tablepro-process`'s and the terminal's tests on Windows and macOS. What a platform does its own way reaches the core in one of two forms.

A value or a trait the app passes in:

| Seam | Linux app | An app through `ffi` |
|---|---|---|
| `StoragePaths` | `tablepro_linux_platform::storage_paths`, GLib's XDG directories | `HostConfig.storage_dir`, one folder for every root |
| `SecretVault` and `SecretItems`, labelled through `SecretLabeler` and `SecretItemLabeler` | `tablepro_linux_platform::SecretStore`, the Secret Service through oo7 | `Core::with_system_secrets`, the platform's store the core reaches itself (below); `HostSecrets`, a callback interface, for a host with a store of its own |
| `SshTunnels` | `tablepro_ssh::SshServices`, the system OpenSSH client | `tablepro_ssh::InProcessSsh`, behind `tablepro-session`'s `in-process-ssh` feature ([ADR 0009](docs/decisions/0009-in-process-ssh-on-windows.md)) |
| `ProcessHold` | `gio::Application::hold` | none |
| `RefreshTokenVaults`, `BrowserLauncher`, `WebAuthenticator`, `MachineId`, `AppClient` and `ServerSettings` (`tablepro-account`) | the keyring through `SecretStore`, one item per sign-in; `gtk::UriLauncher`, `MachineId::derive` of what `tablepro_linux_platform::read_machine_id` reads, `AppClient::LINUX`; the server the organization's `policy.json` or the person names, or tablepro.app ([Linux ADR 0051](../linux/docs/decisions/0051-company-server-sign-in-and-the-policy-file.md)) | the Core's secret store, one item per server; the `HostBrowser` callback; Windows: `MachineId::derive_machine_guid` of the registry's MachineGuid and `AppClient::WINDOWS` ([ADR 0026](docs/decisions/0026-the-windows-app-signs-in-through-the-ffi.md)); the Mac: the `HostWebAuthenticator` callback, its own 64-hex machine ID, `AppClient::MACOS` and its managed policy ([ADR 0047](docs/decisions/0047-the-apple-apps-sign-in-through-the-core.md)) |
| `Host` (`tablepro-cli`) | `LinuxHost` in the app crate: the port and switch from GSettings, the token read from the keyring, `NameHasOwner` for a running app, each connection's peer checked by `Host::verify_peer` through `tablepro_net::loopback_peer_is_ours` | `WindowsHost` in `ffi`'s `command_line`, for the `tablepro-cli` program: the port and switch from the app's `settings.json`, the token read from Credential Manager, the app's process id from the `runtime\app.lock` it holds, each peer checked to be that process through `tablepro_net::loopback_peer_process` ([0036](docs/decisions/0036-mcp-and-the-command-line-through-the-ffi.md)) |
| `McpHost` (`tablepro-mcp`) | `GtkMcpHost` in the app crate: sessions from the session registry, the write question in the connection's window | `ffi`'s own: sessions `connect_saved` opened, and the `McpAppHost` callback to open a connection and ask about a write ([0036](docs/decisions/0036-mcp-and-the-command-line-through-the-ffi.md)) |
| `CloudKitTransport` (`tablepro-sync`) | none | the Apple apps' `CloudKitTransport`, an async foreign trait `TableProSyncTransport` implements over CloudKit's operations ([0054](docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md)); none on Windows |
| `HostDeviceStore` (`tablepro-sync`): the device keys, the account keys and the state file's anchor, never synced | none yet: the Linux app opens no sync, and will pass its own to `tablepro-sync-host`'s `OpenParts` | the `HostDeviceStore` callback, whose `present` says whether the host keeps a store at all, asked once as sync opens ([0074](docs/decisions/0074-the-state-file-refills-the-device-store-and-the-key-readings-are-settled.md)), and whose `account_items` lists an account's key items from the store's own listing for Sign Out ([0087](docs/decisions/0087-released-key-devices-stay-out-of-push-back-a-removal-names-its-key-device-and-the-device-store-lists-an-account-s-keys.md)); the Apple apps' Keychain items that never sync; on Windows the core's own Credential Manager items with local machine persistence, listed with `CredEnumerateW` |
| `HostSettings` (`tablepro-sync`) | none yet: the Linux app opens no sync, and will pass its own to `tablepro-sync-host`'s `OpenParts` | the `HostSettings` async foreign trait, whose `apply` returns once the write is on disk |
| `DeviceSecrets` (`tablepro-sync`): the secrets `secret_envelope` seals and lands ([0076](docs/decisions/0076-personal-envelopes-go-up-from-the-device-secret-store-and-land-on-the-record-they-were-sealed-for.md)) | none yet: the Linux app opens no sync, and will pass `tablepro-sync-host`'s `CoreSecrets` over its `SecretStore` | `tablepro-sync-host`'s `CoreSecrets`: each kind the app names through its `HostSyncedSecrets` callback, which the Mac passes for every secret it syncs ([0077](docs/decisions/0077-the-app-lands-every-synced-secret-it-names.md)); a connection's password, SSH password and key passphrase it leaves out through the Core's `SecretVault`; Windows passes none |
| `ForeignAppDirs` and `ForeignHost` (`tablepro-foreign-import`) | `tablepro_linux_platform::foreign_app_dirs`, the host's XDG directories inside a Flatpak, and `PlainHost`: no other app's store | `ForeignAppDirsArg` from the app; on Windows `ffi`'s own host with the user's DPAPI and Credential Manager's generic credentials ([0033](docs/decisions/0033-foreign-import-and-result-editing-through-the-ffi.md), [0039](docs/decisions/0039-dbx-passwords-from-its-key.md)), elsewhere `PlainHost` |

A `cfg` split inside a crate:

| What | Linux | macOS | Windows |
|---|---|---|---|
| `FileIdentity` and the descriptors that hold a file (`tablepro-core`) | device and inode, `/proc/self/fd` | device and inode, `/dev/fd` read with fstat | volume and file index; a claim alone holds the file |
| The private safe write (`tablepro-storage`) | temporary 0600 file, fsync, rename, directory fsync | the same | temporary file, fsync, rename |
| `TCP_USER_TIMEOUT` (`tablepro-net`) | set | not set | not set |
| SQLite | the distribution's | bundled | bundled |
| DuckDB's file lock while a file is replaced | fcntl | fcntl | LockFileEx |
| SQL Server integrated login | MIT Kerberos, behind the `kerberos` feature | the system's GSS framework, behind the `kerberos` feature | SSPI, NTLM only (winauth) |
| `ffi`'s system secret store | none | none | Credential Manager, generic credentials named `TablePro/connection/<id>/<kind>`, a profile's `TablePro/ssh-profile/<id>/<item>` and `TablePro/credential-profile/<id>/<item>`, which also keep the profile secrets TablePro Sync lands ([0088](docs/decisions/0088-windows-keeps-profile-secrets-in-credential-manager.md)), `TablePro/<item>`, `TablePro/account/<sign-in key>/refresh-token` and the MCP token per data folder, `TablePro/mcp-token/<folder digest>`; a secret over a credential's 2,560 bytes goes on in `<name>/1`, `<name>/2`, each part carrying a `TablePro_Parts` attribute with its write, part count and length (`credential_parts`) |
| The account's machine ID (`ffi`) | not read | not read | `HKLM\SOFTWARE\Microsoft\Cryptography\MachineGuid`, from the 64-bit view |
| The OS user an install ID names (`tablepro-account`, ADR 0097) | the uid, `getuid` | the same | the SID of the process token |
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

Each boundary error has a stable `code()`, such as `driver.timeout` or `ssh.host_key_changed`, so a UI outside Rust can word it from the code and the variant's fields. The core holds no translation; `linux/docs/error-handling.md` has the error types and how the Linux app words them.

## Bindings

`ffi` is the library an app outside Rust loads: the Windows app as a DLL, the Apple apps as a static library in an XCFramework, built without the `engines` feature by `apple/scripts/build-core.sh`. Core ADRs 0002, on the bindings, 0003, on result windows, and 0009, on the macOS slices, hold the reasons.

- One UniFFI API. `Core` lists the engines with the family each is listed under, opens a file, connects a saved connection or tests one from a form, and parses a connection URL with `tablepro_core::connection_url`, refusing one that needs a setting its record has no field for. Its `ConnectionLibrary` reads and changes the saved connections with their details and device-only settings, groups, favourites, tags and SSH and credential profiles in `connections.json` and stores their secrets, and gives the Apple apps the library's CloudKit records and merges a pull into it (`tablepro_records::cloudkit::library`). A `DatabaseSession` reads the catalog one level at a time, writes a table's sorted page at an offset and counts the table, writes a query re-run with a sort (`docs/decisions/0007-sorting-a-result.md`), picks the statement at a caret with the session's grammar (`statement_at`), says what completes at a caret for an editor in one of the server's databases as a `CompletionList` that ranks again for each word typed, read from the catalog the other views share (`complete`, over `tablepro_core::sql_syntax::completion` and `tablepro_session::completion`), says what Safe Mode lets an editor run do at the session's level and takes a level saved while it is open (`gate_run`, over `SafeModeLevel::gate`, and `set_safe_mode`), reports and waits on the session's health, opens a `QueryEditor`, and opens a `TableEditor`, which plans a table tab's typed edits into a `RowSave` and runs it (`docs/decisions/0019-row-edits-through-the-ffi.md`). `QueryEditor::run` returns a `QueryRun` at once; the app drains its events after a `RunListener` call, which comes only when no earlier one is waiting to be drained, and the last says which transaction the editor is left in. Each result set is a `ResultSet`, whose `sorted` gives the rows it holds in a column's order.
- `Core::open_account` opens the TablePro account as an `AccountService`, whose `AccountListener` only signals that `status()` changed. It also shares links: `create_share` builds a result's snapshot from a `ResultSet` in Rust, and a table page's `view_sql` is the query its view stands for ([ADR 0027](docs/decisions/0027-share-links.md)). `create_share` takes the share sheet's Keep, Mask or Remove for each column, and `ResultSet::share_masking`, `share_preview` and `share_summary` start the sheet's columns from the detectors and show and count what a share sends ([ADR 0028](docs/decisions/0028-data-masking.md)). `scan_sql_for_secrets`, `scan_columns_for_secrets`, `scan_sql_for_personal_data` and `share_token_from_link` are functions of their own. So are `format_sql` and `format_sql_selection`, which reformat a script or a selection through `tablepro_core::sql_syntax::format` and keep a statement as typed where the formatter would change its tokens.
- `Core::open_sync` gives a `SyncService`, a thin wrapper of `tablepro-sync-host`'s `SyncHost`, over this Core's folders and stores and an optional `AccountService`, which may come from another Core: the status, a pass now, a wake that brings the scheduler's next pass forward, never ahead of a retry delay it holds, the provider and the moves between providers, the approvals, the team conflicts, the held records, the history window and every key flow a person starts ([0054](docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), [0056](docs/decisions/0056-end-to-end-keys-per-account-and-device.md)). `fingerprint_qr_modules` is a function of its own: a fingerprint's QR code as modules an app draws ([0110](docs/decisions/0110-the-core-encodes-the-fingerprint-qr-code.md)). `approvals` lists the values a pull brought that wait for the person, one entry per record, decided per value or per record; a row holds its member back only while the store keeps the value it held back, so the person's own later edit goes up ([0085](docs/decisions/0085-the-device-s-own-value-outlives-a-review-a-deletion-it-keeps-and-a-group-a-pull-deletes.md)), and the status shows `NeedsApproval` in place of a resting phase while any wait ([0044](docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md), Fields a pull applies only with approval). Its `SyncListener` only signals that the status, the keys or the values waiting changed. The app calls `close` when it lets a service go, after which no pass runs on it ([0086](docs/decisions/0086-a-move-reads-the-zone-s-deletions-another-provider-ends-a-move-and-the-app-closes-sync.md)). `CloudKitTransport` and `HostSettings` are async foreign traits (`uniffi::export(with_foreign)`), and `HostDeviceStore`, `HostSyncedSecrets` and the Mac's `HostLegacyMirror`, which reads and writes the Swift engine's metadata while the previous stable runs it, are callback interfaces. Sync, below, has the engine's parts.
- `set_core_log_sink` hands the core's `tracing` events to the host's log (`CoreLogSink`) from a thread of their own, never under a core lock, dropping and counting what a slow host leaves behind. Only the core's own crates log there. An event's callsite and its `code`, `kind`, `reason` and `count` fields are public; its text and every other field are private. The Linux app links the crates and logs them through its own subscriber.
- `Core::report_library_writes`, `peek_library_writes` and `ack_library_writes` report the library writes the core commits itself, a sync pull's among them, to a host that tags `connections.json` and re-tags only a digest the core reports, the Mac. While the core holds the lock beside the file, each write is recorded in `connections.json.written` before the file is written, sealed with the host's key, and stays until the host acknowledges it, so a host that stops between its peek and its tag write gets the same reports again. The newest 64 are kept, and a record anyone else wrote there is dropped. A host's own `replace_library` or `rebuild_library` returns its digest instead (`linux/docs/storage.md`, Connection metadata).
- `Core::saved_query_database` opens `saved_queries.db` once per Core as a `SavedQueryDatabaseStore`: the saved queries, their folders, favourites and table folders. `Core::store_files` names the history's folder and both database files before either opens, creating nothing ([0069](docs/decisions/0069-the-query-history-is-a-store-of-its-own-and-saved-queries-move-to-their-own-file.md)).
- `Core::ai_assistant` gives an `AiAssistant` over the core's one AI client and its secret store: it says whether a provider's key is kept and keeps or removes one (the key never crosses back), lists the provider's models, reads a session's catalog into the system prompt of a conversation (`start_conversation`), and streams a reply as an `AiReply`, drained after an `AiReplyListener` call as a run is. Both refuse a saved connection whose AI policy is Never with `ai.blocked`; asking under Ask is the app's ([ADR 0032](docs/decisions/0032-ai-through-the-ffi.md)).
- `Core::mcp_server` gives an `McpService` that runs the MCP server on the sessions `connect_saved` opened, keeps its token in the Core's secret store, and asks the app to open a connection or approve a write through `McpAppHost`; `McpListener` only signals that `status()` or `seen_clients()` changed. The package also builds `tablepro-cli`, the Windows package's command ([0036](docs/decisions/0036-mcp-and-the-command-line-through-the-ffi.md)).
- `Core::foreign_sources(dirs, depth)` lists the other apps over `tablepro_foreign_import::sources_blocking`, each with its availability (`Unreadable` with a code when its data is there and cannot be read), password offer, and whether it starts ticked or preselected; `ScanDepthTag::Presence` reads no count. `ForeignImportReview::apply` returns the ids it wrote in `ForeignImportOutcome.connection_ids` ([0057](docs/decisions/0057-a-setup-guide-shows-on-an-empty-library.md)). `keymap_preset(id, platform)` and `keymap_presets(platform)` read `tablepro_core::keymap` for the platform named, never the build target ([0058](docs/decisions/0058-shortcut-presets-from-one-file.md)).
- The grid reads a `ResultSet` through the C ABI in `src/window_abi.rs`: `tablepro_cursor_fetch` packs the display text of one visible range, and `tablepro_cursor_free` ends the cursor. The editor reads SQL there from its own UTF-16 text: `tablepro_syntax_tokens` gives the highlight tokens, and `tablepro_script_statements` every statement as `ScriptPlan` splits the text for `statement_at` and the drivers.
- `open_terminal` starts a shell or a saved connection's own client as a `TerminalSession`, with `terminal_cli_gate`, `terminal_cli_route`, `terminal_cli_flavour` and `terminal_sweep_credentials` beside it. They exist on every slice; without the `terminal` feature each answers `terminal.unavailable`. The session's wake hops to the runtime before `TerminalListener` runs, and no call reaches the listener once the session drops. Its one view at a time, from `open_view`, is read through `src/terminal_abi.rs`: `tablepro_terminal_view_fetch` packs the viewport, `tablepro_terminal_view_announcement` gives the text a screen reader speaks, and `tablepro_terminal_view_free` ends the view ([0132](docs/decisions/0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md)).
- A `DatabaseSession` opens its own client: `terminal_client` names the engine, the tools to locate, the route and the gate at the session's level, and `open_cli_terminal` refuses what the gate or the route refuses before the keyring is read, then plans the client with the stored secret, which never crosses. `TerminalSession` also clears (`clear`) ([0133](docs/decisions/0133-a-session-opens-its-own-client-in-a-terminal.md)).
- `terminal_ssh_shell` names the SSH host of a tunnelled session and the same gate, `open_ssh_shell_terminal` opens its shell on the tunnel's SSH session, and `TerminalSession::connection_lost` tells a shell its connection took from one that exited ([0144](docs/decisions/0144-a-terminal-opens-a-shell-on-the-ssh-host-of-a-session-s-tunnel.md)). `TerminalAppShell` is the same terminal over a channel the app opened, for the macOS app's own SSH sessions: a descriptor for the bytes, a callback interface for resize and close, and `exited`.
- `tool_environment`, `refresh_tool_environment`, `locate_tool` and `locate_tools` give the app the login shell's PATH, its toolchain variables and the tools found on it, over `tablepro_process::HostEnvironment` ([0131](docs/decisions/0131-tools-are-found-through-the-login-shell-environment.md)). The app starts the program itself.
- The library owns one tokio runtime. Each async export runs on it and is aborted when the foreign side drops the call; a `CancelToken` stops it sooner, since UniFFI cannot cancel.
- A result set keeps each `ResultBatch` as the driver built it, a chunk of typed column lanes with the columns its rows arrived under, and joins small batches into the last chunk. A window, a copy and an export write each cell's kind byte, `raw` and the exact text `tablepro_core::export::value_text` writes as they read it. A sort orders the store's own cells off its lock and can be cancelled ([ADR 0096](docs/decisions/0096-results-travel-and-are-kept-as-typed-columns-and-the-byte-limit-charges-what-the-store-keeps.md)).
- A `CoreError` carries the `code()` of each error from the outermost in; the innermost decides. A driver's error also carries its `ErrorCategory` and that category's recovery steps.
- What a screen shows that holds no word crosses as tags and numbers, and each app words it ([0122](docs/decisions/0122-a-screen-s-states-counts-and-codes-live-in-the-core-and-each-app-words-them.md)): `resolve_pane_state`, `PendingSummary.changes`, `QueryRun::outcome_summary`, `duration_display`, `transfer_outcome`, the History pane's filter (`history_pane_filter_default`, `history_pane_filter_is_default`, `history_pane_search`), `safe_mode_axes` and `safe_mode_for_tile`, and `keymap_action_context` and `keymap_conflicts`, all in `src/ui_model.rs`, `src/history_filter.rs` and `src/keymap.rs` over `tablepro_core::ui_model`.
- A secret crosses as the `SecretString` custom type, a `String` to the app, so Rust holds it in `secrecy` from the lift and wipes it on drop. Still plain: the serialized buffer UniFFI frees for a record, enum, option or callback answer that carries one; for a secret going to the app (`HostSecrets::store` and `store_item`, `HostSyncedSecrets::store`, `ParsedConnectionUrl.password`), the `String` lowered and its buffer; the device keys, account keys and anchor items `HostDeviceStore` loads and stores, which cross as plain bytes, wrapped in `Zeroizing` only once back in Rust; every string the app holds, which the generated C# records also print in full. The blob Credential Manager hands back is wiped before `CredFree`.

How the bindings are generated, and where they live: `windows/AGENTS.md`, Bindings, for C#, and `apple/AGENTS.md`, Repository map, for Swift.

## Sync

One engine in `tablepro-sync` syncs every app with TablePro Sync and the Apple apps with iCloud ([0054](docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md)). `tablepro-records` holds what a record is, `tablepro-keys` the end-to-end crypto with no I/O, `tablepro-cloud-api` the `/v2` client, and `tablepro-account` the sign-in and the policy gate.

- **The crate's modules.** `api` holds the contracts: the transports, the state file, the device store, the record adapters, the key flows and the control surface. `engine` holds what both providers share: the diff that decides what goes up, the settle step that meets a pulled copy, batching, the stop, backoff and the scheduler. `service` runs the TablePro Sync pass, its pull, push, refills, account choice and Team Library over `http`, the signed `/v2/sync` transport. `cloudkit` runs the iCloud pass over the host's `CloudKitTransport`, with the downgrade mirror in `cloudkit::legacy`. `moves` holds the moves between providers, `keys` the key flows of [0056](docs/decisions/0056-end-to-end-keys-per-account-and-device.md), and `state` the state file.
- **The state file.** One SQLite file per provider and account, `<state>/sync/service/<digest>.db` or `<state>/sync/icloud/<digest>.db`, in WAL mode with `secure_delete` on, at schema 3 ([0086](docs/decisions/0086-a-move-reads-the-zone-s-deletions-another-provider-ends-a-move-and-the-app-closes-sync.md)). One process holds it, under a lock file beside it. Every commit seals it with the state MAC and anchors it in the device store (0054, Integrity and freshness), except on a host that declares no store, whose file is unsealed. `api::state::Table` lists its tables in digest order ([0074](docs/decisions/0074-the-state-file-refills-the-device-store-and-the-key-readings-are-settled.md)).
- **Adapters.** Each kind has a `RecordAdapter` over its core store, which names the store whose identity puts the kind into refill: `connections.json` for connections, groups, tags, projects and SSH and credential profiles; `saved_queries.db` for saved queries, their folders, favourites and table folders; `history.db` for history entries; `team_library.json` for Team Library and its sealed team envelopes ([0079](docs/decisions/0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md)); the host's `HostSettings` for settings; and the device's secret store, through `DeviceSecrets`, for personal envelopes ([0076](docs/decisions/0076-personal-envelopes-go-up-from-the-device-secret-store-and-land-on-the-record-they-were-sealed-for.md)). Each store's write path tells a `StoreJournal` which records each commit wrote and deleted, and the journal asks every engine that listens for a pass ([0060](docs/decisions/0060-the-change-journal-names-the-records-each-write-changed-and-a-store-is-one-file.md)). The diff against the bases, not the journal, decides what goes up.
- **The outbox.** On TablePro Sync, a scope's batch in flight keeps its idempotency key and request digest in `outbox` before it is sent. The same request within the server's retention reuses the key, so a retry after a lost answer is the same request, and the answer goes into the bases in one commit with the outbox cleared. `refused` keeps what the server refused, so a pass sends it again only once it changed ([0066](docs/decisions/0066-the-state-file-keeps-refused-changes-and-per-kind-refills-and-the-engine-rulings-are-settled.md)).
- **Write reports.** A library write the engine commits reaches a host that tags `connections.json` through `peek_library_writes` and `ack_library_writes` (Bindings, above).
- **Team Library.** A team connection crosses as the Mac's bundle (`ExportableConnection`), which `adapters::library::team_bundle` and `team_connection` map to and from a saved connection for every platform; startup commands and Local only never go out, and a tunnel command goes only as a kubectl or AWS SSM preset, never its command line or executable path, which the core refuses to connect through ([0126](docs/decisions/0126-a-team-connection-carries-its-kubectl-or-aws-ssm-tunnel-preset-each-member-approved.md)). Its secrets go up as team envelopes sealed under the team key when a publish names them, read from the device's secret store for a saved connection, and a member opens them at use only for the destination the team's copy names (`team_connection_secrets`, [0079](docs/decisions/0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md)). An edit of a team copy names only the secrets it changes, and a connection's envelopes written here wait with its open conflict ([0080](docs/decisions/0080-team-secrets-follow-their-connection-s-conflict-and-an-edit-names-what-it-changes.md)). A member an open conflict contests waits for Keep Mine or Keep Theirs, never in the review as well ([0082](docs/decisions/0082-a-team-conflict-decides-the-members-it-contests.md)), and a connection kept against a teammate's deletion keeps the team's envelopes of it in `kept_envelopes` for Keep Mine ([0085](docs/decisions/0085-the-device-s-own-value-outlives-a-review-a-deletion-it-keeps-and-a-group-a-pull-deletes.md)). Every Team Library call on a `SyncService` names the owner it was started for and is refused with `sync.team_library.other_owner` on another owner's engine. `Core::delete_other_team_library_data` deletes every owner's Team Library data on the device but the one it keeps.
- **The policy gate.** `PolicyGate` in `tablepro-account` orders managed policy changes against the commits that act on them. `Account::apply_policy` applies a change inside `PolicyGate::change`, which blocks the host's calling thread until the reads in flight end. A move commit, and Team Library's publish, import and Keep Mine, hold a read from their policy check until they land ([0073](docs/decisions/0073-moves-the-account-choice-and-the-policy-gate-are-settled.md)).
- **The service's lifecycle.** `tablepro-sync-host`'s `SyncHost::open` runs one app's sync over the host's state files and stores ([0103](docs/decisions/0103-the-sync-host-moves-out-of-ffi-into-its-own-crate.md)); `Core::open_sync` builds its `SyncService` on one. It runs an iCloud engine when the app picked iCloud, and a service engine for the account's sign-in: in `Personal` mode when TablePro Sync is the personal provider and the policies allow it, else `TeamsOnly`, which still syncs the team scopes and the key objects. The service engine stays bound to the sign-in it started with. Its start takes the file lock, opens the state file, counts the last sign-in's file for the account choice, attaches Team Library, starts the scheduler, listens to the stores and runs a first pass. Dropping the service stops it, and its file lock goes once the calls in flight end. A service opened while the one before still holds the file reports `Waiting` with `sync.state.busy` and starts once the file is free; a call made meanwhile waits for it under the same sign-in. A start that fails for a reason that passes, such as a locked device store, starts again on the next call.

## Driver layer

How an app reaches a database: the contract in `tablepro-core`, a transport that carries the bytes, TLS each driver builds from the connection's trust settings, and a session that watches the link.

### The contract

`DatabaseDriver` describes an engine before any connection exists, through `DriverCapabilities`, and opens a `Connection`. The `Connection` serves the workspace from a pool; every call takes `CallOptions` (a deadline and a cancel token) and runs on a task the connection owns (`OwnedCalls`), so a stop reaches the server instead of leaving the statement running. Saves report what they left in the database through a `WriteLedger`. Each editor tab gets an `EditorSession` of its own that streams results into a `ResultSink`, and the `Session` that opens it puts a `ByteLimitSink` in front of that sink, so a run stops keeping rows once the bytes the store keeps for them pass `RunOptions::byte_limit` across its results, the row that crosses it kept whole ([ADR 0020](docs/decisions/0020-a-run-keeps-a-byte-limit-of-rows.md), [ADR 0096](docs/decisions/0096-results-travel-and-are-kept-as-typed-columns-and-the-byte-limit-charges-what-the-store-keeps.md)). A file engine's catalog read holds at most `ByteLimit::CATALOG_DEFAULT` bytes of names and definitions through `CatalogBudget`, and fails `DriverError::CatalogTooLarge` past it ([ADR 0029](docs/decisions/0029-a-catalog-read-keeps-a-byte-budget.md)). [docs/adding-drivers.md](../linux/docs/adding-drivers.md) is the full contract, [ADR 0016](../linux/docs/decisions/0016-driver-contract-v2.md) the reasons for it, and the engine pages say how each driver meets it: [PostgreSQL](../linux/docs/drivers/postgresql.md), [MySQL and MariaDB](../linux/docs/drivers/mysql.md), [SQLite](../linux/docs/drivers/sqlite.md), [DuckDB](../linux/docs/drivers/duckdb.md), [SQL Server](../linux/docs/drivers/sql-server.md), [ClickHouse](../linux/docs/drivers/clickhouse.md), [Cassandra and ScyllaDB](../linux/docs/drivers/cassandra.md), [Redis](../linux/docs/drivers/redis.md), [MongoDB](../linux/docs/drivers/mongodb.md). An engine without SQL says so through `DriverCapabilities::data_model`: the workspace lists a key-value engine's keys and opens them in key tabs ([ADR 0021](../linux/docs/decisions/0021-engines-without-sql.md)), and opens a document engine's collections in table tabs whose statements are the engine's shell calls ([ADR 0026](../linux/docs/decisions/0026-documents-in-the-table-tab.md)).

### SQL scripts

`tablepro_core::sql_syntax::script` reads a script the way the engine's own client does. `ScriptPlan::build(text, grammar, settings)` lexes the text once and returns its tokens, its statements, its batches, and a `ScriptDiagnostic` for a string, quoted name, comment or dollar quote left open. Ranges are in bytes; `text_offsets` maps them to the characters GTK counts.

A driver names its grammar through `SqlDialect::grammar`. The rules for each `SqlGrammar` are one table in core (`crates/core/src/sql_syntax/script/script_rules.rs`), so the editor's runs, completion and formatting, the drivers' own splitting and read-only guards, and the history's credential check all read a script the same way. `LexicalSettings` holds what a session can change: whether a backslash escapes in a plain string.

| Grammar | Splits at | Kept whole across `;` | Beyond standard quotes and comments |
|---|---|---|---|
| PostgreSQL | `;` | dollar-quoted bodies, the `BEGIN ... END` body of a `CREATE FUNCTION` or `PROCEDURE`, parentheses | `E'...'` escapes, nested block comments, backslash escapes only with `standard_conforming_strings` off |
| MySQL, MariaDB | `;`, or the delimiter a `DELIMITER` line sets | nothing | backtick names, `"` strings, `#` comments, `--` only before whitespace, a control character or the end of the text, backslash escapes |
| SQLite | `;` | a `CREATE TRIGGER` body, as `sqlite3_complete` reads it | `[name]` and backtick names |
| DuckDB | `;` | `$tag$ ... $tag$` strings | `E'...'` escapes, nested block comments |
| SQL Server | a `GO` line, with an optional count | the whole batch, whatever `;` it holds | `[name]` with `]]` inside, nested block comments |
| ClickHouse | `;` | heredocs, `$tag$ ... $tag$` | backslash escapes in every quote, `//`, `# ` and `#!` comments, nested block comments |
| CQL | `;` | `BEGIN ... APPLY BATCH`, as cqlsh keeps it, and `$$ ... $$` function bodies | `''` inside a string and no backslash escapes, `//` comments, a line comment that also ends at a carriage return |

A failed statement stops the rest of a script, except on SQL Server, where each `GO` batch runs on its own as in sqlcmd (`BatchErrorPolicy::ContinueNextBatch`). The editor sends one statement, or one `GO` batch, per run; [docs/state-management.md](../linux/docs/state-management.md#the-sql-editor) has the run.

**MySQL stored programs need `DELIMITER`.** The mysql client splits at every `;` outside a quote or a comment, `BEGIN ... END` included, and the plan does the same: `CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END` is three statements, and the server refuses the first. A trigger, procedure, function or event whose body holds a `;` goes between `DELIMITER` lines, as in the mysql client:

```sql
DELIMITER //
CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END//
DELIMITER ;
```

A `DELIMITER` or `\d` line that starts a line outside a statement is a directive and is never sent. The MySQL driver honours the same lines when a whole script reaches it, and sends text without them as one multi-statement batch, which the server parses itself.

### Connecting

`DriverConnector` in `tablepro-session` turns a saved connection into a connected one:

1. It checks the request against the driver's capabilities: the auth mode, the TLS settings for the route, a required database name.
2. It builds the transport: the app's `SshTunnels` opens a session and forwards through it for an SSH connection, or a `DirectTcpTransport`.
3. It calls `DatabaseDriver::connect` with `ConnectOptions`: the `NetworkTarget` (transport, credentials, database, TLS settings) or the `FileEndpoint`, the `WorkspaceSettings`, the `LivenessPolicy` and the app's version.
4. It reads the first catalogue, the schemas and the default schema's objects, under the metadata deadline.

The cancel token is checked between stages, and a stage that finishes after a cancel closes what it built, because a driver blocked in a login cannot always be interrupted.

### Transports

`Transport` (`crates/core/src/transport.rs`) is how a driver reaches a server without knowing whether the route is direct or through SSH:

- `service_endpoint()`: the host and port the user typed, which TLS verifies and Kerberos names.
- `kind()` and `route()`: `DirectTcp` with a TCP endpoint, or `SshForward` with the Unix socket an OpenSSH forward listens on, or `InProcess` for an in-process channel, which has no address.
- `open()`: a new byte stream to the server.
- `reroute(endpoint)`: the same kind of route to another endpoint, for SQL Server's login routing.
- `explain_closed_stream()`: why a stream closed, when the transport knows better than "connection lost", as when the SSH master exited.

| | `DirectTcpTransport` (`tablepro-net`) | `SshForwardTransport` (`tablepro-ssh`) | `InProcessForward` (`tablepro-ssh`, `in-process`) |
|---|---|---|---|
| `open` | Resolves the name and races its addresses as Happy Eyeballs does (RFC 8305): families alternate, each attempt starts 250 ms after the last or as soon as one fails, and the lookup and every attempt share one connect timeout | Connects to the forward's Unix socket under the connect timeout | Opens a `direct-tcpip` channel under the channel open timeout |
| Socket options | `TCP_NODELAY`; keepalive after 30 s idle, every 10 s, 3 probes; `TCP_USER_TIMEOUT` 45 s | OpenSSH's own: `ServerAliveInterval=15`, `ServerAliveCountMax=3` | The first hop's dial is a `DirectTcpTransport`'s; SSH keepalives every 15 s, 3 unanswered end the session |
| `reroute` | A new direct transport | A new forward on the same master | A forward on the same session |
| `explain_closed_stream` | Nothing to add | The master's exit, or the "open failed" line ssh printed | Why the session ended |

PostgreSQL, SQL Server and ClickHouse open every stream through `open()`. sqlx dials its own sockets, so the MySQL driver passes it the route instead: host and port, or the forward's socket path; an in-process route has neither, so the driver relays it through a `tablepro_net::PrivateListener` of its own. scylla dials only a TCP address, so each Cassandra session dials a relay on `127.0.0.1` that serves only this user, or on Windows this process, and carries every connection it accepts over `open()` ([ADR 0023](../linux/docs/decisions/0023-loopback-relay-for-cql.md)). The mongodb crate dials its own sockets as well, and gets the host and port on a direct route; it does no TLS over a Unix socket, so through SSH the MongoDB driver listens on a `PrivateListener` of its own and relays each connection the crate opens there to a stream from `open()`, with its own TLS around it. The socket options above apply only to streams `open()` makes, so a direct MySQL or MongoDB connection has no keepalive and finds a dead peer through the probe and its deadlines.

The Windows app runs SSH in process on russh ([ADR 0009](docs/decisions/0009-in-process-ssh-on-windows.md)): one session per connection, its jump hosts each carried over the one before, with known_hosts, the agent and every prompt handled in the core. The Linux app runs the system OpenSSH client ([ADR 0013](../linux/docs/decisions/0013-openssh-client-transport.md)): one ControlMaster (`ssh -M -N -T`) per connection, with the user's `~/.ssh/config` applied, and one `ssh -O forward` Unix socket per server it reaches. The sockets live under `$XDG_RUNTIME_DIR/app/<app id>/ssh/` in directories only the user can open, with mode 0600. Only Flatpak creates `app/<app id>`, so a host install makes the missing levels with mode 0700, each opened without following a symlink and checked to be the user's; with `XDG_RUNTIME_DIR` unset, GLib puts the same layout under the cache directory. Every prompt (host key, password, passphrase, keyboard-interactive) reaches the app through the `tablepro-askpass` helper, and the 20 s handshake timeout pauses while a prompt is open. Under Flatpak, `ssh` comes from the GNOME runtime, and a `ProxyCommand` or `Match exec` that runs a host program, the host's `/etc/ssh` and FIDO keys kept in files do not work.

### Trust

A connection's `TlsConfig` holds the `TlsMode`, an optional CA file, an optional client certificate and key, and an optional server name:

- `Disable`: no TLS.
- `Prefer`: TLS when the server offers it, otherwise plain, and the certificate is not checked, as libpq's `prefer` and the mysql client's `PREFERRED` do. Only PostgreSQL and MySQL offer it, since only their protocols ask for TLS before going on without it.
- `Require`: encrypted, and the certificate is not checked.
- `VerifyFull`: the certificate must chain to a trusted root and carry the server name.
- `Strict`: TLS before the first protocol byte, checked as `VerifyFull`. Only SQL Server offers it (TDS 8.0); Microsoft's drivers refuse to combine strict encryption with an unchecked certificate, so there is no unchecked variant.

A new connection starts on the mode the engine's own client starts on, which `DriverCapabilities::new_connection_tls` gives from the driver's `TlsCapabilities::default_mode` and `tls_ports`, the port and the network options ([ADR 0014](docs/decisions/0014-tls-mode-of-a-new-connection.md) has the table). An app keeps a new connection's mode on that default until the user picks one; a saved connection keeps its own.

A CA file goes only with the modes that check the certificate, `VerifyFull` and `Strict`. libpq and the mysql client verify against a CA file given with their require mode, so taking one with `Require` and ignoring it would leave a user who expects a check with none. `validate` refuses the pair, so a saved or imported connection that holds it fails to connect instead of connecting unchecked, and the connect dialog shows the CA row only for the modes that check.

The name checked is `NetworkTarget::tls_server_name()`: the override when one is set, otherwise the host the user typed, never the address of a local SSH forward. `TlsConfig::validate` refuses a mode, file or override the driver cannot use on that route, and the connect dialog reads the chosen files up front, so a file with no certificate is named before anything connects. A CA, certificate or key file is read only when it is a regular file of at most 1 MiB, and drivers read it on the blocking pool, so a device or a pipe named in an imported connection can neither fill memory nor hold a connect.

Each engine's TLS stack takes trust in its own form, so the driver builds it:

| Engine | `VerifyFull` trusts | Client certificate | A failure is classified from |
|---|---|---|---|
| PostgreSQL | The system store (rustls-platform-verifier), plus the CA file | Yes | The rustls error |
| ClickHouse | The system store (rustls-platform-verifier), plus the CA file | Yes, as the login, with no password sent | The rustls error |
| MySQL, MariaDB | The system store and the CA file as one PEM bundle (`tablepro_net::tls::ca_bundle_pem`), plus the Mozilla roots compiled into sqlx | Yes | The rustls error |
| Redis | The system store (rustls-platform-verifier), plus the CA file | Yes | The rustls error |
| MongoDB, direct | The system store and the CA file as one PEM bundle (`ca_bundle_pem`), written to a private file the mongodb crate reads once as its only roots | Yes | The rustls error |
| MongoDB, through SSH | The system store (rustls-platform-verifier), plus the CA file | Yes | The rustls error |
| SQL Server | The system store (loaded by tiberius), plus the CA file | No | rustls's message text, because tiberius keeps nothing else |
| Cassandra, ScyllaDB | The system store (rustls-platform-verifier), plus the CA file, checked against the server name and not the relay's address (`FixedNameVerifier`) | Yes, with the password login | The rustls error |
| SQLite | No TLS | | |
| DuckDB | No TLS | | |

PostgreSQL, ClickHouse, Redis and MongoDB through SSH get their rustls `ClientConfig` from `tablepro_net::tls::build_client_config`, and Cassandra from `build_client_config_checking`, which checks a name it is given in place of the one the client dials. Every engine uses the aws-lc-rs provider ([ADR 0009](../linux/docs/decisions/0009-crypto-provider-and-sources.md)). A CA file is added to the engine's roots, never in place of them. `docs/error-handling.md` lists [what each TLS failure means and what the app offers](../linux/docs/error-handling.md#tlsfailure-and-its-remedies).

Where each platform's system store comes from: `linux/ARCHITECTURE.md`, Trust.

### Liveness and deadlines

`LivenessPolicy::DESKTOP` bounds every phase of a connection:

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

`DefaultDeadlines` in `tablepro-session` sets each operation's deadline: metadata 15 s, a page or a count 60 s, row changes 120 s, schema changes none. A call returns within its deadline plus the cancel grace.

### Sessions and health

A window holds one `Session`. Every use of its connection goes through the `OperationRunner`, which adds no timer of its own: the deadline travels in `CallOptions` so the driver stops the statement on the server. The session's monitor probes every 30 s, retries an unanswered probe after 10 s, and calls the connection lost after three unanswered probes in a row, when a probe finds the link gone, or as soon as `Connection::lost()` fires, which a driver resolves only when the link is gone, never for one dead backend in its pool. It then reconnects on a backoff from 5 s to 60 s. A failure that a retry cannot fix (authentication, TLS, configuration, a host key to review) parks the session until the user acts. A read that failed because its connection was lost runs once more on the replacement link, as does one stopped when the reconnect closed the connection it ran on; a save never does.

The app tells each session what its connection cannot see. When the network changes, and when a window adopts a session, it asks whether that session's server, or its first SSH hop, is reachable; a file, a socket and a loopback server are never asked about. A session that loses a server the network cannot reach waits offline, checking every 60 s, and reconnects as soon as the server is reachable again. After a suspend each server is checked again, and a session that slept more than 30 s probes its connection. A session parked on an SSH host key keeps the error that parked it, with the fingerprint for the app to show. Trusting it retries with ssh's question about that one key answered yes, so ssh still checks the key and writes known_hosts; a changed key is first removed with `ssh-keygen -R`, since ssh never accepts one.

The session's `SchemaCatalog` holds what the window knows about the database: the schemas, each scope's objects and each table's columns. Callers that ask for the same thing at once share one fetch, a fetch runs as its own task so a view that closes does not stop it, and a failed refresh keeps the list it had. A reconnect commits the catalog the new connection read and marks the rest stale; `invalidate_table` does the same for one table after a schema change.
