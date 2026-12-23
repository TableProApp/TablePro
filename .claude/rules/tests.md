---
paths:
  - "apple/TableProTests/**/*"
  - "apple/TableProUITests/**/*"
  - "apple/Plugins/*Tests/**/*"
  - "apple/Packages/*/Tests/**/*"
  - "apple/TableProMobile/TableProMobileTests/**/*"
  - "apple/TestPlans/**/*"
  - "apple/scripts/ci/check-test-plans.py"
  - "apple/scripts/clean-test-residue.sh"
---

# Tests on the Mac and iOS

Run them with `verify.sh` (`apple/AGENTS.md`, Commands). UI flows: `.claude/rules/ui-tests.md`.

## Where a test goes

Take the first row that fits. A target without the app is faster and steadier than `TableProTests`.

| Code | Target | Runs in |
| --- | --- | --- |
| A TableProCore module, or logic a plugin shares with iOS | that module's `<Module>Tests` | `swift test` |
| Oracle wire logic | `TableProOracleCoreTests` | `swift test` |
| A TableProMacCore module, the editor, the grammars | that package's `<Module>Tests` | Unit plan |
| A bundled driver, or an import or export format | `<Engine>DriverTests`, `FormatPluginTests` | Unit plan |
| App code that needs the app running | `TableProTests` | Unit plan |
| The iOS app | `TableProMobileTests` | `verify.sh ios` |
| A whole user flow | `TableProUITests` | UI plan |

A registry-only driver has no test target. A check that needs a live server is a script in `apple/scripts/probes/`.

## Writing one

- Write new tests in Swift Testing. UI tests stay in XCTest. Add `@Suite` only to carry a trait, since each one slows the build.
- Wait for the event, or poll with `waitUntil`. Don't sleep for a fixed time.
- Look in `TableProTestSupport`, `TableProMCPTestSupport` and `apple/TableProTests/Helpers/` before you write a helper.
- Suites run at the same time, and `.serialized` orders only the cases of one. A suite that swaps a global value goes inside `GlobalStateSuites`.
- Import `TableProPluginKit` when a hosted test names one of its enum cases.
- Mark a known failure in code with its issue link (`withKnownIssue`, `.disabled` with `.bug`), not in the plan.

## Running

- The Unit plan runs serially and never retries. Don't turn on parallel testing: it starves the main thread and kills the run. iOS runs with `-parallel-testing-enabled NO` too.
- To chase a flaky test, use `test-without-building` with `-test-iterations 10 -run-tests-until-failure`.
- Build for testing with the whole scheme. Building only the UI plan links TableProMCP twice, and then errors stop matching their own type.
- The tests get no shell environment. Put a variable in the plan or call `setenv`.

## Adding a target

- Xcode test targets go in `apple/project.yml`. A plugin's uses the `PluginTests` template and the plugin's linkage template. Name the folder after the target.
- Add it to its plan by the id from the generated project, with `"parallelizable": false`. A package target takes no such key. `check-test-plans.py` checks this.
- A target that depends on the `TableProPluginKit` package stays out of the plans, or the app builds against the wrong PluginKit.
- `TableProTests` doesn't link what the app already links. It would get a second copy of the module.

## The test app

- `TABLEPRO_UI_TEST_SANDBOX` moves every store, preference and Keychain item into a folder. Managed policy, languages, Sparkle and AppKit's own settings stay outside it.
- The app loads no plugins under a unit test, so test plugin code in the plugin's own bundle.
- `apple/scripts/clean-test-residue.sh` lists leftovers from old runs. Give the user the command. Don't run it with `--apply` for them.

## What goes wrong

- One crash fails every later test at 0.000 seconds. Look in `~/Library/Logs/DiagnosticReports`.
- Closing an `NSWindow` you created crashes the run. Set `isReleasedWhenClosed = false`.
- A test that reaches the real `ExecutionGate` waits forever on an alert. Pass `AlwaysAllowGate` or `AlwaysDenyGate`.
- `NSPasteboard.general` fails without a screen. Use `.recordingClipboard`.
- A `ConnectionSession` you create starts `.disconnected`.
- CI screens are 1x and yours is 2x. Allow `1 / window.backingScaleFactor` when you compare positions.
- `cacheDisplay` doesn't draw a table the way the screen does. Draw the grid into a bitmap instead.
- In `#expect`, write `allSatisfy { $0.flag }`, not `allSatisfy(\.flag)`. The key path doesn't compile, and then no test in the target runs.
