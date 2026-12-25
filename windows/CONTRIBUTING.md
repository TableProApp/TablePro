# Contributing to TablePro for Windows

[`AGENTS.md`](AGENTS.md) says how the app is organized and what every change needs. This page is about building it.

## Setup

You need the .NET 10 SDK, and Rust through [rustup](https://rustup.rs), which picks the version in `rust-toolchain.toml`. On Windows, also install the MSVC build tools. Then add the targets, and get the terminal's library once per clone:

```bash
rustup target add x86_64-pc-windows-msvc aarch64-pc-windows-msvc
scripts/ghostty-vt/fetch.ps1
```

## Build and test

Run these from `windows/`:

```bash
dotnet build TablePro.slnx
dotnet test --solution TablePro.slnx
```

The build compiles the core first, with `cargo build -p tablepro-ffi --features terminal`, and copies it next to the app. You can change that:

| Option | What it does |
| --- | --- |
| `-r win-x64`, `-r win-arm64` | Picks the processor |
| `-c Release` | Builds everything for release, the core too |
| `-p:CargoProfile=dev` | Picks the core's profile yourself |
| `-p:SkipCoreBuild=true` | Uses the core that's already there |
| `-p:CoreTerminal=false` | Leaves out the terminal and its library |
| `CARGO_TARGET_DIR` | Shares one core build between worktrees |
| `GHOSTTY_VT_LIB_DIR` | Uses a terminal library you've already built |

If you run `cargo` yourself, use the `RUSTFLAGS` from `CoreRustFlags` in `src/TablePro.Interop/TablePro.Interop.csproj`. The core links the C runtime in its own way: `docs/decisions/0005-distribution.md`.

## Run the app

This needs Windows. On Arm, use `win-arm64` and `ARM64`.

```bash
dotnet build src/TablePro.App -r win-x64 -p:Platform=x64
```

A build is for debugging. What users get is the Native AOT version, where a trim warning is an error:

```bash
dotnet publish src/TablePro.App -c Release -r win-x64 -p:Platform=x64 -p:CargoProfile=dev
```

Both keep their files in `%LOCALAPPDATA%\TablePro`, or in the folder `TABLEPRO_DATA_DIR` names.

To make an installer package, add `-p:WindowsPackageType=MSIX -p:GenerateAppxPackageOnBuild=true` to the publish command, and `-p:PackageCertificateThumbprint=` with a certificate for `CN=TablePro Development` to sign it.

## UI tests

Publish the app first, as above. Then:

```bash
TABLEPRO_APP="$PWD/src/TablePro.App/bin/x64/Release/net10.0-windows10.0.26100.0/win-x64/publish/TablePro.exe" dotnet test --project tests/TablePro.App.UITests
```

Each test starts the app with an empty data folder. `TABLEPRO_UI_SCREENSHOTS` names a folder for light and dark screenshots.

## Without a build machine

CI can build a debug version for you to try:

```bash
gh workflow run windows-debug-app.yml --ref <branch> -f architecture=both
gh run download <run> -n windows-debug-app-x64
```

It runs without .NET installed and is kept for 3 days. It can point at a test server (`docs/decisions/0008-tablepro-account.md`), so don't give it to users.

## Change the core's API

The C# files in `src/TablePro.Interop/Generated/` are committed, so reviewers can see what changed. After you change what `core/crates/ffi` exports, or `window_abi.rs` or `terminal_abi.rs` in it, write them again:

```bash
cargo install uniffi-bindgen-cs --locked --git https://github.com/NordSecurity/uniffi-bindgen-cs --tag v0.11.1+v0.31.0
dotnet msbuild src/TablePro.Interop -t:GenerateBindings
```

Use exactly this version. It has to match the core's `uniffi`. If it's not on your `PATH`, pass `-p:UniffiBindgenCs=<path>`. CI fails if the files are out of date.
