# Testing

How the Linux app is tested. The core's suites, the conformance and Docker tests are in [core/docs/testing.md](../../core/docs/testing.md).

## Unit tests

In-crate, in `#[cfg(test)] mod tests` next to the code they cover. Standard Rust idiom.

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_full_is_default() {
        let form = ConnectForm::new("postgres", tablepro_driver_postgres::PgDriver.capabilities());

        assert_eq!(form.tls.mode, TlsMode::VerifyFull);
    }
}
```

Run every test that needs no external service through meson, which sets the
environment each suite needs:

```bash
meson setup _build -Dprofile=development
dbus-run-session -- meson test -C _build --print-errorlogs
```

Four suites: `cargo` runs `cargo test` on the workspace without `tablepro-ffi` and `tablepro-bindgen`
(`workspace`), then the app's code that measures and places things again at `GDK_SCALE=2` (`app-scale-2`, picked
by libtest's name filter). It runs them with `GSK_RENDERER=cairo`, `GTK_A11Y=test`, `GDK_BACKEND=x11` and the
build tree's schema directory, which the app's tests need and the core's do not mind, under a `dbus-run-session`
of its own when one is installed, so its bus names and notifications never reach the desktop it runs on. It sets
`GNOTIFICATION_BACKEND=freedesktop`, since GLib picks the portal inside Flatpak and the notification test answers
with a freedesktop server on that bus. The fast job, the Flatpak builds and the packages all run it this way. A
hung test surfaces as the test's Meson timeout, one hour for `workspace` and ten minutes for `app-scale-2`, with
no test named; the runs take three to five minutes. `data` runs `desktop-file-validate` and `appstreamcli
validate`; the schema compiles with `--strict` as part of the build.
`packaging` runs the unit tests in `build-aux/tests` and checks that
`debian/copyright`, the RPM spec and the metainfo agree with `data/licenses`
and the version Meson builds. `po` runs `msgfmt --check` on each catalogue
in `po/LINGUAS`; gettext 0.26 and newer also check its `{name}`
placeholders. In a `-Dprofile=default` build, which the
packages run, the cargo suite builds with `--release` but without its
fat LTO, which would cost gigabytes and minutes per test binary.
Its tests run on one build, `cargo test --no-run` on the same packages,
which `meson test` makes before the first test starts, so a test's
timeout covers only its run. Every test selects the same packages, since
Cargo resolves features over the selected packages and a selection of
the app alone would build most crates again. The tests' profile still
builds every crate a second time; CI's package builds run the C and C++
compilers through ccache, so DuckDB's C++ is compiled once, while Launchpad
and COPR compile it twice.
`tablepro-ffi` is tested in the fast job alone, in a step of its own
(`linux/CONTRIBUTING.md`, Fast-job commands): its binaries link every engine, which filled a package builder's disk.
Tests that need Docker or a Secret Service are ignored. Without a display
(SSH, containers), prefix with xvfb the way the CI fast job does:

```bash
xvfb-run -a dbus-run-session -- meson test -C _build --print-errorlogs
```

For a single crate, `meson devenv -C _build cargo test -p <crate>` runs
Cargo on the same build tree. It does not set the cargo suite's variables,
so for the app pass them:

```bash
GSK_RENDERER=cairo GTK_A11Y=test GDK_BACKEND=x11 meson devenv -C _build cargo test -p tablepro
```

## Large-catalog case

`crates/app/src/ui/workspace/tests/large_catalog.rs` fills PostgreSQL with 100 schemas of 500 tables, the default schema among them, and MySQL with one database of 50,000. It puts the connection tree and a SQL editor on screen over a session the app's own connector opens:

- The tree lists every schema's tables under the open connection, read and indexed the way the workspace does, then its search takes `i`, `in` and an empty search with a schema of the catalog open.
- The editor's completion opens after `FROM `, narrows as `i` is typed, and opens again after a schema's dot.
- Each step has a time bound, from the action to its result on screen, and none may stall the main loop past 100 ms, which `StallProbe` (`crates/app/src/test_support/stall_probe.rs`) measures as the longest gap between runs of a high-priority timeout. The catalog may not raise the resident peak (`ResidentPeak`) past a memory bound. The bounds are constants at the top of the file.

The report gives each step's time, its stall and the CPU time the GTK thread spent on it: on a loaded machine the stall stretches and the CPU time does not, which tells a slow step from a busy machine. MySQL creates a table in milliseconds, so its fill takes minutes, and the `ci` profile gives these cases 15 minutes rather than five.

The cases are `#[gtk4::test]`s in the app's library, so they need a display. CI runs them in the `integration-app` job under `xvfb-run` with the cargo suite's environment, and the `ci` nextest profile prints their numbers for a passing run. Locally:

```bash
GSK_RENDERER=cairo GTK_A11Y=test GDK_BACKEND=x11 xvfb-run -a dbus-run-session -- \
  meson devenv -C _build cargo nextest run -p tablepro --lib --run-ignored only large_catalog
```

## The app against a local stack

A development build signs in to a local tablepro-cloud when Meson is given its addresses and the public key it signs entitlements with:

```bash
meson setup _build -Dprofile=development \
  -Ddev_account_url=http://account.localhost:5284 \
  -Ddev_api_url=http://api.localhost:5284/v2 \
  -Ddev_entitlement_keys="$(openssl pkey -in web/e2e/.stack/keys/entitlement -pubout -outform DER | tail -c 32 | base64 | tr '+/' '-_' | tr -d '=')"
```

The key comes from the tablepro-cloud checkout, with an OpenSSL that knows Ed25519. Portal links then open the local account pages. `meson setup` refuses these options outside the development profile, and a release build signs in to `account.tablepro.app` whatever it was built with ([ADR 0038](decisions/0038-account-page-and-license-ask.md)). An address without the other, or a key that does not parse, keeps the account from starting, which Preferences > Account says.

## Regression names

A test that guards a critical audit finding starts with the finding id, `f001_` to `f006_`. [regression-tests.md](regression-tests.md) has the commands that run them and lists every guard with its file, and `build-aux/tests/test_regression_names.py`, in the `packaging` suite, fails when the list and the code disagree.

## App / UI tests

GTK code is tested with `#[gtk4::test]`, which runs each test on a single GTK thread after `gtk::init`. Pure logic still belongs in `app::services` with plain unit tests.

Helpers live in `crates/app/src/test_support`, compiled only for tests:

- `drain_main_context()` runs pending main-loop sources. `wait_until(timeout, condition)` iterates the main loop until the condition holds or the timeout passes, so a missing signal fails the test instead of hanging it. `finish_on_main(timeout, future)` runs a future on the main context and gives it up at the timeout.
- `SignalLog::connect(object, signal, extract)` records emissions and disconnects when dropped.
- `OwnedWindow` holds a window a test presents, and on drop clears its focus, destroys it and drains the main context. GTK keeps every window, and whatever its widgets hold, until it is destroyed, and GTK 4.22 leaks a focused widget that is hidden and then unparented. The app's library tests are one process under `cargo test`, which package builds start with a limit of 1024 open files, so a leaked window's runtime and SQLite pool add up across tests. The fast job runs the suites under the same limit.
- `end_application(app)` ends an application a test registered the way `g_application_run` ends one: `shutdown`, then leaving the session bus. GtkApplication holds itself from startup until shutdown, so a registered application a test only drops leaks with every service it owns. `TestWindow` and the application tests' `TestApp` call it when dropped.
- `descendants`, `find_by_action_name` and `first_descendant_of_type` walk a widget tree.
- `MemorySettings` compiles the schema into a `TempDir` behind the memory backend, so a test never touches the developer's dconf database.
- `FakeSession` is a session over a fake connection; `FakeClocks` and `FakeProbe` stand in for the suspend clocks and the reachability check.
- `KeyInjector` presses real keys through XTEST, so a test meets every capture, class and bubble handler in the order GTK runs them. It needs an X11 display, which is why the cargo suite sets `GDK_BACKEND=x11`; `focus_only` first closes any window an earlier test left open. Such a test goes in a `real_keys` module, which nextest runs with no other test beside it, since a window another test presents takes the keyboard focus.
- `FocusThief` takes the focus from a test's window with a window of its own, as another application does, then hands it back without running the main loop, so the focus-in reaches the window before its next frame. It needs the same X11 display.
- `shortcut_keys` reads the keys a controller or a widget class binds, for the accelerator table's collision tests.
- `assert_labelled(widget)` checks that a screen reader can name a control:
  - an `adw::PreferencesRow` needs a non-empty title;
  - an `adw::EntryRow` or `adw::PasswordEntryRow` must keep its inner text field labelled by that title;
  - an `adw::ActionRow` with an activatable widget must keep that widget labelled;
  - any other widget, such as an icon-only button or a bare entry, needs an accessible label or a labelled-by relation.
- `unlabelled_icon_buttons(root)` lists the icon-only buttons under `root` that a screen reader reaches and cannot name, and `tooltips_with_keys(root)` the tooltips that spell out a key, which belongs on the accessible node. `ui::a11y::tests` walks every template in the GResource: an icon-only button the template does not label needs an id, and a label once its class is built, which is where `describe_icon_button` gives it one.

The cargo suite sets `GTK_A11Y=test`, so results never depend on an AT-SPI bus. With `GTK_A11Y=none`, GTK records no accessible properties and `assert_labelled` returns `TestBackendMissing` instead of a wrong verdict.

The suite's `app-scale-2` test runs the grid, ER diagram, editor view and window geometry tests again with `GDK_SCALE=2`, the scale a 200% display gives GDK, so a size worked out in device pixels rather than logical ones fails on CI and not only on a HiDPI screen. Fractional scales are left to the [display scale pass](#display-scales), since Xvfb has none.

Two harnesses build the app's real objects over fakes:

- `TestWindow` (`crates/app/src/ui/session_window/tests/mod.rs`) starts a `TableProApplication` with one window on the picker, a saved connection in its list and a `FakeConnector`. `TestWindow::connected` opens that connection and waits for its workspace. Each test registers an application id of its own, so it never meets another test, or a TablePro the developer has open, on the session bus. `test.hold` is the application's `CountingHold`.
- `workspace::test_workspace::Workspace` builds a `WorkspaceHandle` with one tab over a scripted connection, for the save and close prompt tests.

Both turn GTK animations off, so a dialog or a page change finishes before the next line runs.

### Background work and time

A `#[gtk4::test]` has no tokio runtime. `test_runtime()` builds an `AppRuntime` the test owns, and its `tasks()` go to the code under test. A `#[tokio::test]` gets the `Tasks` of its own runtime from `paused_tasks()`, and with `start_paused = true` tokio's clock stands still and jumps to the next timer whenever every task is waiting, so a test of a deadline, a backoff or a debounce runs in no time and never flakes on a slow runner. The session crate's tests use the same pattern for the health monitor, the catalog and the operation runner.

### Holds

`CountingHold` (`tablepro_session::runtime`) is the test `ProcessHold`: it counts live tokens. A test that work holds the process checks that `live()` is 1 while the work runs and 0 once it ends, and that the work's effect is in place before the count drops.

### Dialogs

- `workspace::answer(window, response)` clicks the button of the alert `window` shows, so the alert closes itself and emits its response in the order a user's click does. `workspace::visible_alert(window)` returns that alert.
- `test_support::respond(dialog, response)` clicks the button of a presented alert the test holds. Never emit `response` by name: that skips the close a click makes first, so a `closed` handler sees the signals in an order no user can produce.
- `ui::name_prompt::tests::ShownPrompt` finds the name prompt a window shows, to type in, submit or cancel.

A test that a step logs no GLib critical turns criticals fatal around that step and restores the old mask after:

```rust
let previous = glib::log_set_always_fatal(glib::LogLevels::LEVEL_CRITICAL);
let answered = crate::workspace::answer(&test.window, "reset");
crate::test_support::drain_main_context();
glib::log_set_always_fatal(previous);
```

A critical then aborts the process with the message, for example libadwaita's "Trying to close AdwAlertDialog ... that's not presented". cargo-nextest runs each test in a process of its own, so it reports that one test as failed. `cargo test`, which the Meson `cargo` suite runs, has every test of the `tablepro` library in one process: the abort ends the whole binary and the tests after it never run.

### Fakes

`tablepro-test-support` holds the driver contract's fakes, which every crate's tests share: `FakeDriver`, `FakeConnection` scripted through `ConnectionScript`, `FakeEditorSession` with `FakeRun`, `FakeSecretVault`, `FakePrompter` and `FaultTransport`. A `FakeReply` answers at once, after a delay unless the deadline or cancel comes first, late whatever the caller asked, once the test releases it, only once stopped, or never. `CallCounters` counts the calls a connection received after it was handed over. `tablepro_session::fakes` adds `FakeConnector` and `FakeCredentialSource` behind the session crate's `fakes` feature, which only the app's dev-dependencies turn on.

### Application tests

The tests in `crates/app/tests` that start TablePro run without the test harness (`harness = false` in `crates/app/Cargo.toml`): GTK allows one application per process, on its main thread. Each binary has its own `main` and runs TablePro in child processes. The ones that talk to it over D-Bus give it a private session bus through `gio::TestDBus`, so a TablePro the developer has open never answers.

| Test | What it checks |
|---|---|
| `application_uniqueness` | a second plain launch activates the running instance and exits without opening a window, and `--new-window` opens one there |
| `application_lifecycle` | Quit waits for a session's close within the close timeout and gives up on a close that hangs, a cancelled close keeps the app running, and an editor session's close holds the process |
| `application_session_restore` | the windows open at quit open again at the next launch, and a window closed first does not |
| `kill_during_save` | TablePro killed with SIGKILL halfway through a grid save to a SQLite file leaves none of that save in the file and no lock on it. The next launch restores the session, and its history, settings and saved tabs read back with nothing moved aside |
| `open_files` | a file handed over D-Bus opens a window on it, the same file brings that window forward, and another file opens a second window |
| `accessibility` | every control a screen reader reaches has a name, on the picker, connecting, connect failed and workspace pages and in the connect and preferences dialogs |
| `startup`, `i18n_catalog`, `logging` | the command-line options, a missing schema, the translation catalogue and the log setup |

They need a display and a session bus, so run them the way CI does:

```bash
xvfb-run -a dbus-run-session -- meson test -C _build --suite cargo --print-errorlogs
```

or one at a time, `xvfb-run -a dbus-run-session -- meson devenv -C _build cargo test -p tablepro --test application_lifecycle`. `startup` needs the build Meson configures, so it fails under plain Cargo. cargo-nextest asks each test binary to list its tests, which a harness-free binary does not do, so run these with `cargo test`.

`accessibility` runs in the test binary's own process instead. Each of its six scenarios starts a TablePro there under an application id of its own, one after another, on the main context. It needs `GTK_A11Y=test`; pass scenario names after `--` to run only those. It leaves to libadwaita the parts libadwaita builds and names with a tooltip alone: a tab's close button, a password row's peek button and the preferences dialog's search button.

Policy:

- Pure logic: extract to `app::services::<thing>` and write plain unit tests.
- Widgets the app builds: a `#[gtk4::test]` that constructs the widget, drives it through its actions or signals, checks the result, and runs `assert_labelled` on the controls a user reaches.
- A flow across windows or launches: an application test.
- UI changes still carry before and after screenshots in the PR description.

## Scripts, the editor and structure review

### The editor

Editor tests run on a `FakeEditorSession` scripted with `Replies<FakeRun>`, never a server:

- `FakeRun::completed` streams the events it is given, `failed` ends in a statement the server refused, `session_error` fails the session itself (`EditorSessionBusy`, a lost connection), and `until_stopped` ends only at a cancel or the deadline. `taking` adds a delay, and `leaving` sets the `TransactionState` the run leaves.
- `Replies::when_sql_contains` ties an answer to a statement, so a test can fail the third of five.
- `texts` returns what each run was sent, so a test asserts the split itself, such as `GO 2` sending its batch twice. `stopped_runs` counts the runs a cancel or a timeout ended, and `close_count` the closes.
- The fake keeps the session's rules: a run while another runs gets `EditorSessionBusy`, and a lost session stays lost.

The tests in `crates/app/src/ui/editor/script_runner.rs` drive `run_batches` under tokio and fold its events into a `RunLog`. The widget tests in `crates/app/src/ui/editor/tests.rs` build a `SqlEditor` over a `Session` whose `ConnectionScript` hands out the fake from `open_editor_session`, run it, wait until `is_running` is false, then check the results list, the transaction label, the history and what was sent.

### Structure review

`crates/app/src/workspace/tests/structure_review.rs` saves a structure tab through `WorkspaceHandle::save` on the `workspace::test_workspace::Workspace` harness and answers the review with `workspace::answer`. A dropped column shows the review with its SQL, Cancel sends nothing, Apply runs one write batch, an additive save on an engine that applies DDL in one transaction starts without a review, a draft changed during the review is not saved, and a second save during the review opens no second one. The close guard's own tests check that its Save reviews too, and that a declined review keeps the window open with no alert and starts none of the saves after it.

## Manual passes

What a person checks on a desktop because no suite can, each with the date it last ran, where, and what it found. A problem a pass finds is fixed or filed, and the pass runs again when what it covers changes.

### Display scales

The app at 100, 125, 150, 175 and 200% on GNOME Wayland, at 200% on X11, on two monitors at different scales with the window moved from one to the other while a table, an editor and an ER diagram tab are open, on KDE Plasma Wayland at 125 and 150% with the Adwaita style, and at 150% with Large Text. At each scale: grid text, row height, header, pager and saved column widths; the focused cell ring, the selection, the row number column with its pending icons, and the marks on changed and deleted values; the SQL editor's text, gutter and completion list; the sidebar, the connect dialog, Preferences, the save alert, the main menu and About; the app icon and the three symbolic icons in `data/resources/icons`.

#### 2026-10-24

Ran in the `tablepro-linux-dev:26.04` container on an Apple silicon Mac, without a GPU: Mesa's llvmpipe drew everything in software. GTK 4.22.4, libadwaita 1.9.1, GtkSourceView 5.18.0, Adwaita Sans 11 and DejaVu Sans Mono 11, since Ubuntu ships no Adwaita Mono.

| Configuration | How | Result |
|---|---|---|
| GNOME Wayland 100, 125, 150, 175, 200% | GNOME Shell 50.1 `--headless` with one virtual monitor, 2560×1600 (2880×1800 at 150%, 2800×1750 at 175%, where Mutter offers those scales), the scale set through Mutter's `DisplayConfig` | Drawn at the monitor's scale, never stretched. Grid text, rows, header, pager, tints and the 2 px focus ring hold at every scale; the saved widths of `status` (72) and `note` (96) show the same text at each. Dialogs, alerts and menus lay out as at 100%. The problems below |
| X11 200% | Xvfb, with xsettingsd handing GTK `Gdk/WindowScalingFactor 2` as GNOME's settings daemon does on X11; GNOME 50 has no X11 session | As Wayland at 200% |
| Two monitors | 1920×1080 at 100% and 2560×1600 at 200%; the window, with a table, an editor and an ER diagram tab, moved to the second and back | Each move redraws at the new monitor's scale; layout, column widths and the diagram's cards are the same on both |
| KDE Plasma Wayland 125, 150% | KWin 6.6.6 `kwin_wayland --scale`, nested in Xvfb since its virtual backend takes no screenshots, without the Plasma shell; GTK draws its own header bar and the Adwaita style | As GNOME at the same scale: the grid, tints and focus ring, the editor and its completion list, the dialogs, the main menu and the ER diagram lay out the same |
| 150% with Large Text | GNOME at 150% with `text-scaling-factor` 1.25, read through the settings portal | Text a quarter larger and rows taller with it, nothing clipped; the connect dialog's title shortens to "Connect to PostgreS…" beside Test and Connect, as a header bar does |

Problems it found, each fixed with it:

- The app never called `gtk_source_init`, so GtkSourceView's stylesheet was missing: the completion list had no background and no gap between a name and its type, and with its rows hidden it asked for no width. GDK refuses such a popup, so once a word had no match the list never came back, at any scale and on X11 too. The application's startup now calls `sourceview5::init`.
- `table-relation-symbolic` (Show ER Diagram) drew its rows on half pixels and `statement-pending-symbolic` (Not Run) had a 1.5 px ring and round dots, so both were soft at 100%; both are redrawn on the 16 px grid.
- A new editor tab opened from the header button, the sidebar or Ctrl+T with the focus outside the tabs left the keyboard focus where it was, so typed SQL went to the sidebar.

Left for a machine with a GPU and a HiDPI screen: the GL and Vulkan renderers on a real driver, text on a physical panel, a touchpad's scrolling and zoom, and an X11 desktop that composites.

## CI

`.github/workflows/build-linux.yml` builds and tests the app, `.github/workflows/linux-packages.yml` builds, installs and starts the .deb and the .rpm, and installs and updates the Flatpak from a test repository, `.github/workflows/linux-zig-packages.yml` builds and tests the `zig0.17` packages, then the .deb and the .rpm against them, and `.github/workflows/release-linux.yml` publishes a `linux-v*` tag. Each workflow's `on:` and each job's `if:` say when it runs; its steps say what it runs. To run the same checks locally: the [fast-job commands](../CONTRIBUTING.md#fast-job-commands) and `build-aux/packaging/build-packages.sh`.

`.github/workflows/core.yml` builds the core crates for Windows x64 and Arm64 and macOS, runs the unit tests of `tablepro-core` and the SQL Server driver there, with the driver's `kerberos` feature on macOS, where it links the system's GSS framework, and runs the SSPI login tests ([core/docs/testing.md](../../core/docs/testing.md#ignore-reasons)).

`.github/workflows/ci.yml` calls `build-linux.yml` for a pull request and a push to `main`, never on a `release/**` line: the baseline, which is the fast job, the default server releases, the x86_64 Flatpak Devel build with its tests, translations and supply chain. A change to a dependency, the toolchain or a manifest adds the minimum Rust version, the aarch64 Flatpak and the advisory database. A change to what the packages declare or how they build also calls `linux-packages.yml`, x86_64 only, and a change to the Zig packages or what builds with them `linux-zig-packages.yml`, x86_64 only. A change to Markdown alone, other than `CHANGELOG.md` and `docs/regression-tests.md`, runs only the Documentation links job. `.github/workflows/nightly.yml` runs the rest every night: every other server release, the minimum Rust version, both Flatpak architectures, paths with spaces, the advisory database, and the packages with the Flatpak repository, with arm64 and then `linux-zig-packages.yml` on Sundays. The required check is `CI` (`.claude/rules/ci.md`).
