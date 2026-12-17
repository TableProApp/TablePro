# 0053: The Flatpak may start the terminal's programs on the host

- **Status**: Accepted; amends 0008; the first host start amended by 0054
- **Date**: 2026-12-14

## Context

A terminal in the sandbox runs the runtime's shell, which has none of the user's tools or rc files. The terminal starts its shell or a connection's client on the host instead, through the session helper's `HostCommand` ([core 0134](../../../core/docs/decisions/0134-a-flatpak-terminal-starts-its-program-on-the-host.md)), which the sandbox reaches only with the `org.freedesktop.Flatpak` talk-name. No portal starts a program on the host.

## Decision

- Both manifests grant `--talk-name=org.freedesktop.Flatpak`. `lint-exceptions.json` lists `finish-args-flatpak-spawn-access` for both ids.
- Without the grant, as after `flatpak override --user --no-talk-name=org.freedesktop.Flatpak app.tablepro.TablePro`, a terminal tab says it has no access to the host and names the override that restores it, and starts nothing.
- The Flatpak builds libghostty-vt as a module from the tarballs and the Zig `ghostty-vt.lock` pins, with no network, and the app links it through `GHOSTTY_VT_LIB_DIR=/app`.

## Rationale

- The grant is the only documented way for a Flatpak to start a program on the host, as GNOME's own terminal and IDE do.
- The terminal is off until the user turns it on, so the grant does nothing until then.

## Consequences

- With the grant the app can run any command on the host as the user, so the sandbox is not a boundary for that user. Flathub reviews this grant, and the Flathub submission (0018) asks for it.
- The Flatpak grows by about 2.5 MB, and each architecture's build takes about 3 to 5 minutes more on a cache miss.

## Alternatives considered

- **A terminal inside the sandbox.** It would find no client and read no rc file.
