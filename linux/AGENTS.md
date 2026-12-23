# TablePro for Linux

The Linux app is Rust with GTK 4 and libadwaita, built with Meson and Cargo, on the shared core in `core/`. It needs GNOME 50.

Use the widget GTK or libadwaita already has, the way the [GNOME guidelines](https://developer.gnome.org/hig/) describe it, before you draw your own. How screens are built: `.claude/rules/design-linux.md`.

## Where things are

- `crates/app`: the app, its windows and views. `crates/platform`: settings, passwords and folders on Linux.
- `../core/crates`: everything without a window, drivers included. See `core/AGENTS.md`.
- `data/`: the desktop files, settings schema, icons and metainfo. `po/`: translations.
- `build-aux/`: Flatpak, .deb, .rpm and their tests.
- `ARCHITECTURE.md` explains how it fits together, and `docs/` has testing, storage and state. Read the one for your area.

A driver is one crate, linked into the app when it's built. If you reverse a decision in `docs/decisions/`, add a new record that replaces it.

## Commands

From the top of the repository:

```bash
.claude/skills/fix-issue/scripts/verify.sh --platform linux setup    # once per worktree
.claude/skills/fix-issue/scripts/verify.sh --platform linux build
.claude/skills/fix-issue/scripts/verify.sh --platform linux test <package> [filter]
.claude/skills/fix-issue/scripts/verify.sh --platform linux lint
```

All the steps, and what a failure means: `.claude/skills/fix-issue/references/linux.md`. By hand, run `cargo` inside `meson devenv -C _build` from `linux/`, so it uses the same build. `CONTRIBUTING.md` has the details.

## Code

- rustfmt and clippy decide the style. An `#[ignore]` or `#[expect]` gives its reason.
- Return a real error instead of `unwrap` or `expect`. Errors between crates are `thiserror` enums: `core/docs/error-handling.md`.
- Log with `tracing`.

## Every change

These come on top of the list in the root `AGENTS.md`.

- **Tests.** Logic gets a unit test, a view gets a `#[gtk4::test]`, and a driver gets a test against the real database, marked `requires docker`. We don't use mocks. See `docs/testing.md`.
- **Changelog** fragments go in `linux/changelog.d/`.
- **Strings** go through `crate::i18n`. When you add or remove a file under `crates/app/src` or `data/resources`, regenerate `po/POTFILES.in`: `po/README.md`.
- **Scope** is `linux`, or `linux-<area>` such as `linux-grid`.
