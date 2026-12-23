# TablePro for Windows

The Windows app is C# on .NET 10 with WinUI 3, on the shared core in `core/`. It runs on Windows 10 1809 and later, on x64 and Arm.

Use the control WinUI already has, the way the Fluent guidance describes it. Only the SQL editor, the data grid and the terminal are our own, because WinUI has nothing that fits (`docs/decisions/0002-sql-editor-control.md`, `0003-data-grid-control.md`, `0048-terminal-tabs.md`). How screens are built: `.claude/rules/design-windows.md`.

Drivers, sessions, results and errors belong in the core. This folder only shows them. If the core can't do something you need, add it there, with a Rust test.

## Where things are

Each project in `src/` has its tests in `tests/<Name>.Tests`. The ones ending in `.Model` have no WinUI, so their tests run on any system.

| Project | What's in it |
| --- | --- |
| `TablePro.App`, `App.Model` | The app: windows, pages, settings, tabs |
| `TablePro.Interop` | How the app calls the core. `Generated/` is written by a tool |
| `TablePro.Editor`, `Editor.Model` | The SQL editor |
| `TablePro.DataGrid`, `DataGrid.Model` | The data grid |
| `TablePro.Terminal`, `Terminal.Model` | The terminal |
| `TablePro.Graphics` | Drawing, shared strings, the clipboard and the UI queue |

- `tests/TablePro.App.UITests` runs the built app. `tests/TablePro.Interop.Tests/Live` uses real database servers.
- `scripts/` copies the engine icons, the app icon and the editor themes from the Mac app. Run the matching script when one of those changes.
- `policy/` is the Group Policy template.
- `docs/interop.md` describes every call into the core. Read it before you use or change one.

## Rules

- **A canceled call throws `OperationCanceledException`, and a failed one `TableProException`.** The app words the message from its `Code`. A query the server refused is neither: the run ends with `QueryOutcome.Failed`.
- **A `ResultCursor` stays on one thread**, and a `TerminalView` on the UI thread.
- **Filter values are bound by the core.** Don't write them into SQL.
- **Queue UI work with `TryEnqueueUi`.** Plain queued work can still run while the app closes, on controls that are gone.
- **Write to the clipboard through `ClipboardText`.**
- **Don't edit `Generated/`.** After you change the core's public API in `core/crates/ffi`, run `verify.sh --platform windows bindings` and commit the result.

## Commands

Run `dotnet` from `windows/`. It doesn't find its settings anywhere else.

```bash
dotnet build TablePro.slnx
dotnet test --solution TablePro.slnx
```

These work on a Mac too, but WinUI projects only compile there. Building the app, running the UI tests and all the options are in [`CONTRIBUTING.md`](CONTRIBUTING.md). `verify.sh` runs the same steps and tells you what failed: `.claude/skills/fix-issue/references/windows.md`. Releases: `RELEASING.md`.

## Every change

These come on top of the list in the root `AGENTS.md`.

- **Tests** use the real core and a real database file. A change in the core gets a Rust test there.
- **Changelog** fragments go in `windows/changelog.d/`.
- **Strings** are in `src/TablePro.App/Strings/en-US/Resources.resw`. Read them with `x:Uid` in XAML, `Strings.Get`, `Format` or `Plural` in the app, and `HostStrings` in a control. A count always uses `Plural`. How they're worded: `docs/wording.md`.
- **Style** comes from `.editorconfig`, and a warning fails the build. A comment is one `//` line that says why.
- **Scope** is `windows`, or `windows-<area>`.
