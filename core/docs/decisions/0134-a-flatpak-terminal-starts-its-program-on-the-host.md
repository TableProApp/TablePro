# 0134: A Flatpak terminal starts its program on the host

- **Status**: Accepted; amends 0131 and 0132
- **Date**: 2026-12-14

## Context

The Linux app's Flatpak runs in a sandbox whose `/usr` is the GNOME runtime. A terminal there would run the runtime's shell, with no `psql`, no `mysql` and none of the user's rc files. [0131](0131-tools-are-found-through-the-login-shell-environment.md) read the host's login shell through `flatpak-spawn` once the `org.freedesktop.Flatpak` talk-name was granted, then looked tools up in the sandbox, where the host's PATH names files that are not there.

The research probe (P4) ran three ways to put a PTY on the host: `flatpak-spawn --host` with the PTY on fds 0 to 2, `--forward-fd`, and a host agent that sends the master back. The first, called over D-Bus directly, passed job control, Ctrl+C, Ctrl+Z, SIGWINCH and `/dev/tty`, and the agent needs a second binary for the host's libc.

## Decision

- **The PTY stays in the sandbox; its program runs on the host.** `tablepro_process::pty::spawn` sends a host `Program` to `HostCommand` on `org.freedesktop.Flatpak.Development`, with three dups of the slave as fds 0, 1 and 2 (the session helper moves each one and closes it), `CLEAR_ENV` and `WATCH_BUS`. The helper makes the slave the controlling terminal; the sandbox never calls `TIOCSCTTY`. A login shell's `-bash` argv[0] becomes the option `-l`, since HostCommand runs argv[0] as both the file and its name.
- **Exit and close.** The exit comes from `HostCommandExited`, as a wait status. A close sends `HostCommandSignal` SIGHUP and SIGCONT to the group, waits the 2 s grace, then SIGKILL, as the local close does. `ServiceUnknown`, `NameHasNoOwner` and `AccessDenied` are `PtyError::HostUnavailable`.
- **One connection.** `flatpak::HostLink` holds one session bus connection on a thread with its own tokio runtime, through ashpd 0.13's `flatpak::Development`. It subscribes to the exit signal before the first spawn, so no exit can arrive unheard. A refusal at start is kept for the process: Flatpak applies a talk-name granted later only to a new instance.
- **A host `Program` comes only from the host.** `Program::host` is the crate's own; `flatpak::host_shell` (`getent passwd` on the host) and `flatpak::locate_on_host` (one fixed `command -v` script, each name an argument checked against `[A-Za-z0-9._+-]`) make one. `command` gives a host program an empty path, so the sandbox's file of the same name never runs in its place. `check-rust-process-launches.py` allows HostCommand only under `core/crates/process/src/flatpak/`.
- **Environment.** The terminal's program gets the host account's login environment, read with 0131's fixed probe run through HostCommand and cached as `HostEnvironment` caches its own, then the terminal's variables, then its removals. The sandbox's variables, `FLATPAK_ID` among them, never cross. A value that is not UTF-8 cannot travel in HostCommand's `a{ss}` and is left out.
- **The app's own children stay in the sandbox.** `resolve` returns `Sandboxed` in any Flatpak, talk-name or not, so a dump or an SSH tunnel the app starts searches the sandbox's PATH, as before the grant. Without the talk-name `pty::default_shell` gives the sandbox's shell; the Linux app shows that the host is out of reach instead of starting it.
- **A client planned in the sandbox runs on the host.** The Linux app looks the client up on the host, classifies its flavour from the host's `--version`, and calls `plan_cli` with a credential folder under `$XDG_RUNTIME_DIR/app/<id>/`, which has the same path on the host and is tmpfs.

## Rationale

- Over D-Bus the app knows the host pid, so it can signal the whole group and read the exact exit status. `flatpak-spawn` cannot forward SIGKILL and folds a signal into 128 + N.
- A PTY in the sandbox keeps one PTY implementation for every build; only spawn, reap and signal differ.
- The app's children have always run in the sandbox; the grant is for the terminal, not for them.

## Consequences

- With the talk-name the app can run any command on the host as the user, so the Flatpak is no longer a boundary for that user. Linux ADR 0053 records the grant.
- `tty` prints `not a tty`, since the slave's name belongs to the sandbox's devpts; an rc file using `GPG_TTY=$(tty)` breaks curses pinentry.
- The app cannot see the host's foreground process, so a tab shows no running program's name.
- A job that leaves the group and ignores SIGHUP outlives its tab, since the app knows only the pid HostCommand gave. So does a job in the group that ignores SIGHUP once the helper has reaped the leader, since the helper then refuses that pid's group.
- The first host shell of a process waits for the host's environment, up to 10 s. A tab closed during that wait still starts its shell, since the session's last check ran before the wait; the shell is closed as soon as the start returns.
- A client's password crosses the session bus inside HostCommand's environment when the plan passes it there (`REDISCLI_AUTH`), as it would to any child; the other clients read it from a 0600 file.
- `tablepro-process` gains ashpd, zbus and a tokio runtime on Linux.

## Alternatives considered

- **A host agent that makes the PTY and sends the master back.** It passes every check, `tty` included, but needs a second binary built for the host's libc: a static link in the GNOME SDK needs a workaround and a dynamic one needs GLIBC_2.38.
- **`flatpak-spawn --host`.** One process more per tab, no group kill and a folded exit status.
- **Looking the clients up in the sandbox with the host's PATH.** The host's paths name files the sandbox does not have.
