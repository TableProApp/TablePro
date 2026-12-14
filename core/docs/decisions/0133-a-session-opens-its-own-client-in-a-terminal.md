# 0133: A session opens its own client in a terminal

- **Status**: Accepted; amends 0131 and 0132
- **Date**: 2026-12-14

## Context

In [0132](0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md), `open_terminal` takes a client's target, route and secret from the app. The Windows app's sessions live in the core, which reads their secrets from Credential Manager, so the app has no secret to pass. The macOS app's sessions are Swift's, and it holds its own.

The macOS, Linux and Windows terminal views each asked the core for the same calls: clear the terminal, the link under the pointer, the screen's text for a screen reader with offsets in the toolkit's unit, and a client planned from an open session.

## Decision

- **A session plans its own client.**
  - `tablepro_session::Session::client_request` returns the request of the session's latest connection, which a reconnect replaces, with the stored secret read unattended, as `open_in_database` reads it: never a prompt. With no secret stored it returns the request as it is, with the secret in use. A file's request is returned without a read.
  - With nothing stored and nothing in use, the session logged in without a password. Its client gets none: no credential file, and no flag that would make it ask. psql still asks if the server wants one; the MySQL-family clients and `redis-cli` do not.
  - A Redis login that names a user and has no password gets an empty `REDISCLI_AUTH`, so `redis-cli` sends `AUTH <user> ""`, as the driver logs in a `nopass` user. With no user it sends no AUTH. The Redis planner trims the user, as the driver does, for a target from a request and one the app built alike, so a name of blanks is no user.
  - `cli::target_from_request(driver_id, CliSource)` maps the request's endpoint, login, database, TLS and channel binding to a `CliTarget`, with the route Direct, or SshTunnel when SSH is in front. SQLite takes the file's path. A Redis database number the driver refuses maps to no target, not to database 0. A MySQL-family client on a socket takes `localhost` as its TLS name, since the driver checks a socket's server as `localhost` when none is given; `check_cli` holds that, so a target from the request and one the app builds are taken alike, and any other name stays refused. `CliSource` holds `tablepro-core` types, so `tablepro-terminal` does not depend on `tablepro-session`.
  - `cli::prepare` is the client half of the FFI's `config`: the route check, the checked program, the MySQL-family flavour from `--version`, a credential folder and `plan_cli`. `open_terminal` goes through it too, and keeps its secret field for the macOS app. Its target carries no channel binding.
- **What the client inherits.** An inherited variable never fills in what the plan leaves unset.
  - When the connection requires channel binding, as its driver does, psql gets `channel_binding=require` in the connection string its `--dbname` holds: `dbname='<name>' channel_binding=require`, or the option alone with no database. An inherited `PGCHANNELBINDING` is always removed.
  - psql loses `PGUSER` when the login has no user and `PGDATABASE` when the connection names no database. libpq then opens the database named after the user, as the driver does.
  - psql refuses a host with a comma, such as the socket folder `/tmp/databases,local`, with `cli.host_list_unsupported`: libpq reads it as a list of hosts and tries each, where the driver dials the one host or folder.
  - A MySQL-family client on a socket gets no `--host`, so it loses `MYSQL_HOST` and `MARIADB_HOST`. MariaDB's client would dial that host over TCP with the password.
  - The app's own removals apply last, so `SessionConfig::apply_cli` drops those that name a variable the plan sets, for `open_terminal` and `open_cli_terminal` alike.
- **Through the FFI.**
  - `DatabaseSession.terminal_client()` gives the engine, the names to pass `locate_tool` with their family, the route, and `terminal_cli_gate` at the session's Safe Mode level now. It is None for a closed session or an engine with no client, and reads no secret. MySQL's driver serves both servers, so a server that names itself MariaDB lists `mariadb` before `mysql`. It lists only the clients whose plan takes the session's target, since `locate_tool` searches every name on PATH before an installer's folder. `cli::check_cli` holds every refusal `plan_cli` can make from the target alone, with no secret, tool or file system, and `plan_cli` runs it first, so the offer and the plan differ only on a SQLite file that is missing, which the plan alone looks for since the offer runs on the app's UI thread: Prefer, which MariaDB's client refuses, lists `mysql` alone, and a target no client takes gives no offer, such as Strict for psql, Verify Full for `redis-cli`, a server name psql cannot send beside a DNS host, or a name other than `localhost` on a MySQL socket.
  - `DatabaseSession.open_cli_terminal(open, listener, cancel)` refuses a closed session with `ffi.session_closed`, Read-Only with `terminal.read_only_connection`, an unanswered Confirm with `terminal.not_confirmed` and an SSH route with `cli.route_unsupported`, all before the keyring is read. A call cancelled before it begins returns `Cancelled` at once and reads no secret. While the keyring is read, a cancel returns `Cancelled` and a close `ffi.session_closed`, in that order of precedence and ahead of a read that is done. It then runs `client_request`, `target_from_request` and `prepare`. The secret never crosses the FFI.
  - A cancel before or during the roots read or the `--version` probe wins over what either leads to, such as a store that could not be read or MariaDB's client on Prefer, and one during the read starts no probe. The last check runs at the spawn itself: `SessionConfig::guard_launch` gives the session a guard it asks right before the PTY spawn, with the terminal built and the environment ready, and a refusal starts nothing and comes back as `SessionError::LaunchRefused` (`terminal.launch_refused`), which the FFI replaces with the guard's own error. There a call the app dropped starts nothing, nor does one it cancelled, which returns `Cancelled`. A drop goes through a token the exported call's own future cancels as it drops; the Windows app cannot drop the Rust future, so `open_cli_terminal` takes the `cancel` token the other async exports take, and the drop token is its child; a closed session refuses with `ffi.session_closed`, and the gate at the session's level then refuses with the same codes as before, as an import checks before it writes. A close after that does not stop the client: it runs on its own connection, as a client the user opened by hand would. A client that started is never reported as a failure, and one that started as its call dropped goes with its `Live`, the only handle on its session.
  - A verifying TLS mode gets one PEM bundle: the platform's store and the connection's CA file as `ca_bundle_pem` exports them, for every engine. It is written into a private folder of its own under the credential root, and the client reads it in place of the CA file alone. The session removes that folder with the client's credentials when the client exits, through `SessionConfig::hold_until_exit`. An empty bundle leaves `plan_cli` to refuse with `cli.trust_roots_missing`. Next to each driver (`ARCHITECTURE.md`, TLS), the client trusts:
    - The MySQL-family clients: the export the driver reads, without the Mozilla roots sqlx adds. Those ship in `webpki-roots` as trust anchors with no certificate to write, so the client refuses a server only they vouch for.
    - psql and `redis-cli` on Linux: the same roots as the driver. Its platform verifier reads the store through `rustls-native-certs`, as the export does, `SSL_CERT_FILE` and `SSL_CERT_DIR` included.
    - psql and `redis-cli` on macOS and Windows: the export, where the driver's verifier asks the system. The system never reads `SSL_CERT_FILE` or `SSL_CERT_DIR`, and the export loads them in place of the store, so with either set a verifying client is refused with `terminal.trust_store_overridden`. Without them the export holds the store's roots, with macOS's trust settings per certificate and Windows' ROOT store. The system also checks revocation, Apple's constraints on some CAs and Windows' Disallowed store, which a roots file cannot carry, so there the client can accept a certificate the connection refuses. Windows fetches a root it lacks on demand, which the export misses, and there the client trusts less.
- **Clear.** `Session::clear` erases the scrollback and every row but the cursor's, which moves to the top. The program is sent nothing, and a Redraw follows. Once `Exited` is queued it does nothing, since no Redraw may follow `Exited`. The clear queues its Redraw under the terminal lock, and `Exited` is queued under it too, so the clear and its Redraw come before `Exited` or not at all.
  - The alternate screen belongs to its program, so a clear there does nothing. This is checked first, even inside an escape sequence: that sequence could be the program leaving the alternate screen.
  - A clear asked while the output stopped inside an escape sequence waits for the sequence to end, or for the output to end, and is then decided again.
  - The rows move as written only with no origin mode, no left and right margins, no pending wrap, and a scrolling region over the whole screen. Otherwise only the scrollback goes, and the screen and the cursor stay (`Clear::ScrollbackOnly`).
  - The rows above and below the cursor's go through DL. libghostty-vt 1.1.0's ED keeps text the program protected with SPA and EPA, and DL does not, so a region that stops above the bottom row keeps the screen too.
  - libghostty-vt 1.1.0 has no getter for the scrolling region, so the clear reads the DECSTBM its formatter writes for one cell.
  - The bundled ConPTY host keeps its own copy of the screen, so the Windows view PR decides how a clear reaches it, and tests that on a real host.
- **Text for screen readers.** `a11y::TextModel` holds a frame's text as lines, and each view builds it from the frame it shows:
  - Each line's start in Unicode scalars and in UTF-16 units. A wide character is one character over two cells, and a combining mark joins its base.
  - Cell to offset and offset to cell, the caret, the selection, and cell rects in cells. With a wrap pending, which the frame's cursor carries and the C ABI passes as `TP_TERM_CURSOR_PENDING_WRAP`, the caret is past the last cell the program filled, and a blank typed there stays in the text. A selection ends past its last character, so one that ends on a wide character's first cell holds it, as the terminal's does. An offset inside a character, such as between a surrogate pair's halves, counts as the character's start, in slices and rects alike.
  - Concealed text (SGR 8) reads as blanks, since the screen hides it. A row that soft-wraps into the next keeps its trailing blanks, which the program wrote; the frame marks it `FrameRow::WRAPPED`, and the C ABI `TP_TERM_ROW_WRAPPED`.
  - `diff(old, new)` as one edit in both units. A row's trailing blanks are left out, except those before the caret, so a typed key is one insert.
  - Linux reads scalars for AT-SPI. macOS and Windows read UTF-16 for AppKit and UI Automation. `TextModel::from_text` gives the scrollback and screen as lines, with no cells.
- **Finding a client on Windows.** `locate` searches the installers' folders after PATH, each only for its own family and newest version first: `PostgreSQL\<n>\bin`, then `MySQL\MySQL Server <n>\bin` before `MariaDB <n>\bin`, under `ProgramFiles` and `ProgramW6432`. This adds a tier to 0131's.

## Rationale

- The core holds the Windows app's sessions and their secrets, so it is the one place that can plan their clients without handing a secret to C#.
- Unattended, as a sibling session opens: opening a terminal must not raise a prompt the user did not ask for. A session with no secret logged in without one, so its client needs none.
- A variable the user exported for another server must not fill in a login, a database or a host this connection does not have.
- In any other screen state the clear's sequence would erase or move rows the program still shows, or drop a pending wrap, so there it keeps the screen.
- The gate and the route come before the keyring, so a refusal reads nothing.
- Offsets in each toolkit's unit spare each app its own conversion.
- The roots and the credentials serve the same client, so they go when it exits, not when the app closes its terminal.
- Where the client cannot check a server as the core does, it should trust less and never more. The one place it can trust more is named under Consequences.
- A client holds its own connection, so a close that comes once it started leaves it running, as closing the app's session would leave a client opened by hand.
- A roots file another account could replace would vouch for any server.
- The EDB installer leaves `psql` off PATH.

## Consequences

- The Windows bindings gain `DatabaseSession.terminal_client`, `open_cli_terminal` and `TerminalSession.clear`.
- A request carries no SOCKS, Cloud SQL or Cloudflare relay, so such a connection reads as Direct to `terminal_client`. The app that holds the saved connection refuses it through `terminal_cli_route`. A tunnel command never opens a session ([0126](0126-a-team-connection-carries-its-kubectl-or-aws-ssm-tunnel-preset-each-member-approved.md)), and nor does a file on an SSH host.
- A secret typed at connect and kept by the session counts as the one in use, so its client gets it.
- A clear under a scrolling region, origin mode, left and right margins or a pending wrap leaves the screen as it was.
- psql from PostgreSQL 12 or before refuses a connection that requires channel binding with `invalid connection option`, where it would ignore `PGCHANNELBINDING` and log in without it.
- On macOS and Windows, psql and `redis-cli` in a verifying mode check against the store's roots without the system's revocation checks, CA constraints and Disallowed store, so they can accept a server the connection refuses. The same client run by hand checks the same way, so the gap is kept.

## Alternatives considered

- **The app passes the secret through `open_terminal`.** The Windows app holds none, and reading Credential Manager in C# would repeat the core's lookup and put the secret on the managed heap.
- **An attended refresh.** The core would prompt when the user only opened a terminal.
- **`target_from_request(&ConnectRequest)`.** `tablepro-terminal` would depend on `tablepro-session`, pulling sqlx, rustls and the SSH crates into the terminal and changing the crate graph.
- **Links and the text model read from the session.** A lookup on the live terminal can read content the view does not show yet, so both are read from the frame the view shows, and the view PRs wire them.
- **Refusing a verifying mode for psql and `redis-cli` on macOS and Windows.** It would close the gap above, but most hosted PostgreSQL servers ask for Verify Full, so the terminal would open for few of them.
- **The Mozilla roots for the MySQL family from `webpki-root-certs`.** It is in `Cargo.lock` only as the platform verifier's wasm32 dependency, at 1.0.9 where sqlx's `webpki-roots` is 1.0.10. No app links it, so each would ship a new crate.
- **The store exported without `SSL_CERT_FILE` and `SSL_CERT_DIR`.** `rustls-native-certs` keeps its platform loader private. Reading the keychain and the Windows store through security-framework and schannel would repeat its trust-settings logic in the core, and would still leave the system's own checks out.
- **The roots in the client's own credential folder.** `prepare` makes that folder and plans in one step, so its path is not known before the plan names the file.
