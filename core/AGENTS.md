# TablePro shared core

The Rust crates every platform's app builds on: the domain types and the driver contract, one crate per database engine, the network and SSH transports, sessions, storage, the MCP server and the AI client. None has a GUI. The Linux app (`linux/`) uses them directly, the Windows app through `crates/ffi`, and the macOS app through the same crate one slice at a time ([ADR 0001](docs/decisions/0001-shared-core.md), [ADR 0010](docs/decisions/0010-macos-on-the-core.md)).

This is the guide for work under `core/`. The root `AGENTS.md` holds the rules every app shares. Claude Code loads this file through `core/CLAUDE.md` once a file under `core/` is read; Codex reads it when started in `core/`, so otherwise read it yourself.

## Principles

1. **Tests define behavior**, as in the root `AGENTS.md`.
2. **No GUI, no platform service.** A core crate depends on no GUI toolkit and on no platform crate. What a platform does its own way comes in as a value or a trait the app passes in, or sits behind a `cfg` split; `ARCHITECTURE.md`, Platforms, lists both.
3. **Every target builds.** A change keeps the crates building for Linux, Windows (x64 and Arm64) and macOS. `std::os::unix`, `rustix`, `/proc` and Unix sockets go behind `cfg(unix)` or `cfg(target_os = "linux")`, with the other platforms' answer beside them.
4. **One-directional crates.** `ARCHITECTURE.md` has the graph. Linux and Windows link their drivers at compile time for good (`docs/decisions/0025-linux-and-windows-link-their-drivers.md`); the driver ABI in `docs/decisions/0004-driver-plugin-abi.md` is for macOS.
5. **Errors carry a code, not a sentence.** Each boundary error has a stable `code()` and typed fields; an app words it. No translation catalog lives here.
6. **Decisions are recorded.** One that holds for every platform goes in `docs/decisions/` (`docs/decisions/README.md`).

## Map

- `crates/core`, `crates/net`, `crates/ssh`, `crates/storage`, `crates/session`, `crates/ai`, `crates/mcp`, `crates/cloud-api`, `crates/account`, `crates/keys`, `crates/records`, `crates/sync`, `crates/sync-host`, `crates/cli`, `crates/terminal`: the libraries. `crates/ghostty-vt-sys`: libghostty-vt, which the terminal links ([ADR 0132](docs/decisions/0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md)). `crates/drivers/*`: one crate per engine. `crates/ffi`: the library the Windows and Apple apps load (`ARCHITECTURE.md`, Bindings). `crates/bindgen`: the Swift binding generator. `crates/test-fixtures`, `crates/test-support` and `crates/sync/testing`: test-only.
- `ARCHITECTURE.md`: the crates, the graph, the platform seams and the driver layer. `docs/decisions/`: the cross-platform decisions.
- The Cargo workspace and its tool settings are at the top of the repository: `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `rustfmt.toml`, `clippy.toml`, `deny.toml`, `.config/nextest.toml`.
- Until another app builds the core, the Linux docs hold its contracts: `linux/docs/adding-drivers.md`, `linux/docs/drivers/`, `linux/docs/error-handling.md`, `linux/docs/testing.md` and `linux/docs/storage.md`.

## Commands

The Linux wrapper builds and tests the whole workspace (`linux/AGENTS.md`, Commands). For another target, name the packages, since the workspace also holds the GTK app:

```bash
cargo check --locked --target x86_64-pc-windows-msvc -p tablepro-core -p tablepro-storage ...
cargo test --locked -p tablepro-core --lib
```

From macOS, `cargo xwin check` with LLVM's `clang-cl` on `PATH` checks the Windows targets. `.github/workflows/core.yml` runs the same on Windows and macOS runners, with the package list.

`ghostty-vt-sys` builds libghostty-vt with Zig 0.17.x and never downloads, and a workspace build includes it. Once per clone, and after a change to `core/crates/ghostty-vt-sys/ghostty-vt.lock`:

```bash
scripts/ghostty-vt/fetch.sh    # Windows: scripts\ghostty-vt\fetch.ps1
```

It puts the checked tarballs and this host's Zig in `.cache/ghostty-vt`, where `build.rs` finds them. The first build of the crate takes about 3 to 5 minutes per target. `GHOSTTY_VT_LIB_DIR` names a prefix already built, such as `prefix` in a build's `OUT_DIR` or the one CI caches, and skips Zig. A Windows target builds the library only on Windows, so a check from macOS leaves out `-p tablepro-terminal -p ghostty-vt-sys` or sets `GHOSTTY_VT_LIB_DIR`.

## Every change

- Code style, tests and lint follow `linux/AGENTS.md`, Code style and Every change: the workspace lints, no `unwrap` outside tests, `tracing` for logs, comments that say why.
- A user-visible change adds its fragment to the app that shows it, in that app's `changelog.d/`. A change no app shows adds none.
- Commits and pull requests follow the root rules, with scope `core` or `core-<area>`.
