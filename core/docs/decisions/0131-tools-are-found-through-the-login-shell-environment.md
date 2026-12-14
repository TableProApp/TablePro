# 0131: Tools are found through the login shell's environment

- **Status**: Accepted; amends 0023; the launch boundary amended by 0132; the Windows installers' folders amended by 0133; the Flatpak's host shell amended by 0134
- **Date**: 2026-12-13

## Context

An app started from the Dock, Finder, a desktop launcher or a Flatpak gets the session's environment, not the one the user's shell builds from its rc files. That PATH misses Homebrew, the version managers, `~/.local/bin` and every folder a user adds.

The Mac started every lookup and child PATH from launchd's PATH plus a folder list kept at each call site. A tool a terminal finds, such as `pg_dump` in a keg-only formula, an agent CLI under nvm or `sqlpackage` in `~/.dotnet/tools`, was reported missing, and the sites disagreed on what they searched.

Rust started programs by bare name with the app's whole environment. An empty or relative PATH entry then runs whatever the current folder holds.

## Decision

- `tablepro-process` reads the login shell's environment once per process:
  - The shell is the user database's, then `$SHELL`, then `/bin/zsh` on macOS or `/bin/sh` elsewhere. `false` and `nologin` are passed over.
  - Each shell kind gets fixed text: `-l -i -c` and a script that prints two random markers around `/usr/bin/env -0`. fish emits its prompt event first, csh gets a `-` in argv[0], nu and xonsh start the same `env -0` from their own syntax, so it sees what their rc files exported, and pwsh prints its environment itself. Nothing user-written goes into it.
  - The shell runs in a session of its own, with stdin closed, from the home folder, and with `TABLEPRO_RESOLVING_ENVIRONMENT=1` so an rc file can skip slow work. The loader's injection variables and `TERM` are left out.
  - Only the bytes between the markers count, and a non-zero exit after both still counts. Past a 10 s deadline the shell's whole group gets SIGTERM, then SIGKILL a second later.
  - The probe's own variables are stripped. No value is logged or printed by `Debug`.
- `HostEnvironment::shared` keeps one snapshot with a generation:
  - Concurrent callers share one probe, which owns its child to the end. A caller waits at most 11 s.
  - A failed refresh keeps the last good environment.
  - A miss reads the shell again only once the reading is 30 s old, and not within 60 s of a failure.
- Where there is no login shell to read:
  - A process started from a terminal keeps its own environment.
  - A Flatpak without the `org.freedesktop.Flatpak` talk-name cannot run the host's shell, so it searches the sandbox's PATH and says so.
  - iOS has no login shell. Windows keeps the process's own environment.
- `locate` searches in tiers, and each hit says which tier found it:
  - An override is used as given or refused, never replaced.
  - Then the shell's PATH, in order. Only bash reads a leading `~` in PATH, so only bash's is expanded.
  - Then the folders installers leave off PATH: the system's bin folders; on a Mac, Homebrew's bin folders and its kegs per tool family, newest version first; Postgres.app and the EDB installer; the Node version managers, nvm's default alias first; `~/.dotnet/tools`, `~/.local/bin` and `~/.claude/bin`.
- Rust has one launch boundary:
  - `Program` is an absolute path to an executable regular file, checked when it is made.
  - `command` and `tokio_command` set PATH to the login shell's, keep the environment the caller names (`Inherit::All` or `Inherit::Minimal`) and close stdin.
  - They are the only places a `Command` is made. Clippy's `disallowed-methods` holds the code Linux compiles to it; `scripts/ci/check-rust-process-launches.py` also reads the code other platforms' `cfg` hides.
- The FFI's `tool_environment`, `refresh_tool_environment`, `locate_tool` and `locate_tools` give an app outside Rust the PATH, `DOTNET_ROOT`, `DOTNET_ROOT_ARM64`, `DOTNET_ROOT_X64` and the tools found. No other variable crosses, since any other may hold a secret.
- The Mac's `ShellEnvironmentService` starts the reading at launch, off the main thread. Each lookup and child PATH reads it when it runs. Plugins read PATH through PluginKit's `PluginToolEnvironment`, which the app sets on each new generation; a plugin awaits its `resolve()` before a connect looks up or starts a tool.
- The `tablepro` command line and the MCP bridge keep the environment they inherit. A terminal or an AI client started them, and the app they open reads its own.
- ADR 0023 rejected running a client's CLI through a login shell, and that holds: a CLI still runs directly, by its absolute path. This ADR adds one fixed probe, cached, whose script carries no argument.

## Rationale

- The shell's PATH is the one the user set. A list kept at each site drifts.
- Reading between random markers survives an rc file that prints a banner, a title or a prompt.
- One cached reading runs the rc files once per process, not once per lookup.
- A checked absolute path at one boundary removes the bare-name lookup and its relative-entry risk.

## Consequences

- The first lookup can wait for the rc files, up to 11 s, once per process.
- An rc file that hangs costs one timeout per minute at most. Lookups meanwhile use the inherited PATH and the system's folders.
- A tool installed after launch is found by a miss once the reading is 30 s old.
- The Windows app's bindings gain four functions.

## Alternatives considered

- **A folder list at each call site.** It misses what users add and drifts between sites.
- **Running each tool through the shell.** The rc files run on every start, and every argument needs quoting.
- **Setting the app's own PATH.** It races with threads reading the environment and changes what every child inherits.
- **Parsing the rc files.** Only the shell knows what they do.
- **Reading the shell's output to its end.** A job an rc file starts in the background keeps the pipe open.
