# Dameng bridge

TablePro's C ABI over the DM8 wire protocol. `src/` is the only first-party code here; the
protocol itself comes from a pinned dependency.

## Layout

| Path | What it is |
|------|------------|
| `src/lib.rs` | The `tp_dm_*` C ABI Swift links against. Contracts live in `Plugins/DamengDriverPlugin/CDameng/CDameng.h`. |
| `src/tls.rs` | TLS for the fork's `TlsConnector` hook, on Secure Transport: anchors, client identity, and the certificate check each `TP_DM_TLS_*` mode asks for. |
| `lib/` | Build output. Gitignored, and deliberately not `Libs/`, which `download-libs.sh` checksum-verifies and `publish-libs.sh` guards. |
| `LICENSES/rust-dameng.txt` | MIT licence for the protocol crates, which ship inside the compiled plugin. |

## Protocol dependency

`dameng`, `dameng-protocol` and `dameng-types` come from
[`TableProApp/rust-dameng`](https://github.com/TableProApp/rust-dameng), TablePro's fork of
[`rarnu/rust-dameng`](https://github.com/rarnu/rust-dameng), pinned by revision in `Cargo.toml`.

The fork's `main` tracks upstream. TablePro's client lives on the `tablepro` branch, where the
crates were rewritten on the wire layouts of DM's JDBC driver and run their tests in the fork's CI.
The fork carries no TLS library: the bridge supplies TLS through the fork's `TlsConnector` trait.

To change protocol behaviour, commit to the fork's `tablepro` branch, then bump `rev` in
`Cargo.toml` and commit the refreshed `Cargo.lock`. Do not patch the dependency in place.

## Building

```bash
scripts/build-dameng.sh [arm64|x86_64|both]
```

`rust-toolchain.toml` pins the Rust release and both targets; the script has rustup install them.
Fetching a git dependency needs network access. Xcode does not build this; the plugin target
links the archive `build-dameng.sh` produces, so build it before building `DamengDriver`.

## Checking against live servers

`scripts/probes/check-dameng-driver.sh` and `scripts/probes/check-dameng-charsets.sh` drive this
ABI against DM8 servers; each script's header says what it needs.
