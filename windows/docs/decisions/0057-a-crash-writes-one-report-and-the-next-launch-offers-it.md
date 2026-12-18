# 0057: A crash writes one report and the next launch offers it

- **Status**: Accepted
- **Date**: 2026-12-18

## Context

The app wrote every exception, fatal or caught, to one `crash.log` in its data folder, so a bug report meant finding that file and picking the crash out of it. The Linux app writes a report per crash, keeps the newest 20 and offers the newest on the next launch (`linux/crates/app/src/crash_report.rs`).

## Decision

- **A crash writes its own report.** WinUI's `UnhandledException` and the AppDomain's handler call `CrashLog.WriteCrash`, which appends to `crashes/crash-<UTC yyyyMMddTHHmmssZ>-<pid>.txt` the version, build, OS, architecture, time, process and the whole exception. The same exception seen by both handlers is written once. `crash.log` keeps `Note` and the caught errors, an unobserved task's included.
- **Launch prunes first.** `OnLaunched` starts with `CrashReports.Prune`, which keeps the newest 20, so a launch that crashes every time leaves at most 21.
- **The primary window offers the newest report once.** `CrashReports.TakeUnannounced` returns the newest report whose name sorts after the one in the `announced` marker, and writes it there. `CrashBar` offers it with Show Report, which opens File Explorer by its full path with the report selected.
- **Only the names `CrashReports.Name` writes count.** Another file in `crashes` is never offered, marked or deleted.
- **What runs no managed handler leaves no report:** a native crash, a kill or a power cut. The session's recovery covers those.

## Rationale

- One file per crash is one file to attach to a bug report.
- A UTC name makes the newest the last name in ordinal order, as on Linux, with no file times to read.
- Naming, pruning and the marker live in `TablePro.App.Model`, so their tests run without WinUI.

## Consequences

- The report holds the exception's message and stack, which can name a table, a path or a server's words. It stays on this PC until the person sends it.
