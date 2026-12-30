# TablePro shared core

The Rust crates behind the apps: drivers, connections and SSH, sessions, storage, sync, the account, AI and the MCP server. The Linux app uses them directly. The Windows, Android and Apple apps load them through `crates/ffi`.

`ARCHITECTURE.md` lists the crates and how they depend on each other.

## Rules

- **No windows, no platform services.** What a platform does its own way comes in as a value or a trait from the app, or sits behind `cfg`.
- **Everything builds for Linux, Windows and macOS**, and what `crates/ffi` links for Android builds there too. Put Unix code behind `cfg(unix)`, with the Windows version next to it. Android is `unix` and not `linux`: `ARCHITECTURE.md`, Platforms.
- **An error has a stable `code()` and typed fields.** The app writes the sentence.
- **A database is one crate** in `crates/drivers/`: `docs/adding-drivers.md`.
- **If you reverse a decision in `docs/decisions/`**, add a new record that replaces it.

Storage, errors and tests each have a page in `docs/`.

## Commands

The Linux steps in `linux/AGENTS.md` build the whole workspace and test all of it but `tablepro-ffi`, which CI tests on Linux in a step of its own. For another system, name the packages, because the workspace also has the GTK app:

```bash
cargo test --locked -p tablepro-core --lib
cargo check --locked --target x86_64-pc-windows-msvc -p tablepro-core -p tablepro-storage
```

From a Mac, check Windows with `cargo xwin check`. It needs LLVM's `clang-cl` on your `PATH`. `.github/workflows/core.yml` has the full list of packages.

The terminal needs a library built with Zig. Get it once per clone, and again when `crates/ghostty-vt-sys/ghostty-vt.lock` changes:

```bash
scripts/ghostty-vt/fetch.sh    # on Windows, scripts\ghostty-vt\fetch.ps1
```

The first build takes 3 to 5 minutes. To skip it, set `GHOSTTY_VT_LIB_DIR` to one you've already built. The Windows version only builds on Windows, so leave out `tablepro-terminal` and `ghostty-vt-sys` when you check from a Mac.

A Mac links the system's SQLite, which reads no encrypted file. To test those there, turn on SQLCipher in a run of its own, since the feature changes what every crate of the run links:

```bash
cargo test --locked -p tablepro-driver-sqlite --features sqlcipher
cargo test --locked -p sqlcipher-sys --features on-apple
cargo test --locked -p tablepro-ffi --features sqlcipher --test api encrypted_file::
```

## Every change

These come on top of the list in the root `AGENTS.md`.

- Code style, tests and lint are the same as in `linux/AGENTS.md`.
- Add a changelog fragment to each app that shows the change.
- **Scope** is `core`, or `core-<area>`.
