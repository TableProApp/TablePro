# TablePro for macOS and iOS

The Mac app is AppKit and SwiftUI, in Swift 6, for macOS 13 and later. `TableProMobile/` is the iPhone and iPad app. Paths here start from `apple/`, except `.claude/` and `.github/`.

Build with what AppKit, SwiftUI and the system offer, used the way Apple documents it, in the look of the newest macOS the app runs on. How views are built: `.claude/rules/design.md`, and `.claude/rules/design-ios.md` for iPhone and iPad.

## Where things are

- `TablePro/`: the Mac app.
- `Plugins/`: drivers and import and export formats, and `TableProPluginKit`, which they're built on. Edit PluginKit here. `TableProCore` only links to it.
- `Packages/`: `TableProCore` is shared with iOS, and `TableProMacCore`, `TableProEditor` and `TableProGrammars` are for the Mac. `TableProFFI` is the Rust core. If you rename a `TableProCore` target, change it in `.oss-scanner/swift/Package.swift` too.
- `Native/`: the Rust and Go bridges. `Libs/`: downloaded libraries, not in git.
- `docs/storage.md`: where the apps keep every piece of data.
- XcodeGen writes both `.xcodeproj` files from `project.yml`. Don't edit them by hand. Your signing settings go in `Configs/Secrets.xcconfig`.

## Where a feature belongs

| What | Where |
| --- | --- |
| Something developers use every week | The app |
| UI for one engine | The app, shown only when the driver supports it |
| A database driver, or anything with a heavy library | A plugin from the registry |
| An engine that runs on the Rust core | An adapter in `TablePro/Core/<Engine>Engine`, with no SQL in it (`core/docs/decisions/0154-the-apple-apps-run-oracle-on-the-core.md`) |
| Any other advanced tool | A module, off by default. Compare & Sync is on, because Pro sells it |

A module that's off leaves nothing behind: no menu item, shortcut, Settings page, background work, Keychain read or network call. A link or script that asks for it gets an error saying where to turn it on. Test that. Don't put any other code for one engine in `TablePro/`.

## Commands

From the top of the repository:

```bash
apple/scripts/download-libs.sh                   # first time, and when the libraries change
apple/scripts/build-core.sh arm64 ios-simulator  # first time. verify.sh rebuilds it when it's old
apple/scripts/generate-project.sh                # after project.yml changes, or a file is added, moved or deleted
.claude/skills/fix-issue/scripts/verify.sh build
.claude/skills/fix-issue/scripts/verify.sh test <Suite>...
.claude/skills/fix-issue/scripts/verify.sh lint <file.swift>...
```

All the steps, and what a failure means: `.claude/skills/fix-issue/references/apple.md`. Setup and plain `xcodebuild` commands: `CONTRIBUTING.md`. Releases: `RELEASING.md`.

Don't pass `SWIFT_VERSION=`, or turn on parallel testing or retries. Don't run `swiftlint --fix`.

## Rules for the whole app

- **`main.swift` starts the app, and `MainMenuBuilder` builds the menus.** A SwiftUI `App` would replace them.
- **Refreshing never clears what's on screen.** Fetch first, then swap. Show a spinner only when there's nothing yet, and keep the old data if it fails.
- **Both apps ignore SIGPIPE at launch**, so a write to a closed connection fails with `EPIPE`. Write to a pipe with `write(contentsOf:)`: `FileHandle.write(_:)` raises an exception that ends the app. Plugin tests run without the app, so their fake servers ignore the signal too.
- **`Task.cancel()` doesn't stop a C call.** Use `runCancellableBlocking`, and check `ConnectionAttemptRegistry` before you use a driver that arrives late.
- **Stores, preferences and the Keychain go through `AppStorageEnvironment.shared`**, and names AppKit saves by go through `SplitViewAutosaveName.current(_:)`. Otherwise tests write into real data.
- **Don't add test-only code to the app.** Pass the dependency in.
- **Mac files the iOS app also compiles** need explicit isolation on every top-level type, usually `nonisolated`. The iOS build tells you.
- **Nothing in the Mac app may depend on the `TableProPluginKit` package**: `.claude/rules/plugin-system.md`.
- **A `switch` over `DatabaseType` keeps a `default`.** Plugins add their own types.
- **Don't write `ForEach($items)` over an `@Observable` list that can shrink.** It crashes. Use `ForEach(items)` with a binding you make yourself.
- **Use `onValueChange(of:)` when the action reads a value the view was given.** The one-parameter `onChange(of:)`, all macOS 13 has, still sees the value from before the change.
- **Log with `Logger(subsystem: "com.TablePro", category: ...)`**, not `print()`.

## Every change

These come on top of the list in the root `AGENTS.md`.

- **Tests** go in the target that owns the code: `.claude/rules/tests.md`.
- **Strings** outside SwiftUI use `String(localized:)`, with values added through `String(format:)`, not interpolation. After a build, run `python3 scripts/localization.py extracted --add` from `apple/`, and `plugins --add` for a string in a plugin or package. Add `--target ios` for the iOS app. Don't edit a `.xcstrings` file by hand.
- **Lint** each Swift file you changed.
