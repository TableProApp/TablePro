# TablePro for Windows

The Windows app: C# on .NET 10 with WinUI 3, for Windows 10 1809 and later and Windows 11, on x64 and Arm64, over the shared Rust core in `core/` (`core/AGENTS.md`). This folder holds the app, the interop library it reaches the core through, the SQL editor and data grid controls, and their tests.

## Principles

1. **Tests define behavior**, as in the root `AGENTS.md`.
2. **Native only.** WinUI 3 controls, used as the Fluent guidance describes. No custom control where WinUI has one, no web view, no cross-platform toolkit. The SQL editor is our own control because RichEditBox failed its gate (`docs/decisions/0002-sql-editor-control.md`), and the data grid because WinUI has none (`docs/decisions/0003-data-grid-control.md`).
3. **The core does the work.** Drivers, sessions, the catalog, result sets and error codes live in `core/`. This folder words, lays out and styles. What the core lacks is added there, with its Rust tests.
4. **Nothing generated is edited.** `src/TablePro.Interop/Generated/` changes only through the generator (Bindings, below).

## Map

- `TablePro.slnx`: the solution. `global.json`: the .NET 10 SDK, and Microsoft.Testing.Platform as the runner `dotnet test` uses. `Directory.Build.props`: nullable, warnings as errors and the latest recommended analyzers for every project. `Directory.Packages.props`: every package version. `.editorconfig`: the C# style.
- `src/TablePro.Interop`: the library the app calls. Its public API is hand-written; `Generated/` holds the uniffi-bindgen-cs and csbindgen output, all `internal`, so a generator upgrade cannot change what the app sees.
- `tests/TablePro.Interop.Tests`: xunit v3 tests against the real core and real SQLite files. `Live/` reads a table, the core's value corpus (`core/crates/test-support/corpus`) and a save on each engine's server, or in process for DuckDB and SQLite; a server's tests skip where `ci/live-servers.ps1` did not start it (`docs/decisions/0016-live-server-tests.md`).
- `src/TablePro.Editor.Model`: the editor's text, carets, undo history, find, line-state highlighter and the Vim engine (`Vim/`, a port of the macOS one). Plain `net10.0` with no WinUI, so `tests/TablePro.Editor.Model.Tests` runs anywhere.
- `src/TablePro.Graphics`: the one text and drawing stack the controls share, internal to them, over TerraFX; `HostStrings`, the app's strings with their plural forms, which the controls and the app read (`docs/decisions/0021-localization.md`); `UiDispatch.TryEnqueueUi`, which the controls and the app queue UI work through, since work the UI queue still runs as it shuts down would reach elements XAML has already let go of; and `ClipboardText`, the one place that writes the clipboard. The app's `AppClipboard` says so where a copy failed and no status line can.
- `src/TablePro.Editor`: the `SqlEditor` control over that model: Direct2D and DirectWrite in a SwapChainPanel, TSF, the UIA text provider, and the core's lexer through `CoreSqlLexer`.
- `src/TablePro.Terminal.Model`: the terminal's keys by scan code, which keys the app keeps, the cell lattice, the ANSI colors on a light background and UIA's text units. Plain `net10.0`, so `tests/TablePro.Terminal.Model.Tests` runs anywhere.
- `src/TablePro.Terminal`: the `TerminalControl` over a core terminal session: Direct2D and DirectWrite in a SwapChainPanel on the editor's device, keys by scan code, TSF, the mouse, the UIA text provider and its notifications (`docs/decisions/0048-terminal-tabs.md`). `tests/TablePro.Terminal.Tests` runs it in the shared WinUI window on Windows.
- `src/TablePro.DataGrid.Model`: the grid's columns, selection, keys, cell blocks read from the core (`ResultSetData`), pending edits laid over them (`EditedGridData`) and Excel-style copy. Plain `net10.0`, so `tests/TablePro.DataGrid.Model.Tests` runs anywhere; its `Needs=Core` tests load the real core.
- `src/TablePro.DataGrid`: the `DataGridView` control: ItemsRepeater rows that draw their cells with DirectWrite into composition surfaces, frozen columns, the header row, in-place cell editing with pending-change marks, and UIA peers.
- `tests/TablePro.DataGrid.Tests` and `tests/TablePro.Editor.Tests`: each control in a real WinUI window on a thread of its own, the app and window from `tests/Shared/WinUiApp.cs`. They run on Windows and only compile elsewhere.
- `tests/TablePro.DataGrid.Gate` and `tests/TablePro.DataGrid.Gate.Uia`: the grid's timing and behavior gate, outside the solution. `ci/run-gate.ps1` builds and runs it; `.github/workflows/windows-grid-gate.yml` runs it by dispatch.
- `src/TablePro.App`: the WinUI app: one window, the rail, the Connections page, the setup guide, the connection form window, Settings and a workspace per connection (`docs/decisions/0004-app-shell.md`, `docs/decisions/0025-setup-guide-and-shortcut-presets.md`). Strings are in `Strings/en-US/Resources.resw` (`docs/decisions/0021-localization.md`). The package's `tablepro.exe` alias runs `tablepro-cli.exe`, which the core's build links beside the library (`docs/decisions/0019-mcp-server-and-command-line.md`).
- `src/TablePro.App.Model`: the app's settings and session files, the library tree, the connection form's fields, the object folders, the tab and connection lifecycles over small session, editor and run interfaces, and a table tab's pending edits. Plain `net10.0`, so `tests/TablePro.App.Model.Tests` runs anywhere.
- `tests/TablePro.App.UITests`: UI Automation tests (FlaUI) that launch the built app with a data folder of their own, and the installed MSIX once `TABLEPRO_PACKAGE` names its family.
- `ci/`: what the workflows run: `live-servers.ps1` starts the servers of the `Live/` tests, `desktop.ps1` readies a hosted runner's desktop for UI work, and `winget-manifest.py` and `appinstaller.py` write a release's files (`docs/decisions/0020-app-installer-updates.md`).
- `scripts/`: generators that read the macOS app. Run `engine-glyphs.py` after its engine artwork changes or an engine is added, `package-assets.py` after the app icon changes, and `editor-schemes.py` after a built-in theme changes.
- `policy/`: the ADMX template and its `en-US` ADML for Group Policy and MDM, the keys `TablePro.App.Model`'s `ManagedPolicyReader` reads (`docs/decisions/0035-managed-policy.md`).
- `RELEASING.md`: how a release is built, signed, published and sent to winget. `CHANGELOG.md` and `changelog.d/`: the towncrier notes (`.claude/rules/changelog.md`).
- `docs/decisions/`: the decisions only the Windows app makes. `docs/interop.md`: how the app calls the core.
- The core's side of the boundary: `core/crates/ffi` (`core/ARCHITECTURE.md`, Bindings).

## Using the interop library

`docs/interop.md` says what each call does, returns and refuses, and which thread it belongs to. Read it before calling `TablePro.Interop` from the app or changing its public API. What holds everywhere:

- A cancelled call throws `OperationCanceledException` and a failed one `TableProException`, whose `Code` the app words. A statement the server refused is not an exception: the run ends `QueryOutcome.Failed`.
- A `ResultCursor` belongs to one thread and a `TerminalView` to the UI thread.
- The core binds a filter's values; they are never written into SQL here.

## Commands

Run `dotnet` from `windows/`: `global.json` is found only from here, and without it `dotnet test` refuses the test project.

```bash
dotnet build TablePro.slnx
dotnet test --solution TablePro.slnx
```

On macOS the WinUI projects only compile.

The app and its UI tests build on Windows only, so they sit outside the solution. The UI tests run the Native AOT publish, as CI does:

```bash
dotnet build src/TablePro.App -r win-x64 -p:Platform=x64
dotnet publish src/TablePro.App -c Release -r win-x64 -p:Platform=x64 -p:CargoProfile=dev
TABLEPRO_APP="$PWD/src/TablePro.App/bin/x64/Release/net10.0-windows10.0.26100.0/win-x64/publish/TablePro.exe" dotnet test --project tests/TablePro.App.UITests
```

Use `win-arm64` and `ARM64` on Arm64. `dotnet build` makes a JIT build for the debugger; `dotnet publish` compiles with Native AOT, and a trim or AOT warning fails it. Both run unpackaged with the Windows App SDK beside them and keep their files in `%LOCALAPPDATA%\TablePro`, or in `TABLEPRO_DATA_DIR`; the UI tests give each launch a new folder there. `-p:WindowsPackageType=MSIX -p:GenerateAppxPackageOnBuild=true` with `dotnet publish` makes the MSIX, as `RELEASING.md` does, signed with `-p:PackageCertificateThumbprint=` and a certificate whose subject is `CN=TablePro Development`. `TABLEPRO_UI_SCREENSHOTS` names a folder for the tests' light and dark screenshots.

The build runs `cargo build -p tablepro-ffi --features terminal` for the runtime identifier, or for the SDK's own platform when none is given, and copies the library next to the assembly. `-r win-x64` or `-r win-arm64` picks the target, `-c Release` builds the core with Cargo's release profile unless `-p:CargoProfile=` names another, `CARGO_TARGET_DIR` is honoured, and `-p:SkipCoreBuild=true` leaves cargo out. The terminal links libghostty-vt, which needs `scripts/ghostty-vt/fetch.ps1` once per clone, or `GHOSTTY_VT_LIB_DIR` naming a built prefix (`core/AGENTS.md`, Commands); `-p:CoreTerminal=false` builds the core without the terminal. A Windows build copies `conpty.dll` and `<arch>\OpenConsole.exe` from the ConPTY package beside the core. On Windows the core links the hybrid CRT, so `RUSTFLAGS` gains `CoreRustFlags` from `src/TablePro.Interop/TablePro.Interop.csproj` (`docs/decisions/0005-distribution.md`). Building needs the Rust toolchain that `rust-toolchain.toml` names, with the target added, and the .NET 10 SDK; on Windows, MSVC.

Without that toolchain, CI builds the app in Debug: `gh workflow run windows-debug-app.yml --ref <branch> -f architecture=both` (or `x64`, `Arm64`), then `gh run download <run> -n windows-debug-app-x64` (or `-Arm64`). The artifact, kept 3 days, is a self-contained JIT publish with the core's dev profile, which runs on a Windows with no .NET or Windows App SDK installed. It takes a development server and keys from the environment (`docs/decisions/0008-tablepro-account.md`), so it is for testing only and never goes to users.

`.claude/skills/fix-issue/scripts/verify.sh --platform windows <step>` runs these and the core's Rust tests with a verdict; its steps and when each runs: `.claude/skills/fix-issue/references/platform-windows.md`, Verify.

## Bindings

The generated files are committed: the API change is reviewed in the pull request, a build needs no generator, and an editor knows the types before the first build. CI's macOS job generates them again before the tests and fails when they differ, keeping the generated files as its `windows-bindings` artifact.

After a change to the FFI crate's exported API, its UniFFI items, `src/window_abi.rs` or `src/terminal_abi.rs`, generate them and commit the result:

```bash
cargo install uniffi-bindgen-cs --locked --git https://github.com/NordSecurity/uniffi-bindgen-cs --tag v0.11.1+v0.31.0
dotnet msbuild src/TablePro.Interop -t:GenerateBindings
```

Pass `-p:UniffiBindgenCs=<path>` when it is not on `PATH`; the target refuses another version. uniffi-bindgen-cs supports one UniFFI minor, 0.31, so it and the core's `uniffi` move together. Its settings are in `core/crates/ffi/uniffi.toml`, and csbindgen runs as the crate's `csbindgen` example.

## Every change

1. **Tests.** Behavior of the interop library gets a test in `tests/` against a real database file. Behavior of the core gets its Rust test in `core/crates/ffi`.
2. **Changelog.** A user-visible change adds `changelog.d/<PR>.<type>.md`; only a release PR edits `CHANGELOG.md` (`.claude/rules/changelog.md`).
3. **Strings.** Every word the app shows is in `src/TablePro.App/Strings/en-US/Resources.resw`: `x:Uid` in XAML, `Strings.Get`, `Format` or `Plural` in the app, `HostStrings` in a control. A count takes `Plural` and `{n:N0}`, never a comparison with one, and a join of words is a string too (`docs/decisions/0021-localization.md`). `LocalizationTests` fails on the common shapes; a literal a helper passes on to a control is the review's to catch.
4. **Code style.** `.editorconfig` and the analyzers; a warning fails the build. A comment is one `//` line that says why, never what: no XML doc and no multi-line block.
5. **Commit scope**: `windows` or `windows-<area>`.

## CI

`.github/workflows/windows.yml`, which `ci.yml` calls when the `windows` suite changed. Its jobs and how to read a red one: `.claude/skills/fix-issue/references/verification-windows.md`, Reading CI. `.github/workflows/release-windows.yml` builds and ships a release (`RELEASING.md`).
