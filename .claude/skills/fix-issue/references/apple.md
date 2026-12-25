# macOS and iOS

The code is in `apple/`. Read `apple/AGENTS.md` first. The oldest systems we support are macOS 13 and iOS 18, so a newer API needs `if #available` and a fallback.

## Steps

`verify.sh` uses these on a Mac without `--platform`.

| Step | When |
| --- | --- |
| `generate` | A new worktree, a new, moved or deleted file, a `project.yml` change, or after a merge from `main` |
| `build` | Always |
| `test <Suite>...` | Always, with the suites that cover what you changed. With no name it runs the Unit plan |
| `lint <file>...` | Every changed Swift file |
| `plugins` | Anything under `apple/Plugins/` changed |
| `abi [base]` | PluginKit changed |
| `package <Package> [regex]` | You want all of a package's tests |
| `ios <Suite>...` | The iOS app or a file it compiles changed |
| `uitest [Test...]` | A user flow changed |
| `l10n` | A string changed. It prints the command that adds what's missing |
| `docs <docs-worktree>` | The docs changed |

`build-core.sh` runs by itself when the Rust core is missing or out of date. The first time takes several minutes.

A suite is named by its Swift type, not its file or its display name, and a nested one is `Outer/Inner`. In zsh, `$SUITES` with several names is one argument, so write them out.

## Reading a result

Logs are in `<tree>/.analysis/<branch>/logs/`, and `verify.sh parse <log>` prints a result again.

| You see | Do this |
| --- | --- |
| `cannot find 'X' in scope` for new code | Run `generate` |
| The same for a C symbol, or undefined symbols | `apple/Libs/` is old. Run `apple/scripts/download-libs.sh` |
| A missing member on a new file | Import `Combine` or `TableProPluginKit`. This one's real |
| A link error on an old symbol, or a crash in an outlined destroy | Delete that module's `.swiftmodule` and `.o` from DerivedData, then build again |
| "The test runner hung before establishing connection" twice | Once no `xcodebuild` is running, `kill -9 $(pgrep testmanagerd)` |
| "Timed out while enabling automation mode" | Only the user can fix this: they answer the prompt, or run `sudo automationmodetool enable-automationmode-without-authentication` once. CI can run the UI tests instead |
| SwiftLint finds nothing | The file may be outside `included:`. Pass files, not folders |
| Everything fails at 0.000 seconds | One test crashed the run. See `.claude/rules/tests.md` |

Errors in the editor from SourceKit don't count. Only a build does.

## When CI is red

- `gh api repos/TableProApp/TablePro/check-runs/<job-id>/annotations` shows compiler errors, even while the job runs. The log can hide them behind "exit code 65".
- A failed job keeps its results for 7 days: `gh run download <run> -n macos-tests-<attempt>` or `ios-tests-<attempt>`. Read them with `xcrun xcresulttool get test-results tests --path <file>`.
- For a UI test, export the attachments with `xcrun xcresulttool export attachments`. They have the recording and the element tree.
- An error only CI shows is real. Compare your Xcode with `.github/actions/setup-xcode/action.yml`.
- "Simulator runtime is not available" before any test ran is the runner. Run the job again.

## Research

- Whether an API exists, and since when, is in the SDK: `$(xcrun --sdk macosx --show-sdk-path)/System/Library/Frameworks/<Framework>.framework/Modules/<Framework>.swiftmodule/arm64e-apple-macos.swiftinterface`.
- How it should look and behave is in the [Human Interface Guidelines](https://developer.apple.com/design/human-interface-guidelines).
- For a driver, read the vendored header in `apple/Plugins/*/C*/include/` and test against the library in `apple/Libs/`.

## Screenshots

Start a Debug build with `TABLEPRO_UI_TEST_SANDBOX` set to an empty folder, so no real connection shows. To load a registry plugin you built, also set `TABLEPRO_ALLOW_UNSIGNED_PLUGINS=1`, or the app installs the published one in its place.

## Before you open the pull request

- Commit only your own keys in a string catalog.
- A fix for a bug in the current beta or stable gets the label `backport release/<X.Y>`.
- Keep a useful probe in `apple/scripts/probes/`.
