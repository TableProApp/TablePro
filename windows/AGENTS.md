# TablePro for Windows

The Windows app: C# on .NET 10 with WinUI 3, for Windows 10 1809 and later and Windows 11, on x64 and Arm64, over the shared Rust core in `core/` (`core/AGENTS.md`). This folder holds the app, the interop library it reaches the core through, the SQL editor and data grid controls, and their tests.

This is the guide for work under `windows/`. The root `AGENTS.md` holds the rules every app shares. Claude Code loads this file through `windows/CLAUDE.md` once a file under `windows/` is read; Codex reads it when started in `windows/`.

## Principles

1. **Tests define behavior**, as in the root `AGENTS.md`.
2. **Native only.** WinUI 3 controls, used as the Fluent guidance describes. No custom control where WinUI has one, no web view, no cross-platform toolkit. The SQL editor is our own control because RichEditBox failed its gate (`docs/decisions/0002-sql-editor-control.md`), and the data grid because WinUI has none (`docs/decisions/0003-data-grid-control.md`).
3. **The core does the work.** Drivers, sessions, the catalog, result sets and error codes live in `core/`. This folder words, lays out and styles. What the core lacks is added there, with its Rust tests.
4. **Nothing generated is edited.** `src/TablePro.Interop/Generated/` changes only through the generator (Bindings, below).

## Map

- `TablePro.slnx`: the solution. `global.json`: the .NET 10 SDK, and Microsoft.Testing.Platform as the runner `dotnet test` uses. `Directory.Build.props`: nullable, warnings as errors and the latest recommended analyzers for every project. `Directory.Packages.props`: every package version. `.editorconfig`: the C# style.
- `src/TablePro.Interop`: the library the app calls. Its public API is hand-written; `Generated/` holds the uniffi-bindgen-cs and csbindgen output, all `internal`, so a generator upgrade cannot change what the app sees. The project is AOT and trim compatible, and its analyzers fail the build otherwise.
- `tests/TablePro.Interop.Tests`: xunit v3 tests against the real core and real SQLite files. `Live/` reads a table, the core's value corpus (`core/crates/test-support/corpus`) and a save on each engine's server, or in process for DuckDB; a server's tests skip where `ci/live-servers.ps1` did not start it (`docs/decisions/0016-live-server-tests.md`).
- `src/TablePro.Editor.Model`: the editor's text, carets, undo history, find, line-state highlighter and the Vim engine (`Vim/`, a port of the macOS one). Plain `net10.0` with no WinUI, so `tests/TablePro.Editor.Model.Tests` runs anywhere.
- `src/TablePro.Graphics`: the one text and drawing stack the controls share: Direct3D, Direct2D and DirectWrite through TerraFX, the editor's swap chain and line layouts, theme colors and the font fallback warm-up, internal to the controls; and `HostStrings`, the app's strings with their plural forms, which the controls and the app read (`docs/decisions/0021-localization.md`).
- `src/TablePro.Editor`: the `SqlEditor` control over that model: Direct2D and DirectWrite in a SwapChainPanel, TSF, the UIA text provider, and the core's lexer through `CoreSqlLexer`.
- `src/TablePro.DataGrid.Model`: the grid's columns, selection, keys, cell blocks read from the core (`ResultSetData`), pending edits laid over them (`EditedGridData`) and Excel-style copy. Plain `net10.0`, so `tests/TablePro.DataGrid.Model.Tests` runs anywhere; its `Needs=Core` tests load the real core.
- `src/TablePro.DataGrid`: the `DataGridView` control: ItemsRepeater rows that draw their cells with DirectWrite into composition surfaces, frozen columns, the header row, in-place cell editing with pending-change marks, and UIA peers.
- `tests/TablePro.DataGrid.Tests` and `tests/TablePro.Editor.Tests`: each control in a real WinUI window on a thread of its own, the app and window from `tests/Shared/WinUiApp.cs`. They run on Windows and only compile elsewhere.
- `tests/TablePro.DataGrid.Gate` and `tests/TablePro.DataGrid.Gate.Uia`: the grid's timing and behavior gate, outside the solution. `ci/run-gate.ps1` builds and runs it; `.github/workflows/windows-grid-gate.yml` runs it by dispatch.
- `src/TablePro.App`: the WinUI app: one window, the rail, the Connections page, the setup guide, the connection form window, Settings and a workspace per connection (`docs/decisions/0004-app-shell.md`, `docs/decisions/0025-setup-guide-and-shortcut-presets.md`). Strings are in `Strings/en-US/Resources.resw` (`docs/decisions/0021-localization.md`). The package's `tablepro.exe` alias runs `tablepro-cli.exe`, which the core's build links beside the library (`docs/decisions/0019-mcp-server-and-command-line.md`).
- `src/TablePro.App.Model`: the app's settings and session files, the library tree, the connection form's fields, the object folders, the tab and connection lifecycles over small session, editor and run interfaces, and a table tab's pending edits. Plain `net10.0`, so `tests/TablePro.App.Model.Tests` runs anywhere.
- `tests/TablePro.App.UITests`: UI Automation tests (FlaUI) that launch the built app with a data folder of their own, and the installed MSIX once `TABLEPRO_PACKAGE` names its family.
- `ci/live-servers.ps1`: starts one server the `Live/` interop tests reach on the x64 runner, for `windows.yml`.
- `ci/desktop.ps1`: readies a hosted runner's desktop for UI work (privacy settings window, WSL console, display size, window dragging), for `windows.yml`, `release-windows.yml` and the grid gate.
- `ci/winget-manifest.py`: writes a release's winget manifest, for `release-windows.yml`.
- `ci/appinstaller.py`: a release's package version and channel, its App Installer file and the channel files on updates.tablepro.app, for `release-windows.yml` (`docs/decisions/0020-app-installer-updates.md`). Its tests run in CI's Lint job.
- `scripts/engine-glyphs.py`: writes `src/TablePro.App/Resources/EngineGlyphs.xaml` from the macOS app's engine artwork. Run it after that artwork changes or an engine is added.
- `scripts/package-assets.py`: writes the MSIX logos in `src/TablePro.App/Assets` from the app icon. Run it after the icon changes.
- `scripts/editor-schemes.py`: writes `src/TablePro.Editor.Model/ColorSchemes.Themes.cs`, the editor's color schemes, from the macOS app's built-in themes. Run it after a theme changes.
- `RELEASING.md`: how a release is built, signed, published and sent to winget. `CHANGELOG.md` and `changelog.d/`: the towncrier notes (`.claude/rules/changelog.md`).
- `docs/decisions/`: the decisions only the Windows app makes.
- The core's side of the boundary: `core/crates/ffi` (`core/ARCHITECTURE.md`, Bindings).

## Using the interop library

- Every async call starts on the thread pool, because the generated code finishes a call on the thread that awaits it. Its continuation comes back to the caller's context as usual.
- A `CancellationToken` fires the core's own cancel token, since UniFFI cannot cancel a call. A cancelled call throws `OperationCanceledException`; a failed one throws `TableProException`, whose `Code` the app words. A statement the server refused is not an exception: the run ends `QueryOutcome.Failed`.
- `QueryEditor.Run` returns at once. Read the run's events with `ReadEventsAsync` on the UI thread; rows that arrive while it is busy come as one event.
- A grid reads a `ResultSet` through `ResultCursor.Fetch`, one window per visible range. A cursor belongs to one thread, and a window cannot be read after the cursor's next fetch.
- `DataGridView.SetData(new ResultSetData(set, columns))` shows a set. Call the grid's `RowsChanged` after each `RowsAppended`. Sorting is the host's: the grid raises `SortRequested` and shows `Sort`. `EditedGridData.Arrange` sets the columns the grid shows and their order, and `RearrangeColumns` tells the grid; the grid's columns are then display positions, which `DataColumn` maps to the set's.
- The core writes every sorted statement: `ReadTablePageAsync` reads a table's page with its sort and filter on a pooled connection and returns its run, `SortedQuery` writes a query result's, null when the statement cannot run again or the engine cannot name the column. `ResultSet.SortedAsync` then sorts the rows held (`core/docs/decisions/0007-sorting-a-result.md`). `ReadTablePageAsync` takes the page's offset, or for an engine that pages on the server (`CanSeek` false, Cassandra) the `PageResume` the page before handed back through `NextPage()`, since an offset there reads through every row before it; `CountRowsAsync` counts the rows the filter picks, and `EstimateRowsAsync` gives the whole table's count from the engine's statistics, null where it keeps none. The filter's values are bound by the core, never written into SQL here (`core/docs/decisions/0022-browsing-through-the-ffi.md`).
- `GetTableInfoAsync` gives a table's row estimate, comment and data, index and total size, each null where the engine keeps none. `ConnectionLibrary.SetGroupColorAsync` sets or clears a group's colour, and `TableProCore.CheckJumpHosts` checks the SSH jump hosts as a connect reads them (`docs/decisions/0013-row-details-column-layout-and-selection-summary.md`).
- `GetStructureAsync` gives a table's columns, indexes, foreign keys and CREATE script, `GetObjectDefinitionAsync` a routine's, trigger's or sequence's source, `ExportRowsAsync` and `ExportTableAsync` write a file through the core's encoders, and `TableProCore.OpenHistoryAsync` the query history, which withholds what the engine says holds a secret and keeps the age and count `PruneAsync` is given.
- `DatabaseSession.CatalogAbilities` says what the engine does to whole tables, schemas and databases, and `PlanCatalogChange` gives a `CatalogChange` with its statements and Safe Mode gate, which `RunAsync` runs once; `RefreshSchemasAsync` reads the schemas again. `ExportRowsAsync` and `ExportTableAsync` report the rows written to an `IProgress<long>` (`docs/decisions/0012-catalog-operations-table-filters-and-export-progress.md`).
- `TableProCore.OpenSavedQueryDatabaseAsync` gives the saved queries' database, `saved_queries.db` in the data folder, a store apart from the history in `history\history.db` (core ADR 0060 as amended); its `OpenSavedQueries` and `OpenFavourites` give the saved queries with their folders and the marked tables and databases, per saved connection. `QueryHistory.SetPinnedAsync` pins a run and `ExportAsync` writes runs to a file. `DatabaseSession.OpenCsvImportAsync` gives a `CsvImport` that previews a file, suggests a mapping, plans it with a Safe Mode gate and runs it once; a field a column cannot read comes back as `CsvImportCheck.RowRefused`, not an exception. `ConnectionLibrary.DuplicateAsync` copies a connection with its secrets and `ExportAsync` writes the connections file without them (`core/docs/decisions/0030-storage-import-and-library-through-the-ffi.md`); `ImportAsync` merges one and returns the ids it wrote in `ConnectionIds` (core 0057).
- A table tab edits through `DatabaseSession.OpenTableEditorAsync`: the app sends what was typed (`CellEdit`) per row of the page's `ResultSet`, and `TableEditor.Plan` gives a `RowSave` with its statements and Safe Mode gate, which `RunAsync` saves (`core/docs/decisions/0019-row-edits-through-the-ffi.md`). Each `EditColumn` says what it holds (`Kind`) and an enum's or a set's `Labels`, which pick its editor; `AppLink.Parse` reads a `tablepro://` link with the core's grammar (`docs/decisions/0018-links-files-notifications-type-editors-and-json.md`).
- A query result edits through `DatabaseSession.OpenResultEditorAsync(sql, rows)`, the same `TableEditor` with one column per result column; its `Lock` says why a result is not one keyed table's rows. The app refuses a run with several results, an open or unknown transaction and a tab in another database before it asks (`core/docs/decisions/0033-foreign-import-and-result-editing-through-the-ffi.md`).
- `TableProCore.GetForeignSourcesAsync(dirs, depth)` lists the other apps found under `ForeignAppDirs.ForCurrentUser()`, each with its `Availability` (`Unreadable` carries the code of data it could not read), `PasswordOffer`, `StartsTicked` and `Preselected`; `ForeignScanDepth.Presence` reads no count, for a check that must answer fast. `ReadForeignAsync` gives a `ForeignImportReview` whose `Choices()` follow each check, and `ApplyAsync` writes the connections, their passwords into Credential Manager and the saved queries once, and returns the ids it wrote in `ConnectionIds` (core 0057); DataGrip's KeePass key opens with the user's DPAPI (core 0033), and DBX's key comes from Credential Manager or its DPAPI copy (core 0039).
- `TableProCore.KeymapPreset(id, platform)` gives a shortcut preset's rows for the platform named, never the one the build runs on, and `KeymapPresets(platform)` the presets offered there; both throw `keymap.*` codes (core 0058).
- `DatabaseSession.Layout` says how the server's databases stand to the catalog, `GetDatabasesAsync` lists them, and `OpenEditorAsync(database)` opens an editor that runs in one (opened there or moved there; one that cannot reach it throws). `QueryEditor.Database` follows a typed USE. `TableProCore.ConnectAsync(database:)` opens a saved connection in another of its databases, and `OpenKey` reads a key-value engine's key a window at a time (`KeyReader`).
- `SqlSyntax.Tokenize` and `SqlSyntax.Statements` read SQL as the core does, from the editor's UTF-16 text with no copy into a UniFFI string; `Statements` splits as `StatementAt` and the drivers do. A failed run's `CoreError.Server.Position` counts characters from 1 from the start of the SQL the run was given.
- `DatabaseSession.CompleteAsync` gives a `SqlCompletion` for a caret in an editor's text, in the tab's database, from the catalog reads the object tree shares; its `Rank` narrows it per word typed and takes milliseconds on a large catalog, so a UI thread calls it from the pool. `SqlFormatter.Format` and `FormatSelection` reformat through the core, keeping a statement as typed where the formatter would change its tokens (`docs/decisions/0002-sql-editor-control.md`, Completion and format).
- `QueryEvent.Finished.Transaction` is the transaction the editor's connection is left in. A session's `Health` is waited on with `WaitForHealthChangeAsync`, which returns once it differs from the one passed in.
- The app starts the core with `TableProCore.CreateWithSystemSecrets`, so the core keeps secrets in Credential Manager itself. `ISecretStore` is for tests and hosts with a store of their own; the core calls it on a thread of its own.
- `TableProCore.Library` reads and writes the saved connections in the storage directory the configuration names. A list the app shows is rebuilt from `GetSnapshotAsync` after each change.
- `ConnectionLibrary.GetSnapshotAsync(projectId)` is what one project shows, with its own `Recent`; the call without one is the whole library, for a reader by id. `SavedConnection.ProjectId` and `ConnectionGroup.ProjectId` are the project the core says the entry shows in. `CreateProjectAsync`, `RenameProjectAsync`, `SetProjectColorAsync`, `MoveProjectsAsync`, `DeleteProjectAsync`, `MoveToProjectAsync` and `MoveGroupsToProjectAsync` write; `QueryHistory.SearchAsync` takes a project, `DeleteForConnectionAsync` removes a deleted connection's runs, and `McpServer.SetActiveProject` tells the server the project the app shows (`docs/decisions/0027-connection-projects.md`).
- A result share's columns start from `ResultSet.GetShareMaskingAsync` (what the detectors see), `GetShareSummaryAsync` says what a share with the sheet's choices sends and `GetSharePreviewAsync` shows it masked as sent; `CreateShareAsync` takes the same choices. Nothing else masks (`docs/decisions/0010-data-masking.md`).
- `TableProCore.Assistant` keeps provider keys in the core's store (`HasKeyAsync`, `SetKeyAsync`; a key never comes back), lists models, writes a conversation's system prompt from a session's catalog (`StartConversationAsync`) and returns an `AiReply` at once, whose `ReadEventsAsync` streams the text and ends `Finished`, `Failed` or `Stopped`. A saved connection under `AiPolicy.Never` is refused with `ai.blocked`; asking under Ask is the app's (`docs/decisions/0014-ai-assistant.md`).
- `TableProCore.OpenMcpServer` gives the app's one `McpServer`: `Apply` runs it while Settings has it on, `Status` and `Clients` change through `ReadChangesAsync`, and `GetAccessTokenAsync` and `RegenerateTokenAsync` read and replace the token in Credential Manager. Its tools reach the saved connections `ConnectAsync` opened; the core calls `IMcpAppHost` on a thread it lets block to open a connection or ask about a client's write. `SavedConnection.ExternalAccess` is the connection's External clients level (`docs/decisions/0019-mcp-server-and-command-line.md`).
- `TableProCore.OpenAccountAsync` opens the TablePro account once per app; `ReadStatusChangesAsync` gives its status on the UI thread, and its share calls (`GetShareLimitsAsync`, `CreateShareAsync` from a finished `ResultSet`, `ListSharesAsync`, `RevokeShareAsync`, `ExtendShareAsync`, `FetchSharedAsync`) throw `account.*` codes. `ShareLinks` holds the core's secret scan and deep link rule (`docs/decisions/0008-tablepro-account.md`, `docs/decisions/0009-share-links.md`). `Access(code)` is the core's gate for a feature code, which the app asks only through `Workbench.Gate` (`docs/decisions/0023-license-ask-and-paid-feature-gate.md`). `AccountStatus.HasPaid` is the core's answer to whether this person has paid, and `Support` holds the license ask's rules over one `SupportAskState` (the schedule, the quiet moment after a finished query and its timing) and writes every purchase and sponsor link (`docs/decisions/0032-support-ask-from-the-core.md`).
- `TableProCore.OpenSyncAsync` opens TablePro Sync over the account's sign-in; the app holds one through `SyncHost`, which opens it again after a sign-in or provider change. `TableProSync.ReadChangesAsync` says whether the status or the keys changed, its calls throw `sync.*` and `keys.*` codes, and `CoreError.Sync` carries a refusal's step-up, retry delay, refused change or lock (`docs/decisions/0029-tablepro-sync.md`). Its key calls run the end-to-end flows; a `CoreError.StepUp` challenge goes to `TableProAccount.StepUpAsync` once and the call runs again (`docs/decisions/0030-end-to-end-encryption.md`).
- `TableProSync`'s team calls read Team Library's teams and items, publish every saved query from `SavedQueries.GetAllAsync` and saved connections by id, edit a team's copy, open its secrets, settle conflicts with the digest listed and run the team keys; `TableProCore.ConnectSharedRowAsync` connects a team's copy with the secrets given and `SharedRowLocalUses` lists what it would use of this computer. Each Team Library call takes the `TeamLibraryOwner` read under the sign-in it means (`GetTeamLibraryOwner`), and `SyncHost.LeaseAsync` keeps the service of a sign-in that ended open for the delete after sign-out (`docs/decisions/0031-team-library-and-team-keys.md`, `docs/decisions/0033-team-library-connections-and-local-credentials.md`).

## Commands

Run `dotnet` from `windows/`: `global.json` is found only from here, and without it `dotnet test` refuses the test project.

```bash
dotnet build TablePro.slnx
dotnet test --solution TablePro.slnx
```

On macOS the solution builds `TablePro.Editor` as a compile check only: WinUI's PRI and manifest tools run on Windows.

The app and its UI tests build on Windows only, so they sit outside the solution. The UI tests run the Native AOT publish, as CI does:

```bash
dotnet build src/TablePro.App -r win-x64 -p:Platform=x64
dotnet publish src/TablePro.App -c Release -r win-x64 -p:Platform=x64 -p:CargoProfile=dev
TABLEPRO_APP="$PWD/src/TablePro.App/bin/x64/Release/net10.0-windows10.0.26100.0/win-x64/publish/TablePro.exe" dotnet test --project tests/TablePro.App.UITests
```

Use `win-arm64` and `ARM64` on Arm64. `dotnet build` makes a JIT build for the debugger; `dotnet publish` compiles with Native AOT, and a trim or AOT warning fails it. Both run unpackaged with the Windows App SDK beside them and keep their files in `%LOCALAPPDATA%\TablePro`, or in `TABLEPRO_DATA_DIR`; the UI tests give each launch a new folder there. `-p:WindowsPackageType=MSIX -p:GenerateAppxPackageOnBuild=true` with `dotnet publish` makes the MSIX, as `RELEASING.md` does, signed with `-p:PackageCertificateThumbprint=` and a certificate whose subject is `CN=TablePro Development`. `TABLEPRO_UI_SCREENSHOTS` names a folder for the tests' light and dark screenshots.

The build runs `cargo build -p tablepro-ffi` for the runtime identifier, or for the SDK's own platform when none is given, and copies the library next to the assembly. `-r win-x64` or `-r win-arm64` picks the target, `-c Release` builds the core with Cargo's release profile unless `-p:CargoProfile=` names another, `CARGO_TARGET_DIR` is honoured, and `-p:SkipCoreBuild=true` leaves cargo out. On Windows the core links the hybrid CRT, so `RUSTFLAGS` gains `CoreRustFlags` from `src/TablePro.Interop/TablePro.Interop.csproj` (`docs/decisions/0005-distribution.md`). Building needs the Rust toolchain that `rust-toolchain.toml` names, with the target added, and the .NET 10 SDK; on Windows, MSVC.

The core's Rust tests: `cargo test -p tablepro-ffi`, from the top of the repository.

`.claude/skills/fix-issue/scripts/verify.sh --platform windows <step>` runs these with a verdict; its steps and when each runs: `.claude/skills/fix-issue/references/platform-windows.md`, Verify.

## Bindings

The generated files are committed: the API change is reviewed in the pull request, a build needs no generator, and an editor knows the types before the first build. CI's macOS job generates them again and fails when they differ.

After a change to the FFI crate's exported API, its UniFFI items or `src/window_abi.rs`, generate them and commit the result:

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
5. **Commits and pull requests** follow the root rules, with scope `windows` or `windows-<area>`.

## CI

`.github/workflows/windows.yml`, which `ci.yml` calls when the `windows` suite changed (`.claude/rules/ci.md`). It builds the core and runs the tests on x64, Arm64 and macOS runners, the `Live/` tests against their servers on a second x64 runner, publishes the app with Native AOT and runs its UI tests on the Windows runners with their screenshots as an artifact, and on macOS checks the committed bindings. CI's Lint job runs zizmor on every workflow. `.github/workflows/release-windows.yml` builds and ships a release (`RELEASING.md`).
