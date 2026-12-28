# TablePro for Android

The Android app is Kotlin with Compose and Material 3, on the shared core in `core/`. It runs on Android 9 and later, on 64-bit phones, tablets, foldables and laptops.

Use the Material component and the platform's own way of doing things. Only the data grid and what is drawn around the SQL editor are our own, because Compose has nothing that fits. How screens are built: `.claude/rules/design-android.md`.

Drivers, sessions, results and errors belong in the core. This folder only shows them. If the core can't do something you need, add it there, with a Rust test.

## Where things are

| Module | What's in it |
| --- | --- |
| `:app` | Activities, screens, theme, services, all words |
| `:model` | View models and their state. No Compose UI, no `Context` |
| `:interop` | How the app calls the core |
| `:ffi` | The core's libraries and the generated bindings. Nothing by hand |
| `:benchmark` | Measures scrolling and typing on a phone and writes the baseline profile. Not part of the app |
| `build-logic` | The build rules the modules share, and the tasks that run Cargo |

Why it is split like this: `docs/decisions/0002-modules.md`. If you reverse a decision in `docs/decisions/`, add a new record that replaces it. `ci/` has the scripts CI and `verify.sh` share.

## Rules

- **An object of the core stays in `:interop`**, and so does a record with a secret. The `lint` step checks it.
- **Call the core through the wrapper in `:interop`**, never from the main thread. It handles cancelling.
- **Close every object you open.** The garbage collector does it too late.
- **A screen has one immutable state**, a `StateFlow` in its view model. A view model gives codes and arguments, and `:app` picks the words.
- **Look in `common/` of `:app` before you write a control.** It has the bars, dialogs, notices, menus and sheets that screens share, and `ErrorWords.kt`, the only place a code becomes words.
- **Don't keep a second copy** of what the core stores. DataStore is for settings of this one device.
- **Never run a statement again by yourself**, after a reconnect or a restart. It may be a write.
- **A session belongs to `SessionStore`**, not to a screen: `docs/decisions/0004-sessions-and-process-lifetime.md`.

## Commands

From the top of the repository:

```bash
.claude/skills/fix-issue/scripts/verify.sh --platform android build
.claude/skills/fix-issue/scripts/verify.sh --platform android test [module] [filter]
.claude/skills/fix-issue/scripts/verify.sh --platform android lint
```

All the steps, and what a failure means: `.claude/skills/fix-issue/references/android.md`. Setup, and running Gradle by hand: [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Every change

These come on top of the list in the root `AGENTS.md`.

- **Tests** go in the lowest module that fits and run on the computer, with the real core and a real SQLite file. Use an emulator only for what a computer can't show. `SqliteFlowTest` goes through the whole app on one. We don't use mocks.
- **Changelog** fragments go in `android/changelog.d/`.
- **Strings** are in `app/src/main/res/values/`. Use whole sentences, and a count always uses `<plurals>`.
- **Style** comes from ktlint, and a warning fails the build. A comment is one `//` line that says why.
- **Scope** is `android`, or `android-<area>`.
