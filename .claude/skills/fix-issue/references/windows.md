# Windows

The app is in `windows/`, and it calls the core through `core/crates/ffi`. Read `windows/AGENTS.md`, and `windows/docs/interop.md` when you touch the interop library. The oldest system we support is Windows 10 1809 (build 17763).

A build doesn't catch every API that's too new for it. Check at run time with `ApiInformation.IsApiContractPresent`, `IsTypePresent` or the type's own check. Where CA1416 warns, it accepts only `OperatingSystem.IsWindowsVersionAtLeast`.

## Steps

Pass `--platform windows` when you're not on Windows.

| Step | When |
| --- | --- |
| `build` | Always. It's also the lint, since a warning fails it |
| `test <project> [filter]` | Always, for the projects that cover what you changed. With no name it runs them all, which you want before the pull request |
| `core [package] [filter]` | The core changed. Without a name it tests `tablepro-ffi` |
| `bindings` | The FFI crate's public API changed. Commit what it generates with the change |
| `app` | On Windows, before `ui`. It publishes with Native AOT, as CI does |
| `ui [filter]` | On Windows, when the change shows in the app |

On a Mac or Linux, `build`, `test`, `core` and `bindings` work. The app itself and the grid, editor and terminal tests need Windows, so CI runs those.

## Reading a result

- `MSB3073 ... exited with code 101` is a Rust error. The real one is above it.
- `MSB3027` or `MSB3021` means TablePro or a test is still running. Close it.
- "Zero tests ran" means the filter matched nothing.
- `bindings` fails when the committed files were out of date. The new ones are now in the worktree, so commit them and run it again.
- Rust needs both targets once: `rustup target add x86_64-pc-windows-msvc aarch64-pc-windows-msvc`.

## UI tests

- They take over the mouse and keyboard, so leave the machine alone.
- Click and type through `AppSession`, which tries again when a runner drops the input. Give a shortcut a `landed` check. Drag with `PointerInput`.
- Read a row of a list that can refresh inside `AppSession.Holds`.
- Read a name that can be empty with `Properties.Name.ValueOrDefault`.
- Don't run `windows/ci/desktop.ps1` on your own machine. It changes system settings and is only for CI.
- `windows/docs/decisions/0004-app-shell.md` lists what else we've learned about the runners.

## When CI is red

- Look at the pictures first: `gh run download <run> -n windows-screenshots-x64` (or `-Arm64`). A failed wait saves `failure-<time>.png` there.
- When only one architecture fails, another window may have covered the app. Run it again once. If the same test fails again, it's the change.
- Compare timings only within one job. The runners have no GPU.
- A pull request from a fork waits for a maintainer to approve its run. Read the diff before you approve.

## Without a Windows machine

Push a branch named `tmp/windows-<slug>` with its own workflow, copied from `windows.yml` and set to run only on that branch. Upload what you need as artifacts, note the result and the run id in the decision that relies on it, then delete the branch.

## Research

- Whether an API exists is in the NuGet packages, at the versions in `windows/Directory.Packages.props`. The quickest check is to compile a call to it. The website describes newer versions than ours.
- How it should look and behave is in the [Windows design guidance](https://learn.microsoft.com/en-us/windows/apps/design/).
- How a control works inside is in [microsoft-ui-xaml](https://github.com/microsoft/microsoft-ui-xaml). Search its issues before you write a workaround.

## Screenshots

The UI tests take them with `AppSession.Screenshot(name)`, in light and dark. On Windows, `ui` prints the folder. Elsewhere, download them from CI. If no test shows your screen, add one that does.
