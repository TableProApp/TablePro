# Linux

The app is in `linux/` and the shared core in `core/`, in one Cargo workspace. Read `linux/AGENTS.md`, and `core/AGENTS.md` when you change the core. The app needs GNOME 50, and the bindings won't build a call to anything newer.

## Steps

Pass `--platform linux` when you're not on Linux.

| Step | When |
| --- | --- |
| `setup` | A new worktree, after a merge from `main`, or when `meson.build`, `meson.options` or `data/` changed |
| `build` | Always |
| `test <package> [filter]` | Always, for each crate you changed. With no name it runs everything, which you want before the pull request |
| `lint` | Always |
| `data` | A desktop entry, the settings schema, the metainfo or an icon changed |
| `l10n` | A string, or a file with strings, changed |
| `docker <package>` | A driver, SSH or what they connect through changed |
| `secrets` | Password storage in `tablepro-linux-platform` changed |
| `dist` | The install rules or the source archive changed. Commit first |

## Reading a result

- The first build downloads every crate and takes about 20 GB.
- A filter that matches nothing still passes in Cargo, so check the count. `startup`, `logging` and `i18n_catalog` ignore the filter.
- Settings errors at start mean the schema is old. Run `build`.
- "Failed to initialize GTK" means there's no display. Install `xvfb-run`.
- Run the password tests only through `secrets`, which uses a temporary keyring. With `--ignored` on your own session they'd write to the real one.
- SQL Server has no Arm image, so those tests need x86 emulation or CI.
- `verify.sh` doesn't build the Flatpak or the packages. CI does.

## Research

- Whether an API exists, and since when, is in `/usr/share/gir-1.0/`. The websites describe newer versions than ours.
- How it should look and behave is in the [GNOME guidelines](https://developer.gnome.org/hig/).
- Crate sources are in `linux/_build/cargo-home/registry/src/` after a build. Check `linux/docs/decisions/` before you go against an earlier choice.

## Screenshots

From `linux/`, run `meson devenv -C _build ./crates/app/tablepro`. A development build keeps its own data. Set `XDG_DATA_HOME` and `XDG_CONFIG_HOME` to an empty folder if connections could show. Capture with the screenshot portal, crop to the window, and switch looks with `ADW_DEBUG_COLOR_SCHEME=prefer-dark` or `prefer-light`.
