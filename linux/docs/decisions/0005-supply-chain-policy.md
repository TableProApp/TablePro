# 0005: Supply-chain policy

- **Status**: Accepted; the MySQL CA bundle's watch list amended by [0037](0037-mysql-ca-bundle-removal-condition.md)
- **Date**: 2026-09-15

## Context

TablePro Linux should depend on well-known, maintained crates so that upgrades stay routine and nobody inherits private forks. Some jobs still have no crate that does them correctly. Those cases need a written reason, the evidence behind it, and a condition for removing the custom code.

## Decision

Use a maintained crates.io crate whenever one does the job. Every piece of hand-written code that replaces a crate gets an entry under "Justified custom code" below, with the gap, the evidence and a watch-list trigger.

## Rationale

A crate shared with other projects gets bug reports and security fixes we would otherwise have to find ourselves. Custom code is accepted only when the crate gives wrong results for our inputs, and the entry keeps that decision reviewable.

## Consequences

Each new custom module needs an entry in this file in the same commit. Each entry is revisited when its watch-list trigger ships.

## Justified custom code

### SQL script lexer (`tablepro_core::sql_syntax::script`)

The script planner splits editor text into statements and batches per engine. It landed as a custom lexer in `script/lexer.rs`, driven by per-grammar data in `script_rules.rs`.

A time-boxed spike ran the sqlparser 0.63.0 tokenizer through a `Dialect` wrapper that forwarded every hook the tokenizer calls. These cases failed:

1. SQLite `SELECT [a]]; SELECT 2;`: `parse_quoted_ident` treats `]]` as an escaped bracket for every dialect. The tokenizer reports "Expected close delimiter ']' before EOF." and loses the rest of the script. SQLite ends a bracket identifier at the first `]`.
2. ClickHouse `// it's` and `# it's`: the tokenizer recognises `//` only for Snowflake and `#` only for Snowflake, BigQuery, MySQL and Hive, so the apostrophe opens an unterminated string.
3. MySQL `END$$` after `DELIMITER $$`: `$` is an identifier character, so the delimiter sits inside one word token. The mysql client matches delimiters in raw text.
4. A wrapper has to forward each tokenizer hook by hand. A hook added in a later sqlparser release would silently use its default instead of the wrapped dialect.

sqlparser is a normal dependency of tablepro-core for type and expression parsing ([ADR 0014](0014-lossless-values-and-dialects.md)); the script planner still does not use its tokenizer. `lexer_matches_sqlparser_where_engines_agree` compares semicolon positions on the corpus cases where both lexers agree. `script_plan_matches_sqlite3_complete` checks the SQLite rules against `sqlite3_complete` for every prefix of its corpus.

**Watch list**: sqlparser gaining per-dialect bracket escaping and ClickHouse line comments. Re-run the spike when both ship.

**Rejected**: pg_query, which needs a C build and covers PostgreSQL only.

### OpenSSH glue (`tablepro-ssh`)

ADR 0013 moves SSH to the system `ssh` binary. Four pieces around it are written here because no crate provides them:

1. **Askpass bridge**: `tablepro-askpass` and `askpass_bridge.rs` carry OpenSSH prompts to the app's `CredentialPrompter` over a length-delimited Unix socket that checks the peer uid. The openssh crate runs the client in batch mode and cannot answer prompts.
2. **Instance lock**: each process holds `std::fs::File::try_lock` on `<runtime>/ssh/<instance>/lock`, so a sweep never touches a live process's masters.
3. **Stale sweep**: `sweep_stale_masters` sends `-O exit` to masters left by a crashed process and removes their directories.
4. **stderr classification**: `stderr_classify.rs` maps OpenSSH messages to typed failures. The strings come from the OpenSSH 10.2 sources and captured fixtures in `crates/ssh/tests/fixtures/stderr`.

**Watch list**: a crate that drives OpenSSH with prompt callbacks and typed errors. OpenSSH changing a classified message fails the fixture tests.

### MySQL CA bundle (`tablepro_net::tls::mysql_ca_bundle_pem`)

sqlx takes MySQL CA certificates only as PEM bytes and has no hook for a rustls verifier. `mysql_ca_bundle_pem` rebuilds the system trust store as PEM through rustls-native-certs and pem-rfc7468, keeps only certificates rustls accepts, and appends the connection's CA file.

**Watch list**: sqlx #4044 and #4045, which let a caller pass a rustls `ClientConfig`. The bundle is deleted in the commit that adopts them.

**Per-engine trust**: PostgreSQL and ClickHouse verify through rustls-platform-verifier with the CA file as an extra root; MySQL uses the PEM bundle; SQL Server uses tiberius' native roots plus one CA certificate. Inside Flatpak only the runtime CA bundle is visible (freedesktop-sdk #1905), so a host-only CA needs the CA file row.

### AI provider protocols (`tablepro-ai`)

`tablepro-ai` writes the request bodies and reads the streamed events of two protocols by hand, over hyper: Anthropic's Messages API (`anthropic.rs`) and OpenAI's Chat Completions (`openai.rs`), which Ollama and other self-hosted servers also speak. Anthropic publishes no Rust SDK. The community crates for OpenAI's protocol go through reqwest, a second HTTP client beside the hyper one the ClickHouse driver uses, with a TLS setup of its own, where every connection the app makes takes its rustls configuration from `tablepro-net` ([ADR 0009](0009-crypto-provider-and-sources.md)). The server-sent events are parsed by `sse-stream`, which rmcp already brings; `tests/providers.rs` runs both protocols against a local server that answers the way each provider does.

**Watch list**: an official Anthropic Rust SDK, or an OpenAI-protocol crate, that takes the caller's hyper client or rustls `ClientConfig`.

### TablePro account glue (`tablepro-account`)

`oauth2`, progenitor's generated client and `jsonwebtoken` do the protocol work ([core ADR 0016](../../../core/docs/decisions/0016-tablepro-accounts.md)). Three pieces around them are written here:

1. **Loopback redirect listener** (`loopback.rs`): oauth2 5.0.0 builds the authorization URL and exchanges the code, and leaves receiving the redirect to the app. The listener is hyper, which the MCP server already brings, and answers every request until one carries the sign-in's `state` (RFC 8252 section 7.3). `the_listener_keeps_waiting_past_other_requests_for_its_state` runs it over real sockets.
2. **Token revocation** (`oauth.rs`): oauth2 5.0.0's `revoke_token` refuses a revocation URL that is not https (`ConfigurationError::InsecureUrl`), and the local tablepro-cloud the stack tests run against serves http. It is one RFC 7009 form POST.
3. **Entitlement checks around jsonwebtoken** (`entitlement.rs`): jsonwebtoken cannot parse a header whose `alg` it does not know, such as `none`, so `alg`, `typ` and `kid` are read from the header first; and it reads `exp` and `nbf` against the system clock, so `mid`, `nbf` and `exp` are checked against the caller's time after it verified the signature and `aud`. tablepro-cloud's shared vectors cover every check.

**Watch list**: oauth2 accepting an http revocation URL on a loopback or test host; jsonwebtoken validating against a caller's time. Each one deletes its piece.

### Command-line output formats (`tablepro-cli`)

The `tablepro` command prints rows as csv, tsv, json, jsonl and a padded table, from the JSON values the MCP server sends ([core ADR 0018](../../../core/docs/decisions/0018-command-line.md)). The `csv` crate quotes per writer, not per field, so it cannot write NULL as an empty field and an empty string as `""` in one record, which the format promises on every platform. `tablepro_core::export` renders typed driver values, which the command never holds. `unicode-width` measures the table's columns.

**Watch list**: a `csv` writer option that quotes an empty field.

### libghostty-vt bindings (`ghostty-vt-sys`)

`ghostty-vt-sys` builds libghostty-vt 1.1.0 and links it statically for `tablepro-terminal` ([core ADR 0132](../../../core/docs/decisions/0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md)). The crates.io `libghostty-vt-sys` clones a pre-1.0 commit of the library's git tree in its build script, so its build needs network, which Launchpad and COPR builds do not have, and builds neither the release nor its signed tarballs. Ours checks the release's source and deps tarballs against the sha256 in `ghostty-vt.lock` and runs Zig 0.17.x offline. `bindings.rs` comes from `scripts/ghostty-vt/bindgen.sh` and is committed. `tests/layout` compares each struct with the library's own `ghostty_type_json()`, and `tests/smoke.rs` writes to a terminal and reads it back.

**Watch list**: a crates.io sys crate that builds a tagged libghostty-vt release from local, checksummed sources without network. The crate is deleted in the commit that adopts it.

### SQLCipher build and provider (`sqlcipher-sys`)

`sqlcipher-sys` compiles SQLCipher from the `sqlcipher-src` crate and gives it a cryptography provider over `aws-lc-rs` ([core ADR 0150](../../../core/docs/decisions/0150-linux-and-windows-link-sqlcipher.md)). `libsqlite3-sys` builds SQLCipher on OpenSSL alone, which `deny.toml` bans, and `sqlcipher-src` offers LibTomCrypt, which would be a second cryptography library. The provider calls aws-lc for every operation, and the tests check it with published vectors and against SQLCipher's CommonCrypto provider.

**Watch list**: a `libsqlite3-sys` feature that builds SQLCipher on aws-lc, or a provider for aws-lc in SQLCipher itself.

### ConPTY spawn (`tablepro_process::pty`, Windows)

std cannot start a child on a pseudo console: `spawn_with_attributes` is nightly-only (rust-lang/rust #114854). portable-pty 0.9.0, the crate that wraps ConPTY, was read on 2026-12-13:

1. It hardcodes the flags `INHERIT_CURSOR`, `RESIZE_QUIRK` and `WIN32_INPUT_MODE`. With `INHERIT_CURSOR` the inbox console host waits for a cursor report that may never come, and a test shell hung on it.
2. It loads `conpty.dll` by bare name through the DLL search order and looks up `CreatePseudoConsole`, a name the ConPTY package's DLL does not export: its functions are `ConptyCreatePseudoConsole` and the rest.
3. Its last release was 2025-02-11, and it brings a third `nix`, `winapi` 0.3, `winreg` 0.10 and `serial2`.

`pty/windows.rs` calls windows-sys directly: two pipes, a pseudo console with flags 0, `CreateProcessW` with the attribute list and no inherited handles, and a kill-on-close job. `conpty.dll` loads by absolute path, and only when `OpenConsole.exe` sits beside it, since the DLL quietly uses the inbox host without it. `ReleasePseudoConsole`, which windows-sys lacks, is looked up by name. core.yml runs the tests on Windows x64 and Arm64.

**Watch list**: std's `spawn_with_attributes` reaching stable, which moves the spawn into `command`; or a ConPTY crate that takes the flags and the DLL's path from its caller.

### pty-process glue (`tablepro_process::pty`, Unix)

pty-process 0.5.4 opens the pseudo-terminal and makes the child a session leader with it as the controlling terminal. Three pieces around it are written here:

1. **Signal reset**: a `pre_exec` hook gives the child an empty signal mask and the job signals at their defaults. std keeps the parent's mask and resets only SIGPIPE.
2. **Descriptors**: pty-process opens the master without `O_CLOEXEC` and sets the flag with `fcntl` after, so a child another thread starts between the two inherits the master. On Linux the hook marks every descriptor from 3 up close-on-exec with `close_range` (kernel 5.11 and later), which covers the children started here and not the ones `command` starts. macOS's `posix_openpt` has no close-on-exec flag.
3. **Reader and close**: the crate has no kill or wait. The reader polls the master and a wake pipe, so a process outside the group that holds the terminal open cannot keep it blocked. Close signals the group through rustix and reaps the leader under a lock, so a reused pid never gets a signal.

**Watch list**: pty-process opening the master with `O_CLOEXEC` where the platform takes it, as rustix's `OpenptFlags::CLOEXEC` does on Linux. The fix goes upstream, and the `close_range` hook stays for descriptors other libraries open.
